//! Fenêtre « Filtres pour '…' » d'OBS (`OBSBasicFilters`), pour toute
//! source et toute scène : liste « Filtres audio/vidéo » (asynchrones et
//! audio) et liste « Filtres d'effets », chacune avec Ajouter, Supprimer,
//! Monter et Descendre ; case de visibilité, renommage sur place (double
//! clic, F2), clic droit (Ajouter, Dupliquer, Renommer, Supprimer,
//! Copier, Coller) ; aperçu de la source et propriétés du filtre choisi ;
//! « Valeurs par défaut » et « Fermer ».
//!
//! Tout est écrit dans la collection, chaque action avec son étape
//! d'annulation. Les filtres audio agissent aussitôt sur le son mesuré ;
//! les filtres vidéo sont enregistrés et rendus avec le moteur vidéo.

use crate::App;
use crate::props::{Edit, ViewState, apply, callback_writes, view};
use crate::props_filters::{self as pf, FilterType};
use crate::theme::*;
use crate::widgets::icon_button;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke};
use egui_phosphor::regular as icon;
use obs_scene::Source;

/// Une fenêtre Filtres ouverte.
pub(crate) struct Dialog {
    /// Source (ou scène) dont on règle les filtres.
    pub uuid: String,
    /// Filtre choisi.
    sel: Option<String>,
    /// La liste du haut a la main (`isAsync`).
    sel_async: bool,
    /// Renommage sur place : filtre, texte, focus à donner.
    rename: Option<(String, String, bool)>,
    ask: Option<Ask>,
    view: ViewState,
    /// Filtre dont `view` garde l'état.
    view_for: Option<String>,
    /// Ramener la fenêtre devant.
    raise: bool,
}

/// Question posée par la fenêtre.
enum Ask {
    /// `NameDialog` : nom d'un filtre ajouté (type) ou dupliqué (modèle).
    Name {
        add: Option<&'static FilterType>,
        dup: Option<String>,
        text: String,
        warn: Option<Warn>,
        focus: bool,
    },
    Remove {
        filter: String,
        name: String,
    },
    Reset {
        filter: String,
    },
    Info(Warn),
}

#[derive(Clone, Copy)]
enum Warn {
    Empty,
    Exists,
}

impl Warn {
    fn texts(self) -> (&'static str, &'static str) {
        match self {
            Warn::Empty => ("Veuillez saisir un nom valide", "Vous ne pouvez pas utiliser de noms vides."),
            Warn::Exists => ("Ce nom existe déjà", "Ce nom est déjà utilisé."),
        }
    }
}

/// Ce que demande la fenêtre pendant l'image.
enum Act {
    Select(bool, String),
    Add(&'static FilterType, String),
    Duplicate(String, String),
    Remove(String),
    Rename(String, String),
    Toggle(String, bool),
    Move(String, bool),
    Edits(String, Vec<(String, Edit)>),
    Writes(String, Vec<(String, obs_data::Value)>),
    Reset(String),
    Copy(String),
    Paste,
    Close,
}

impl Dialog {
    fn new(uuid: &str, src: &Source) -> Self {
        let first_async = src.filters.iter().find(|f| pf::is_async(crate::doc::filter_type(f)));
        let first = first_async.or(src.filters.first());
        Self {
            uuid: uuid.to_owned(),
            sel: first.map(|f| f.uuid.clone()),
            sel_async: first.is_some_and(|f| pf::is_async(crate::doc::filter_type(f))),
            rename: None,
            ask: None,
            view: ViewState::default(),
            view_for: None,
            raise: false,
        }
    }
}

/// Nom libre à proposer : « Nom », puis « Nom 2 », « Nom 3 »…
fn free_name(base: &str, src: &Source) -> String {
    let taken = |n: &str| src.filters.iter().any(|f| f.name == n);
    let mut text = base.to_owned();
    let mut i = 2;
    while taken(&text) {
        text = format!("{base} {i}");
        i += 1;
    }
    text
}

impl App {
    /// La source, la scène ou le périphérique global dont on parle.
    fn any_source(&self, uuid: &str) -> Option<Source> {
        let l = self.loaded.as_ref().ok()?;
        l.source(uuid)
            .or_else(|| l.globals.iter().map(|(_, g)| g).find(|g| g.uuid == uuid))
            .or_else(|| l.scenes.iter().map(|(s, _)| s).find(|s| s.uuid == uuid))
            .cloned()
    }

    /// Ouvre la fenêtre Filtres d'une source (ou la ramène devant).
    pub(crate) fn open_filters(&mut self, uuid: &str) {
        if let Some(d) = self.filter_dialogs.iter_mut().find(|d| d.uuid == uuid) {
            d.raise = true;
            return;
        }
        if let Some(src) = self.any_source(uuid) {
            self.filter_dialogs.push(Dialog::new(uuid, &src));
        }
    }

    /// Sources audio que la sidechain du compresseur peut écouter.
    fn sidechain_sources(&self, parent: &str) -> Vec<String> {
        let Ok(l) = self.loaded.as_ref() else { return Vec::new() };
        l.globals
            .iter()
            .map(|(_, g)| g)
            .chain(l.sources.iter())
            .filter(|s| s.uuid != parent && pf::source_flags(&s.id) & pf::AUDIO != 0 && !s.is_scene() && !s.is_group())
            .map(|s| s.name.clone())
            .collect()
    }

    /// Les fenêtres Filtres ouvertes.
    pub(crate) fn filter_dialogs(&mut self, ctx: &egui::Context) {
        let list = std::mem::take(&mut self.filter_dialogs);
        let mut keep = Vec::new();
        for mut d in list {
            // La source a disparu : la fenêtre se ferme, comme dans OBS.
            let Some(src) = self.any_source(&d.uuid) else { continue };
            let acts = self.filter_window(ctx, &mut d, &src);
            let mut close = false;
            for a in acts {
                close |= self.filter_act(&mut d, &src, a);
            }
            if !close {
                keep.push(d);
            }
        }
        keep.append(&mut self.filter_dialogs);
        self.filter_dialogs = keep;
    }

    /// Applique une demande ; vrai pour fermer la fenêtre.
    fn filter_act(&mut self, d: &mut Dialog, src: &Source, a: Act) -> bool {
        let parent = d.uuid.clone();
        // Changements d'un filtre de script : son `update` et ses rappels.
        let script_keys = match &a {
            Act::Edits(f, edits) if src.filters.iter().any(|x| &x.uuid == f && pf::is_script(&x.id)) => Some((
                f.clone(),
                edits.iter().map(|(k, e)| (k.clone(), matches!(e, Edit::Click))).collect::<Vec<(String, bool)>>(),
            )),
            _ => None,
        };
        // Boutons du filtre VST : ouvrir ou fermer l'interface du plug-in.
        if let Act::Edits(f, edits) = &a
            && src.filters.iter().any(|x| &x.uuid == f && x.id == crate::vst_filter::ID)
        {
            for (k, _) in edits.iter().filter(|(_, e)| matches!(e, Edit::Click)) {
                if let Some(err) = crate::vst_filter::click(f, k) {
                    self.notify(err);
                }
            }
        }
        // Boutons de « Source Record ».
        if let Act::Edits(f, edits) = &a
            && src.filters.iter().any(|x| &x.uuid == f && x.id == crate::source_record::ID)
        {
            for (k, _) in edits.iter().filter(|(_, e)| matches!(e, Edit::Click)) {
                self.source_record_click(f, k);
            }
        }
        // Boutons des filtres de Move : passés aux filtres à l'image
        // suivante.
        if let Act::Edits(f, edits) = &a
            && src.filters.iter().any(|x| &x.uuid == f && crate::move_filter::is_ported(&x.id))
        {
            for (k, e) in edits {
                if matches!(e, Edit::Click) {
                    self.move_pending.clicks.push((f.clone(), k.clone()));
                } else if k == "source" {
                    // `move_source_changed` : la transformation de l'élément
                    // choisi est reprise.
                    self.move_pending.clicks.push((f.clone(), "transform_get".to_owned()));
                } else if k == "setting_name" {
                    // `move_value_setting_changed` : la valeur du réglage
                    // choisi est reprise.
                    self.move_pending.clicks.push((f.clone(), "setting_refresh".to_owned()));
                }
            }
        }
        if matches!(a, Act::Close)
            && self.scripts.source_props.as_ref().is_some_and(|(u, _)| src.filters.iter().any(|f| &f.uuid == u))
        {
            self.scripts.source_props = None;
        }
        let Some(doc) = self.doc.as_mut() else { return matches!(a, Act::Close) };
        let changed = match a {
            Act::Close => return true,
            Act::Select(is_async, f) => {
                d.sel = Some(f);
                d.sel_async = is_async;
                false
            }
            Act::Add(t, name) => match doc.add_filter(&parent, t.id, t.versioned, &name) {
                Some(u) => {
                    d.sel = Some(u);
                    d.sel_async = t.flags & pf::ASYNC != 0;
                    true
                }
                None => false,
            },
            Act::Duplicate(from, name) => match doc.duplicate_filter(&parent, &from, &name) {
                Some(u) => {
                    d.sel = Some(u);
                    true
                }
                None => false,
            },
            Act::Remove(f) => {
                // La sélection passe au voisin de la même liste.
                if d.sel.as_deref() == Some(f.as_str()) {
                    let same: Vec<&Source> = src
                        .filters
                        .iter()
                        .filter(|x| pf::is_async(crate::doc::filter_type(x)) == d.sel_async)
                        .collect();
                    let i = same.iter().position(|x| x.uuid == f).unwrap_or(0);
                    d.sel = same.get(i + 1).or(i.checked_sub(1).and_then(|j| same.get(j))).map(|x| x.uuid.clone());
                }
                doc.remove_filter(&parent, &f)
            }
            Act::Rename(f, name) => doc.rename_filter(&parent, &f, &name),
            Act::Toggle(f, on) => doc.set_filter_enabled(&parent, &f, on),
            Act::Move(f, up) => doc.move_filter(&parent, &f, up),
            Act::Edits(f, edits) => doc.edit_filter(&parent, &f, |s| {
                for (k, e) in edits {
                    apply(s, &k, e);
                }
            }),
            Act::Writes(f, writes) => doc.edit_filter_quiet(&parent, &f, |s| {
                for (k, v) in writes {
                    s.set_value(obs_data::Slot::User, &k, v);
                }
            }),
            Act::Reset(f) => doc.edit_filter(&parent, &f, |s| *s = obs_data::Data::new()),
            Act::Copy(f) => {
                self.copied_filter = Some(f);
                false
            }
            Act::Paste => match self.copied_filter.clone() {
                Some(f) => {
                    let ok = doc.paste_filter(&f, &parent);
                    if !ok {
                        self.notify("Ce filtre ne s'applique pas à cette source (ou il n'existe plus).");
                    }
                    ok
                }
                None => false,
            },
        };
        if changed {
            self.refresh();
        }
        if let Some((f, keys)) = script_keys {
            self.script_source_edited(&f, &keys);
        }
        false
    }

    /// Dessine une fenêtre ; rend ce qu'elle demande.
    fn filter_window(&mut self, ctx: &egui::Context, d: &mut Dialog, src: &Source) -> Vec<Act> {
        let mut acts = Vec::new();
        let flags = pf::source_flags(&src.id);
        let audio = flags & pf::AUDIO != 0;
        let audio_only = flags & pf::VIDEO == 0;
        let is_async = flags & pf::ASYNC != 0;
        let show_async = is_async || audio;
        let show_effect = !audio_only;
        let async_label = if audio_only || (audio && !is_async) { "Filtres audio" } else { "Filtres audio/vidéo" };
        let lists: Vec<(bool, Vec<&Source>)> = [(true, show_async), (false, show_effect)]
            .into_iter()
            .filter(|(_, show)| *show)
            .map(|(a, _)| (a, src.filters.iter().filter(|f| pf::is_async(crate::doc::filter_type(f)) == a).collect()))
            .collect();
        // Le filtre choisi existe-t-il encore ?
        if d.sel.as_ref().is_some_and(|u| !src.filters.iter().any(|f| &f.uuid == u)) {
            d.sel = lists.iter().find_map(|(_, l)| l.first()).map(|f| f.uuid.clone());
        }
        let selected = d.sel.as_ref().and_then(|u| src.filters.iter().find(|f| &f.uuid == u)).cloned();
        if d.view_for != d.sel {
            d.view = ViewState::default();
            d.view_for.clone_from(&d.sel);
        }

        let ctx_props = pf::Ctx {
            base: self.loaded.as_ref().map(|l| (l.base.width, l.base.height)).unwrap_or((1920, 1080)),
            audio_sources: self.sidechain_sources(&d.uuid),
            lut_dir: pf::lut_dir(),
            vst: selected.as_ref().map(|f| crate::vst_filter::state(&f.uuid)).unwrap_or_default(),
            sources: self.loaded.as_ref().map(crate::shader_filter::enum_sources).unwrap_or_default(),
            parent_items: self.loaded.as_ref().ok().and_then(|l| {
                let (_, scene) = l.scenes.iter().find(|(s, _)| s.uuid == d.uuid)?;
                Some(scene.items.iter().filter_map(|i| l.source(&i.source_uuid).map(|s| s.name.clone())).collect())
            }),
            move_filters: Vec::new(),
            move_target: None,
            move_value: None,
            move_action: None,
            audio_move: None,
            move_swap: None,
            move_directshow: None,
            record: match &selected {
                Some(f) if f.id == crate::source_record::ID => self.source_record_props(&f.uuid),
                _ => Default::default(),
            },
        };
        let mut ctx_props = ctx_props;
        if let (Some(f), Ok(l)) = (&selected, &self.loaded)
            && (f.id == crate::move_filter::SOURCE_ID || f.id == crate::move_transition::OVERRIDE_FILTER_ID)
        {
            let (moves, target) = crate::move_filter::props_lists(l, &d.uuid, f.settings.get_string("source"));
            ctx_props.move_filters = moves;
            ctx_props.move_target = target;
        }
        if let (Some(f), Ok(l)) = (&selected, &self.loaded)
            && (f.id == crate::move_filter::VALUE_ID || f.id == crate::move_filter::AUDIO_VALUE_ID)
        {
            ctx_props.move_filters = crate::move_filter::props_lists(l, &d.uuid, "").0;
            ctx_props.move_value = Some(std::sync::Arc::new(crate::move_filter_app::value_ctx(src, f, ctx_props.base)));
        }
        if let (Some(f), Ok(l)) = (&selected, &self.loaded)
            && (f.id == crate::move_filter::ACTION_ID || f.id == crate::move_filter::AUDIO_ACTION_ID)
        {
            ctx_props.move_filters = crate::move_filter::props_lists(l, &d.uuid, "").0;
            ctx_props.move_action = Some(std::sync::Arc::new(self.action_ctx(f)));
        }
        if let Some(f) = &selected
            && f.id == crate::move_filter::AUDIO_MOVE_ID
        {
            ctx_props.audio_move = Some(std::sync::Arc::new(self.audio_move_ctx(f)));
        }
        if let (Some(f), Ok(l)) = (&selected, &self.loaded)
            && f.id == crate::move_filter::SWAP_ID
        {
            ctx_props.move_swap = Some(std::sync::Arc::new(crate::move_filter::swap_ctx(l, &d.uuid, &f.settings)));
        }
        if let Some(f) = &selected
            && f.id == crate::move_filter::DIRECTSHOW_ID
        {
            ctx_props.move_directshow = Some(std::sync::Arc::new(self.directshow_ctx(&d.uuid, f)));
        }
        // Filtre d'un script : `get_properties` du script, qui écrit
        // lui-même ses réglages.
        let script = selected.as_ref().is_some_and(|f| pf::is_script(&f.id));
        let built = match &selected {
            Some(f) if script => self.script_source_props(&f.uuid),
            Some(f) => pf::build(crate::doc::filter_type(f), &f.settings, &ctx_props),
            None => None,
        };
        if let (Some(f), Some((_, eff)), false) = (&selected, &built, script) {
            let w = callback_writes(&f.settings, eff);
            if !w.is_empty() {
                acts.push(Act::Writes(f.uuid.clone(), w));
            }
        }
        let audio_state = selected.as_ref().and_then(|f| self.audio_filter_state(&d.uuid, src, f));
        let copied =
            self.copied_filter.clone().filter(|u| self.doc.as_ref().is_some_and(|doc| doc.filter_by_uuid(u).is_some()));

        let mut open = true;
        let id = egui::Id::unique(("fenetre-filtres", &d.uuid));
        if std::mem::take(&mut d.raise) {
            ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, id));
            ctx.send_viewport_cmd_to(crate::fenetre::viewport(id), egui::ViewportCommand::Focus);
        }
        let Ok(l) = self.loaded.as_ref() else { return acts };
        let textures = &mut self.textures;
        let video = &mut self.video;
        crate::fenetre::Window::new(format!("Filtres pour « {} »", src.name))
            .id(id)
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([940.0, 640.0])
            .min_width(720.0)
            .min_height(480.0)
            .default_pos(ctx.content_rect().center())
            .pivot(Align2::CENTER_CENTER)
            .show(ctx, |ui| {
                let area = ui.available_rect_before_wrap();
                let area = Rect::from_min_size(area.min, egui::vec2(area.width(), area.height().max(460.0)));
                let foot_h = 34.0;
                let left_w = 280.0;
                let body = Rect::from_min_max(area.min, Pos2::new(area.right(), area.bottom() - foot_h - 8.0));
                let left = Rect::from_min_max(body.min, Pos2::new(body.left() + left_w, body.bottom()));
                let right = Rect::from_min_max(Pos2::new(left.right() + 14.0, body.top()), body.max);
                let foot = Rect::from_min_max(Pos2::new(area.left(), area.bottom() - foot_h), area.max);

                // Colonne de gauche : une ou deux listes.
                let n = lists.len().max(1) as f32;
                let gap = 12.0;
                let each = (left.height() - gap * (n - 1.0)) / n;
                for (k, (is_async_list, items)) in lists.iter().enumerate() {
                    let top = left.top() + k as f32 * (each + gap);
                    let r = Rect::from_min_size(Pos2::new(left.left(), top), egui::vec2(left.width(), each));
                    let mut lu = ui.new_child(egui::UiBuilder::new().id_salt(("liste", *is_async_list)).max_rect(r));
                    let title = if *is_async_list { async_label } else { "Filtres d'effets" };
                    filter_list(&mut lu, d, src, flags, *is_async_list, title, items, copied.is_some(), &mut acts);
                }

                // À droite : aperçu (source vidéo) puis propriétés du filtre.
                let mut ru = ui.new_child(egui::UiBuilder::new().id_salt("droite").max_rect(right));
                let mut props_top = right.top();
                if !audio_only {
                    let h = (right.height() * 0.38).clamp(160.0, 300.0);
                    let pr = Rect::from_min_size(right.min, egui::vec2(right.width(), h));
                    ru.painter().rect_filled(pr, 4.0, Color32::BLACK);
                    let painter = ru.painter().with_clip_rect(pr);
                    // `OBSBasicFilters::DrawPreview` : la source avec ses
                    // filtres actifs.
                    let rendered = video.as_mut().and_then(|v| v.source(ru.ctx(), l, src));
                    if let Some((tex, size)) = rendered {
                        crate::video::paint_fit(&painter, tex, size, pr.shrink(6.0));
                    }
                    let mut p = crate::preview::Painter {
                        ctx: ru.ctx(),
                        painter: &painter,
                        loaded: l,
                        textures,
                        screen: obs_scene::Affine2::IDENTITY,
                        selected: None,
                        accent: ACCENT(),
                        crop_color: crate::a11y::colors().crop,
                        labels: Vec::new(),
                        hits: Vec::new(),
                        selected_frame: None,
                        selected_parent: None,
                        sizes: Vec::new(),
                        boxes: Vec::new(),
                        content: true,
                        video_sizes: None,
                    };
                    // Sans moteur vidéo (pas de GPU) : l'aperçu simple, sans
                    // les filtres, et une note qui le dit.
                    let note = match rendered {
                        Some(_) => None,
                        None if p.source_fit(src, pr.shrink(6.0)) => {
                            Some((true, "Aperçu sans les filtres vidéo : le moteur vidéo n'a pas démarré"))
                        }
                        None => Some((false, "Aperçu disponible avec le moteur vidéo")),
                    };
                    if let Some((drawn, note)) = note {
                        let g = painter.layout_no_wrap(format!("{}  {note}", icon::INFO), text_font(11.5), PARAGRAPH());
                        let at = if drawn {
                            Pos2::new(pr.left() + 8.0, pr.bottom() - 8.0 - g.size().y)
                        } else {
                            pr.center() - g.size() / 2.0
                        };
                        let bg = Rect::from_min_size(at, g.size()).expand2(egui::vec2(6.0, 3.0));
                        painter.rect_filled(bg, 4.0, Color32::from_black_alpha(170));
                        painter.galley(at, g, PARAGRAPH());
                    }
                    props_top = pr.bottom() + 12.0;
                }
                let prect = Rect::from_min_max(Pos2::new(right.left(), props_top), right.max);
                let mut pu = ru.new_child(egui::UiBuilder::new().id_salt("proprietes").max_rect(prect));
                properties_panel(
                    &mut pu,
                    d,
                    selected.as_ref(),
                    built.as_ref(),
                    audio_state.clone(),
                    src.filters.is_empty(),
                    &mut acts,
                );

                // Pied : Valeurs par défaut, Fermer.
                let mut fu = ui.new_child(egui::UiBuilder::new().id_salt("pied").max_rect(foot));
                egui::Sides::new().show(
                    &mut fu,
                    |ui| {
                        let can = selected.is_some() && built.is_some();
                        if ui.add_enabled(can, egui::Button::new("Valeurs par défaut")).clicked()
                            && let Some(f) = &selected
                        {
                            d.ask = Some(Ask::Reset { filter: f.uuid.clone() });
                        }
                    },
                    |ui| {
                        if ui.add(egui::Button::new(RichText::new("Fermer").color(TITLE())).fill(PRIMARY())).clicked() {
                            acts.push(Act::Close);
                        }
                    },
                );
                ui.allocate_rect(area, Sense::hover());
            });
        if !open {
            acts.push(Act::Close);
        }
        ask_modals(ctx, d, src, &mut acts);
        acts
    }

    /// État d'un filtre audio dans le moteur de la tranche, s'il y en a une.
    fn audio_filter_state(&self, parent: &str, src: &Source, f: &Source) -> Option<(String, Color32)> {
        if !crate::audio::is_audio_filter(&f.id) {
            return None;
        }
        let strip = self.strips.iter().find(|s| s.uuid == parent)?;
        let i = src.filters.iter().filter(|x| crate::audio::is_audio_filter(&x.id)).position(|x| x.uuid == f.uuid)?;
        let c = strip.chain.lock().unwrap_or_else(|e| e.into_inner());
        Some(if !f.enabled {
            ("Désactivé : le son passe sans ce filtre".to_owned(), ICON())
        } else if let Some(p) = c.problem(i) {
            (format!("Ignoré : {p}"), WARNING())
        } else if c.info().is_none() {
            ("Enregistré ; appliqué dès que le périphérique est mesuré".to_owned(), INFO())
        } else {
            ("Appliqué avant le vumètre, au bit près comme OBS".to_owned(), METER_GREEN())
        })
    }
}

/// Une liste de filtres avec sa barre (+ − ↑ ↓).
#[allow(clippy::too_many_arguments)]
fn filter_list(
    ui: &mut egui::Ui,
    d: &mut Dialog,
    src: &Source,
    flags: u32,
    is_async: bool,
    title: &str,
    items: &[&Source],
    can_paste: bool,
    acts: &mut Vec<Act>,
) {
    ui.label(RichText::new(title).font(medium(14.0)).color(TITLE()));
    ui.add_space(4.0);
    let bar_h = 30.0;
    let max = ui.max_rect();
    let list = Rect::from_min_max(ui.cursor().min, Pos2::new(max.right(), max.bottom() - bar_h - 4.0));
    ui.painter().rect(list, 4.0, WRAPPER(), Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
    let mut lu = ui.new_child(egui::UiBuilder::new().id_salt("lignes").max_rect(list.shrink(3.0)));
    let bg = lu.interact(list, lu.scope_id().with("fond"), Sense::click());
    egui::ScrollArea::vertical().id_salt("defilement").auto_shrink(false).show(&mut lu, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for f in items {
            row(ui, d, src, flags, is_async, f, can_paste, acts);
        }
    });
    // Clic droit dans le vide : Ajouter et Coller.
    bg.context_menu(|ui| context_menu(ui, d, src, flags, is_async, None, can_paste, acts));
    let hovered = ui.rect_contains_pointer(list);
    let sel_here = d.sel.as_ref().filter(|u| items.iter().any(|f| &f.uuid == *u)).cloned();
    if hovered
        && d.rename.is_none()
        && d.ask.is_none()
        && let Some(u) = &sel_here
    {
        let (f2, del) = ui.input(|i| (i.key_pressed(egui::Key::F2), i.key_pressed(egui::Key::Delete)));
        if f2 && let Some(f) = items.iter().find(|f| &f.uuid == u) {
            d.rename = Some((u.clone(), f.name.clone(), true));
        }
        if del && let Some(f) = items.iter().find(|f| &f.uuid == u) {
            d.ask = Some(Ask::Remove { filter: u.clone(), name: f.name.clone() });
        }
    }

    // Barre du bas, comme sous chaque liste d'OBS.
    let bar = Rect::from_min_max(Pos2::new(max.left(), max.bottom() - bar_h), max.max);
    let mut b = ui.new_child(
        egui::UiBuilder::new().id_salt("barre").max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    b.spacing_mut().item_spacing.x = 2.0;
    let add = icon_button(&mut b, icon::PLUS, ICON(), "Ajouter");
    egui::Popup::menu(&add).show(|ui| add_menu(ui, d, src, flags, is_async));
    let i = sel_here.as_ref().and_then(|u| items.iter().position(|f| &f.uuid == u));
    if b.add_enabled_ui(i.is_some(), |ui| icon_button(ui, icon::MINUS, ICON(), "Supprimer")).inner.clicked()
        && let Some(i) = i
    {
        d.ask = Some(Ask::Remove { filter: items[i].uuid.clone(), name: items[i].name.clone() });
    }
    let up = i.is_some_and(|i| i > 0);
    let down = i.is_some_and(|i| i + 1 < items.len());
    if b.add_enabled_ui(up, |ui| icon_button(ui, icon::CARET_UP, ICON(), "Déplacer vers le haut")).inner.clicked()
        && let Some(i) = i
    {
        acts.push(Act::Move(items[i].uuid.clone(), true));
    }
    if b.add_enabled_ui(down, |ui| icon_button(ui, icon::CARET_DOWN, ICON(), "Déplacer vers le bas")).inner.clicked()
        && let Some(i) = i
    {
        acts.push(Act::Move(items[i].uuid.clone(), false));
    }
}

/// Une ligne : case de visibilité (œil) et nom, ou champ de renommage.
#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut egui::Ui,
    d: &mut Dialog,
    src: &Source,
    flags: u32,
    is_async: bool,
    f: &Source,
    can_paste: bool,
    acts: &mut Vec<Act>,
) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::click());
    let sel = d.sel.as_deref() == Some(f.uuid.as_str());
    let p = ui.painter();
    if sel {
        p.rect(rect, 3.0, PRIMARY(), Stroke::new(1.0, ACCENT()), egui::StrokeKind::Inside);
    } else if resp.hovered() {
        p.rect(rect, 3.0, HOVER_BG(), Stroke::new(1.0, HOVER_EDGE()), egui::StrokeKind::Inside);
    }
    let eye = Rect::from_center_size(Pos2::new(rect.left() + 16.0, rect.center().y), egui::vec2(24.0, 24.0));
    let er = ui.interact(eye, ui.scope_id().with(("œil", &f.uuid)), Sense::click());
    let glyph = if f.enabled { icon::EYE } else { icon::EYE_SLASH };
    let tip = if f.enabled { "Masquer" } else { "Afficher" };
    if er.hovered() {
        ui.painter().rect_filled(eye, 4.0, BACKGROUND());
    }
    ui.painter().text(
        eye.center(),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(15.0),
        if er.hovered() || sel { TITLE() } else { ICON() },
    );
    let er = er.on_hover_text(tip);
    er.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, true, f.enabled, format!("Visible : {}", f.name))
    });
    if er.clicked() {
        acts.push(Act::Toggle(f.uuid.clone(), !f.enabled));
    }
    let text_rect =
        Rect::from_min_max(Pos2::new(eye.right() + 8.0, rect.top()), Pos2::new(rect.right() - 6.0, rect.bottom()));
    let renaming = d.rename.as_ref().is_some_and(|(u, _, _)| u == &f.uuid);
    if renaming {
        let (_, text, focus) = d.rename.as_mut().expect("renommage en cours");
        let mut cu = ui.new_child(egui::UiBuilder::new().max_rect(text_rect.shrink2(egui::vec2(0.0, 3.0))));
        let r = cu.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY));
        if std::mem::take(focus) {
            r.request_focus();
            if let Some(mut st) = egui::TextEdit::load_state(cu.ctx(), r.id) {
                let all = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(text.chars().count()),
                );
                st.cursor.set_char_range(Some(all));
                st.store(cu.ctx(), r.id);
            }
        }
        let esc = cu.input(|i| i.key_pressed(egui::Key::Escape));
        if esc {
            d.rename = None;
        } else if r.lost_focus() {
            let (u, text, _) = d.rename.take().expect("renommage en cours");
            // `FilterNameEdited` : vide, inchangé ou déjà pris, rien ne change.
            let name = text.trim().to_owned();
            if name.is_empty() {
                d.ask = Some(Ask::Info(Warn::Empty));
            } else if name != f.name {
                if src.filters.iter().any(|x| x.name == name) {
                    d.ask = Some(Ask::Info(Warn::Exists));
                } else {
                    acts.push(Act::Rename(u, name));
                }
            }
        }
    } else {
        let color = if !f.enabled {
            ICON()
        } else if sel {
            TITLE()
        } else {
            PARAGRAPH()
        };
        let g = ui.painter().layout_no_wrap(f.name.clone(), text_font(14.0), color);
        ui.painter().with_clip_rect(text_rect).galley(
            Pos2::new(text_rect.left(), rect.center().y - g.size().y / 2.0),
            g,
            color,
        );
    }
    let resp = resp.on_hover_text(pf::display_name(crate::doc::filter_type(f)));
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, sel, &f.name));
    if resp.clicked() || resp.secondary_clicked() {
        acts.push(Act::Select(is_async, f.uuid.clone()));
    }
    if resp.double_clicked() {
        d.rename = Some((f.uuid.clone(), f.name.clone(), true));
    }
    resp.context_menu(|ui| context_menu(ui, d, src, flags, is_async, Some(f), can_paste, acts));
}

/// Menu « Ajouter » d'une liste : les types compatibles, triés par nom.
fn add_menu(ui: &mut egui::Ui, d: &mut Dialog, src: &Source, flags: u32, is_async: bool) {
    ui.set_min_width(260.0);
    let types = pf::addable(is_async, flags);
    if types.is_empty() {
        ui.label(RichText::new("Aucun filtre pour cette source").color(ICON()));
    }
    for t in types {
        if ui.button(t.name).clicked() {
            d.ask = Some(Ask::Name { add: Some(t), dup: None, text: free_name(t.name, src), warn: None, focus: true });
        }
    }
}

/// Clic droit (`CustomContextMenu`).
#[allow(clippy::too_many_arguments)]
fn context_menu(
    ui: &mut egui::Ui,
    d: &mut Dialog,
    src: &Source,
    flags: u32,
    is_async: bool,
    f: Option<&Source>,
    can_paste: bool,
    acts: &mut Vec<Act>,
) {
    ui.set_min_width(200.0);
    if !pf::addable(is_async, flags).is_empty() {
        ui.menu_button(format!("{}  Ajouter", icon::PLUS), |ui| add_menu(ui, d, src, flags, is_async));
    }
    if let Some(f) = f {
        ui.separator();
        if ui.button(format!("{}  Dupliquer", icon::COPY)).clicked() {
            d.ask = Some(Ask::Name {
                add: None,
                dup: Some(f.uuid.clone()),
                text: free_name(&f.name, src),
                warn: None,
                focus: true,
            });
        }
        ui.separator();
        if ui.add(egui::Button::new(format!("{}  Renommer", icon::PENCIL_SIMPLE)).shortcut_text("F2")).clicked() {
            d.rename = Some((f.uuid.clone(), f.name.clone(), true));
        }
        if ui.add(egui::Button::new(format!("{}  Supprimer", icon::TRASH)).shortcut_text("Suppr")).clicked() {
            d.ask = Some(Ask::Remove { filter: f.uuid.clone(), name: f.name.clone() });
        }
        ui.separator();
        if ui.button(format!("{}  Copier", icon::COPY_SIMPLE)).clicked() {
            acts.push(Act::Copy(f.uuid.clone()));
        }
    }
    if ui.add_enabled(can_paste, egui::Button::new(format!("{}  Coller", icon::CLIPBOARD_TEXT))).clicked() {
        acts.push(Act::Paste);
    }
}

/// Partie droite : propriétés du filtre choisi.
fn properties_panel(
    ui: &mut egui::Ui,
    d: &mut Dialog,
    selected: Option<&Source>,
    built: Option<&(obs_properties::Properties, obs_data::Data)>,
    audio_state: Option<(String, Color32)>,
    empty: bool,
    acts: &mut Vec<Act>,
) {
    let r = ui.max_rect();
    ui.painter().rect(r, 4.0, SECTION(), Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink(14.0)));
    let ui = &mut inner;
    let Some(f) = selected else {
        let t = if empty {
            "Aucun filtre. Ajoutez-en un avec le bouton + sous une liste."
        } else {
            "Choisissez un filtre pour voir ses propriétés."
        };
        ui.label(RichText::new(t).color(ICON()));
        return;
    };
    let kind = crate::doc::filter_type(f);
    ui.horizontal(|ui| {
        ui.label(RichText::new(&f.name).font(medium(16.0)).color(TITLE()));
        let type_name = pf::display_name(kind);
        if type_name != f.name {
            ui.label(RichText::new(type_name).color(ICON()));
        }
    });
    let (state, col) = audio_state.unwrap_or_else(|| {
        if !f.enabled {
            ("Masqué : la source s'affiche sans ce filtre".to_owned(), ICON())
        } else if built.is_none() {
            ("Gardé dans la collection, sans effet : ce filtre n'est pas disponible ici".to_owned(), WARNING())
        } else if pf::info(kind).is_some_and(|t| t.flags & pf::VIDEO != 0) {
            ("Appliqué à l'image".to_owned(), METER_GREEN())
        } else {
            ("Enregistré dans la collection".to_owned(), ICON())
        }
    });
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 16.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 3.5, col);
        ui.label(RichText::new(state).small().color(col));
    });
    ui.add_space(10.0);
    let mut edits = Vec::new();
    egui::ScrollArea::vertical().id_salt(("filtre-proprietes", &f.uuid)).auto_shrink(false).show(
        ui,
        |ui| match built {
            Some((props, eff)) if props.is_empty() => {
                ui.label(RichText::new("Ce filtre n'a pas de propriété.").color(ICON()));
                let _ = eff;
            }
            Some((props, eff)) => view(ui, props, eff, &mut d.view, &mut edits),
            None => {
                ui.label(
                    RichText::new(format!(
                        "{}  Les propriétés de ce type de filtre arrivent avec son portage ; ses réglages enregistrés \
                     sont gardés tels quels.",
                        icon::HOURGLASS_MEDIUM
                    ))
                    .color(ICON()),
                );
            }
        },
    );
    if !edits.is_empty() {
        acts.push(Act::Edits(f.uuid.clone(), edits));
    }
}

/// Questions : nom du filtre, suppression, valeurs par défaut, nom refusé.
fn ask_modals(ctx: &egui::Context, d: &mut Dialog, src: &Source, acts: &mut Vec<Act>) {
    let Some(ask) = d.ask.as_mut() else { return };
    let mut done = false;
    match ask {
        Ask::Name { add, dup, text, warn, focus } => {
            crate::fenetre::Modal::new(egui::Id::unique(("filtre-nom", &d.uuid))).show(ctx, |ui| {
                ui.set_width(380.0);
                crate::fenetre::heading(ui, "Nom du filtre", 16.0);
                ui.add_space(6.0);
                ui.label("Veuillez préciser le nom du filtre");
                let r = ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY));
                if std::mem::take(focus) {
                    r.request_focus();
                    if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), r.id) {
                        let all = egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(text.chars().count()),
                        );
                        st.cursor.set_char_range(Some(all));
                        st.store(ui.ctx(), r.id);
                    }
                }
                if let Some(w) = warn {
                    let (t, x) = w.texts();
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("{}  {t} : {x}", icon::WARNING)).color(WARNING()));
                }
                ui.add_space(8.0);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let mut ok = enter;
                egui::Sides::new().show(
                    ui,
                    |_| {},
                    |ui| {
                        if crate::fenetre::cancel(ui, "Annuler") {
                            done = true;
                        }
                        if ui.add(egui::Button::new(RichText::new("OK").color(TITLE())).fill(PRIMARY())).clicked() {
                            ok = true;
                        }
                    },
                );
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    done = true;
                }
                if ok && !done {
                    let name = text.trim().to_owned();
                    if name.is_empty() {
                        *warn = Some(Warn::Empty);
                        *focus = true;
                    } else if src.filters.iter().any(|f| f.name == name) {
                        *warn = Some(Warn::Exists);
                        *focus = true;
                    } else {
                        match (&*add, &*dup) {
                            (Some(t), _) => acts.push(Act::Add(t, name)),
                            (None, Some(from)) => acts.push(Act::Duplicate(from.clone(), name)),
                            _ => {}
                        }
                        done = true;
                    }
                }
            });
        }
        Ask::Remove { filter, name } => {
            crate::fenetre::Modal::new(egui::Id::unique(("filtre-supprimer", &d.uuid))).show(ctx, |ui| {
                ui.set_width(360.0);
                crate::fenetre::heading(ui, "Confirmer la suppression", 16.0);
                ui.add_space(6.0);
                ui.label(format!("Êtes-vous sûr de vouloir supprimer « {name} » ?"));
                ui.add_space(10.0);
                egui::Sides::new().show(
                    ui,
                    |_| {},
                    |ui| {
                        if crate::fenetre::cancel(ui, "Non") {
                            done = true;
                        }
                        if ui.add(egui::Button::new(RichText::new("Oui").color(TITLE())).fill(PRIMARY())).clicked() {
                            acts.push(Act::Remove(filter.clone()));
                            done = true;
                        }
                    },
                );
            });
        }
        Ask::Reset { filter } => {
            crate::fenetre::Modal::new(egui::Id::unique(("filtre-defaut", &d.uuid))).show(ctx, |ui| {
                ui.set_width(380.0);
                crate::fenetre::heading(ui, "Réinitialiser les propriétés", 16.0);
                ui.add_space(6.0);
                ui.label(
                    "Êtes-vous sûr de vouloir réinitialiser les propriétés actuelles à leurs valeurs par défaut ?",
                );
                ui.add_space(10.0);
                egui::Sides::new().show(
                    ui,
                    |_| {},
                    |ui| {
                        if crate::fenetre::cancel(ui, "Non") {
                            done = true;
                        }
                        if ui.add(egui::Button::new(RichText::new("Oui").color(TITLE())).fill(PRIMARY())).clicked() {
                            acts.push(Act::Reset(filter.clone()));
                            done = true;
                        }
                    },
                );
            });
        }
        Ask::Info(w) => {
            let (t, x) = w.texts();
            crate::fenetre::Modal::new(egui::Id::unique(("filtre-info", &d.uuid))).show(ctx, |ui| {
                ui.set_width(340.0);
                crate::fenetre::heading(ui, t, 16.0);
                ui.add_space(6.0);
                ui.label(x);
                ui.add_space(10.0);
                egui::Sides::new().show(
                    ui,
                    |_| {},
                    |ui| {
                        let ok = egui::Button::new(RichText::new("OK").color(TITLE())).fill(PRIMARY());
                        if ui.add(ok).clicked() || crate::fenetre::closing() {
                            done = true;
                        }
                    },
                );
            });
        }
    }
    if done {
        d.ask = None;
    }
}
