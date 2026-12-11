//! Fenêtres et boîtes de dialogue : de vraies fenêtres Windows, comme dans
//! OBS. Elles sortent de la fenêtre principale, vont sur un autre écran,
//! restent au-dessus d'elle et n'ont pas leur place dans la barre des tâches
//! (fenêtres possédées, comme les `QDialog` d'OBS) ; une boîte de dialogue
//! bloque les autres fenêtres tant qu'elle est ouverte (`exec`).
//!
//! [`Window`] et [`Modal`] reprennent les réglages d'`egui::Window` et
//! d'`egui::Modal`, qui servent encore là où il n'y a pas de fenêtres du
//! système (tests).

use crate::theme::{BACKGROUND, TITLE, medium};
use eframe::egui::{self, Id, InnerResponse, RichText, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId};
use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};

/// Fenêtre principale (HWND) ; 0 dans les tests.
static MAIN: AtomicIsize = AtomicIsize::new(0);

pub fn set_main(hwnd: isize) {
    MAIN.store(hwnd, Ordering::Release);
}

/// Marge autour du contenu (points).
const MARGIN: f32 = 12.0;

/// Fenêtre dont on dessine le contenu.
struct Current {
    modal: bool,
    /// Échap ou la croix.
    closing: bool,
    /// Titre donné par [`heading`].
    title: Option<String>,
    hwnd: isize,
}

thread_local! {
    static STACK: RefCell<Vec<Current>> = const { RefCell::new(Vec::new()) };
    /// Boîtes de dialogue affichées pendant cette passe.
    static MODALS: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    /// Boîte de dialogue qui bloque, et fenêtres bloquées.
    static BLOCKED: RefCell<(isize, Vec<isize>)> = const { RefCell::new((0, Vec::new())) };
    /// Place de chaque fenêtre, gardée jusqu'à la fermeture du programme.
    static PLACES: RefCell<std::collections::HashMap<Id, (egui::Pos2, Vec2)>> = RefCell::default();
}

/// Ce qu'une fenêtre ouverte garde d'une image à l'autre.
#[derive(Clone, Default)]
struct Opened {
    /// Dernière image où elle a été montrée.
    frame: u64,
    /// Images depuis l'ouverture.
    age: u32,
    /// Taille du contenu (points), marge comprise.
    inner: Vec2,
    title: String,
    hwnd: isize,
}

struct Params {
    id: Id,
    title: String,
    modal: bool,
    /// Échap referme.
    escape: bool,
    resizable: bool,
    /// Taille d'ouverture ; hauteur absente : celle du contenu.
    width: Option<f32>,
    height: Option<f32>,
    min: Vec2,
}

/// Identifiant de la fenêtre du système d'une fenêtre (déplacer le focus,
/// lire sa souris).
pub fn viewport(id: Id) -> ViewportId {
    ViewportId::from_hash_of(("fenetre", id))
}

/// Les fenêtres sont-elles de vraies fenêtres (faux dans les tests) ?
pub fn real(ctx: &egui::Context) -> bool {
    !ctx.embed_viewports()
}

/// Dessine-t-on le contenu d'une vraie fenêtre ?
pub fn in_window() -> bool {
    STACK.with_borrow(|s| !s.is_empty())
}

/// HWND de la fenêtre en cours de dessin ; `None` dans la fenêtre principale
/// ou tant que Windows ne l'a pas créée.
pub fn current_hwnd() -> Option<isize> {
    STACK.with_borrow(|s| s.last().map(|c| c.hwnd)).filter(|h| *h != 0)
}

/// Titre d'une boîte de dialogue : dans sa barre de titre, ou en tête du
/// contenu sans fenêtre du système.
pub fn heading(ui: &mut Ui, text: impl Into<String>, size: f32) {
    let text = text.into();
    let taken = STACK.with_borrow_mut(|s| match s.last_mut() {
        Some(c) if c.modal => {
            c.title = Some(text.clone());
            true
        }
        _ => false,
    });
    if !taken {
        ui.label(RichText::new(text).font(medium(size)).color(TITLE()));
    }
}

/// Bouton qui referme (« Annuler », « Non », « OK » seul) : Échap et la croix
/// de la fenêtre font comme lui.
pub fn cancel(ui: &mut Ui, text: impl Into<egui::WidgetText>) -> bool {
    let clicked = ui.button(text.into()).clicked();
    clicked || closing()
}

/// La boîte de dialogue qu'on dessine doit se fermer (Échap, croix).
pub fn closing() -> bool {
    STACK.with_borrow(|s| s.last().is_some_and(|c| c.modal && c.closing))
}

/// Cadre de la fenêtre principale, pour y centrer les autres.
fn center(ctx: &egui::Context, size: Vec2) -> Option<egui::Pos2> {
    // Fenêtre d'où vient la demande, sinon la principale.
    let rect = ctx
        .input(|i| i.viewport().outer_rect)
        .or_else(|| ctx.input_for(ViewportId::ROOT, |i| i.viewport().outer_rect))?;
    // Barre de titre et bords de Windows.
    let outer = size + egui::vec2(16.0, 39.0);
    Some((rect.center() - outer / 2.0).round())
}

/// Icône du programme.
fn icon() -> std::sync::Arc<egui::IconData> {
    static ICON: std::sync::OnceLock<std::sync::Arc<egui::IconData>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let png = include_bytes!("../../../../frontend/forms/images/obs.png");
        std::sync::Arc::new(eframe::icon_data::from_png_bytes(png).unwrap_or_default())
    })
    .clone()
}

/// Une fenêtre du programme, avec son icône.
pub fn builder(title: impl Into<String>) -> ViewportBuilder {
    ViewportBuilder::default().with_title(title).with_icon(icon())
}

/// Dessine dans une vraie fenêtre ; rend aussi « fermeture demandée ».
fn show_real<R>(ctx: &egui::Context, p: &Params, mut body: impl FnMut(&mut Ui) -> R) -> (R, egui::Response, bool) {
    let vid = viewport(p.id);
    let key = Id::unique(("fenetre-etat", p.id));
    let frame = ctx.cumulative_frame_nr_for(ViewportId::ROOT);
    let mut st =
        ctx.data(|d| d.get_temp::<Opened>(key)).filter(|s| frame.saturating_sub(s.frame) <= 1).unwrap_or_default();
    let place = PLACES.with_borrow(|m| m.get(&p.id).copied());
    // Hauteur du contenu : mesurée sur une première image invisible.
    let fit = p.height.is_none();
    let guess = egui::vec2(p.width.map_or(1000.0, |w| w + 2.0 * MARGIN), p.height.map_or(800.0, |h| h + 2.0 * MARGIN));
    let new_frame = st.frame != frame;
    if new_frame && st.hwnd == 0 && st.age > 1 {
        // À la fenêtre qui l'ouvre (elles se ferment ensemble), sinon à la
        // principale.
        let owner = current_hwnd().unwrap_or_else(|| MAIN.load(Ordering::Acquire));
        st.hwnd = obs_platform::system::adopt_window(&st.title, owner);
    }
    if st.title.is_empty() {
        st.title.clone_from(&p.title);
    }
    let mut b = builder(st.title.clone())
        .with_resizable(p.resizable)
        .with_minimize_button(false)
        .with_maximize_button(p.resizable)
        .with_taskbar(false)
        .with_visible(st.age > 0);
    if p.resizable {
        b = b.with_min_inner_size(p.min + Vec2::splat(2.0 * MARGIN));
    }
    if st.age == 0 {
        st.inner = match place {
            Some((_, size)) if p.resizable => size,
            _ => guess,
        };
        b = b.with_inner_size(st.inner);
    } else if st.age == 1 {
        b = b.with_inner_size(st.inner);
        let remembered = place.filter(|_| !p.modal).map(|(at, _)| at);
        if let Some(at) = remembered.or_else(|| center(ctx, st.inner)) {
            b = b.with_position(at);
        }
    }
    let (age, hwnd) = (st.age, st.hwnd);
    // Avant son contenu : une question posée par celui-ci passe devant.
    if p.modal && hwnd != 0 {
        MODALS.with_borrow_mut(|m| m.push(hwnd));
    }
    let first = age == 0 && fit && !(p.resizable && place.is_some());
    let (inner, response, used, closing, title, outer, size) = ctx.show_viewport_immediate(vid, b, |ui, _| {
        crate::motion::viewport_fade(ui);
        // Échap referme, sauf une liste déroulante ouverte.
        let popup = egui::Popup::is_any_open(ui.ctx());
        let esc = p.escape && age > 1 && !popup && ui.input(|i| i.key_pressed(egui::Key::Escape));
        let closing = esc || ui.input(|i| i.viewport().close_requested());
        STACK.with_borrow_mut(|s| s.push(Current { modal: p.modal, closing, title: None, hwnd }));
        let shown = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BACKGROUND()).inner_margin(MARGIN))
            .show(ui, |ui| {
                let mut b = egui::UiBuilder::new();
                if first {
                    b = b.sizing_pass();
                }
                let r = ui.scope_builder(b, |ui| body(ui));
                (r.inner, r.response.rect.size() + Vec2::splat(2.0 * MARGIN))
            });
        let cur = STACK.with_borrow_mut(Vec::pop);
        let (outer, size) = ui.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect));
        let (r, used) = shown.inner;
        (r, shown.response, used, closing, cur.and_then(|c| c.title), outer, size)
    });
    if let Some(t) = title {
        st.title = crate::langue::tr(&t);
    }
    if new_frame {
        if first {
            let max = ctx.input(|i| i.viewport().monitor_size).map_or(Vec2::splat(4000.0), |m| m * 0.9);
            // La largeur demandée est tenue ; une boîte prend celle du contenu.
            let w = p.width.map_or(used.x, |w| used.x.max(w + 2.0 * MARGIN));
            st.inner = egui::vec2(w, used.y).ceil().min(max);
        } else if fit && !p.resizable && age > 2 {
            // Le contenu a changé (message d'erreur, page suivante).
            let want = egui::vec2(st.inner.x.max(used.x), used.y).ceil();
            if (want - st.inner).abs().max_elem() > 1.5 {
                st.inner = want;
                ctx.send_viewport_cmd_to(vid, ViewportCommand::InnerSize(want));
            }
        }
        if age == 2 {
            ctx.send_viewport_cmd_to(vid, ViewportCommand::Focus);
        }
        if age < 4 {
            ctx.request_repaint();
        } else if let (Some(o), Some(i)) = (outer, size) {
            PLACES.with_borrow_mut(|m| m.insert(p.id, (o.min, i.size())));
        }
        st.frame = frame;
        st.age = st.age.saturating_add(1);
    }
    ctx.data_mut(|d| d.insert_temp(key, st));
    (inner, response, closing)
}

/// Fin d'image : la boîte de dialogue du dessus bloque les autres fenêtres du
/// programme ; elles se débloquent avant qu'elle ne disparaisse, pour que
/// Windows rende le clavier à la bonne.
pub fn end_frame() {
    let top = MODALS.with_borrow_mut(std::mem::take).last().copied().unwrap_or(0);
    BLOCKED.with_borrow_mut(|(current, list)| {
        if *current == top {
            return;
        }
        for h in list.drain(..) {
            obs_platform::system::enable_window(h, true);
        }
        if top != 0 {
            for h in obs_platform::system::own_windows() {
                let named = !obs_platform::system::window_text(h).is_empty();
                if h != top && named && obs_platform::system::enable_window(h, false) {
                    list.push(h);
                }
            }
        }
        *current = top;
    });
}

/// Fenêtre (`egui::Window`, en vraie fenêtre).
pub struct Window<'a> {
    title: String,
    id: Option<Id>,
    open: Option<&'a mut bool>,
    modal: bool,
    escape: bool,
    resizable: bool,
    width: Option<f32>,
    height: Option<f32>,
    min: Vec2,
    pos: Option<egui::Pos2>,
    pivot: egui::Align2,
    anchor: Option<(egui::Align2, Vec2)>,
}

impl<'a> Window<'a> {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            id: None,
            open: None,
            modal: false,
            escape: true,
            resizable: true,
            width: None,
            height: None,
            min: egui::vec2(200.0, 100.0),
            pos: None,
            pivot: egui::Align2::LEFT_TOP,
            anchor: None,
        }
    }

    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }

    pub fn open(mut self, open: &'a mut bool) -> Self {
        self.open = Some(open);
        self
    }

    /// Bloque les autres fenêtres, comme une boîte de dialogue.
    pub fn modal(mut self, on: bool) -> Self {
        self.modal = on;
        self
    }

    /// Échap referme la fenêtre.
    pub fn escape(mut self, on: bool) -> Self {
        self.escape = on;
        self
    }

    /// Ces fenêtres ne se replient jamais : une vraie fenêtre non plus.
    pub fn collapsible(self, _: bool) -> Self {
        self
    }

    pub fn resizable(mut self, on: bool) -> Self {
        self.resizable = on;
        self
    }

    pub fn default_width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }

    pub fn default_height(mut self, h: f32) -> Self {
        self.height = Some(h);
        self
    }

    pub fn default_size(self, size: impl Into<Vec2>) -> Self {
        let s = size.into();
        self.default_width(s.x).default_height(s.y)
    }

    pub fn min_width(mut self, w: f32) -> Self {
        self.min.x = w;
        self
    }

    pub fn min_height(mut self, h: f32) -> Self {
        self.min.y = h;
        self
    }

    pub fn min_size(mut self, size: impl Into<Vec2>) -> Self {
        self.min = size.into();
        self
    }

    pub fn default_pos(mut self, pos: egui::Pos2) -> Self {
        self.pos = Some(pos);
        self
    }

    pub fn pivot(mut self, pivot: egui::Align2) -> Self {
        self.pivot = pivot;
        self
    }

    pub fn anchor(mut self, align: egui::Align2, offset: Vec2) -> Self {
        self.anchor = Some((align, offset));
        self
    }

    pub fn show<R>(self, ctx: &egui::Context, mut body: impl FnMut(&mut Ui) -> R) -> Option<InnerResponse<Option<R>>> {
        if self.open.as_ref().is_some_and(|o| !**o) {
            return None;
        }
        let id = self.id.unwrap_or_else(|| Id::unique(&self.title));
        if !real(ctx) {
            let mut w = egui::Window::new(self.title.as_str()).collapsible(false).resizable(self.resizable).id(id);
            w = w.min_size(self.min).pivot(self.pivot);
            if let Some(o) = self.open {
                w = w.open(o);
            }
            if let Some(x) = self.width {
                w = w.default_width(x);
            }
            if let Some(x) = self.height {
                w = w.default_height(x);
            }
            if let Some(p) = self.pos {
                w = w.default_pos(p);
            }
            if let Some((a, o)) = self.anchor {
                w = w.anchor(a, o);
            }
            return w.show(ctx, |ui| body(ui));
        }
        let p = Params {
            id,
            title: crate::langue::tr(&self.title),
            modal: self.modal,
            escape: self.escape,
            resizable: self.resizable,
            width: Some(self.width.unwrap_or(420.0)),
            height: self.height,
            min: self.min,
        };
        let (inner, response, closing) = show_real(ctx, &p, body);
        if closing && let Some(o) = self.open {
            *o = false;
        }
        Some(InnerResponse { inner: Some(inner), response })
    }
}

/// Boîte de dialogue (`egui::Modal`, en vraie fenêtre qui bloque les autres).
pub struct Modal {
    id: Id,
    area: Option<egui::Area>,
}

impl Modal {
    pub fn new(id: Id) -> Self {
        Self { id, area: None }
    }

    /// Place de la boîte sans fenêtre du système.
    pub fn area(mut self, area: egui::Area) -> Self {
        self.area = Some(area);
        self
    }

    pub fn show<R>(self, ctx: &egui::Context, mut body: impl FnMut(&mut Ui) -> R) -> InnerResponse<R> {
        if !real(ctx) {
            let mut m = egui::Modal::new(self.id);
            if let Some(a) = self.area {
                m = m.area(a);
            }
            let r = m.show(ctx, |ui| body(ui));
            return InnerResponse { inner: r.inner, response: r.response };
        }
        let p = Params {
            id: self.id,
            title: "OBS Studio".into(),
            modal: true,
            escape: true,
            resizable: false,
            width: None,
            height: None,
            min: Vec2::ZERO,
        };
        let (inner, response, _) = show_real(ctx, &p, body);
        InnerResponse { inner, response }
    }
}
