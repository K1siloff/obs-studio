//! Docks Internet personnalisés (`OBSBasic_Browser.cpp`,
//! `OBSExtraBrowsers`) : des pages web dans des blocs de la disposition.
//!
//! Même réglage qu'OBS : `ExtraBrowserDocks` de `[BasicWindow]` dans
//! user.ini, tableau JSON `{title, url, uuid}` (uuid sans accolades ni
//! tirets). Docks > « Docks Internet personnalisés... » ouvre le tableau
//! d'OBS (nom du dock, URL, corbeille, ligne vide pour en ajouter) ;
//! Appliquer ou Fermer crée, met à jour ou retire les docks. Un dock créé
//! s'ouvre dans sa propre fenêtre, comme le dock flottant d'OBS.
//!
//! Le navigateur est WebView2 (le moteur d'Edge fourni avec Windows) au lieu
//! du CEF d'OBS ; ses cookies sont rangés dans
//! `%APPDATA%\obs-rs-studio\navigateur`. Les tableaux de bord Twitch en
//! fenêtre surgissante reçoivent le même script de démarrage qu'OBS
//! (`document.referrer`). La page est une vraie fenêtre posée sur le bloc :
//! elle est cachée quand un menu ou une boîte de dialogue s'ouvre par-dessus.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_config::{Config, OpenType};
use std::path::Path;

/// Un dock Internet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserDock {
    pub title: String,
    pub url: String,
    pub uuid: String,
}

/// Serveur local du plugin « Multichat » (Twitch + TikTok) : sa page ne
/// répond que dans OBS, qui charge le plugin.
const MULTICHAT_PLUGIN: &str = "http://127.0.0.1:21213";

impl BrowserDock {
    /// Dock d'un plugin d'OBS que le bloc « Chat » remplace ici : il reste
    /// dans user.ini pour OBS, mais n'est pas affiché.
    pub fn replaced_by_chat(&self) -> bool {
        self.url.trim_end_matches('/') == MULTICHAT_PLUGIN || self.url.starts_with(&format!("{MULTICHAT_PLUGIN}/"))
    }

    /// Identifiant du bloc dans la disposition.
    pub fn id(&self) -> u64 {
        dock_id(&self.uuid)
    }
}

/// FNV-1a 64 bits de l'uuid : identifiant stable d'un dock.
pub fn dock_id(uuid: &str) -> u64 {
    uuid.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// `QUuid::createUuid().toString()` sans `{}` ni `-`.
pub fn new_uuid() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// `LoadExtraBrowserDocks` : JSON invalide, aucun dock.
pub fn parse(json: &str) -> Vec<BrowserDock> {
    let Ok(serde_json::Value::Array(a)) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    a.iter()
        .map(|v| {
            let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_owned();
            let uuid = s("uuid");
            // `AddExtraBrowserDock` : uuid vide, un nouveau.
            let uuid = if uuid.is_empty() { new_uuid() } else { uuid.replace(['{', '}', '-'], "") };
            BrowserDock { title: s("title"), url: s("url"), uuid }
        })
        .collect()
}

/// `SaveExtraBrowserDocks` : `Json(array).dump()` de json11 (pas d'espaces,
/// clés dans l'ordre alphabétique).
pub fn dump(list: &[BrowserDock]) -> String {
    let items: Vec<_> =
        list.iter().map(|d| serde_json::json!({"title": d.title, "url": d.url, "uuid": d.uuid})).collect();
    serde_json::Value::Array(items).to_string()
}

pub fn read(dir: Option<&Path>) -> Vec<BrowserDock> {
    dir.and_then(|d| Config::open(d.join("user.ini"), OpenType::Existing).ok())
        .and_then(|c| c.get_string("BasicWindow", "ExtraBrowserDocks").map(parse))
        .unwrap_or_default()
}

/// Script de démarrage des tableaux de bord Twitch en fenêtre surgissante
/// (`AddExtraBrowserDock`).
pub fn startup_script(url: &str) -> Option<String> {
    if !(url.contains("twitch.tv/popout") && url.contains("dashboard/live")) {
        return None;
    }
    let rest = &url[url.find("twitch.tv/popout/")? + "twitch.tv/popout/".len()..];
    let user = rest.split('/').next().filter(|u| !u.is_empty() && rest.contains('/'))?;
    Some(format!(
        "Object.defineProperty(document, 'referrer', {{ get: () => 'https://twitch.tv/{user}/dashboard/live'}});"
    ))
}

/// Ligne du tableau (`ExtraBrowsersModel::Item`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub title: String,
    pub url: String,
    /// Dock existant (`prevIdx`), ou nouveau.
    pub uuid: Option<String>,
}

/// Le dialogue « Docks Internet personnalisés ».
#[derive(Clone, Debug, Default)]
pub struct Dialog {
    pub rows: Vec<Row>,
    pub new_title: String,
    pub new_url: String,
}

impl Dialog {
    pub fn new(list: &[BrowserDock]) -> Self {
        Self {
            rows: list
                .iter()
                .map(|d| Row { title: d.title.clone(), url: d.url.clone(), uuid: Some(d.uuid.clone()) })
                .collect(),
            ..Default::default()
        }
    }

    /// `CheckToAdd` : la ligne vide devient un dock quand nom et URL sont
    /// remplis.
    pub fn check_to_add(&mut self) {
        if self.new_title.is_empty() || self.new_url.is_empty() {
            return;
        }
        self.rows.push(Row {
            title: std::mem::take(&mut self.new_title),
            url: std::mem::take(&mut self.new_url),
            uuid: None,
        });
    }

    /// `Apply` : nouvelle liste (dans l'ordre du tableau) et docks créés.
    pub fn apply(&mut self) -> (Vec<BrowserDock>, Vec<u64>) {
        self.check_to_add();
        let mut created = Vec::new();
        let list = self
            .rows
            .iter_mut()
            .map(|r| {
                let uuid = r.uuid.get_or_insert_with(|| {
                    let u = new_uuid();
                    created.push(dock_id(&u));
                    u
                });
                BrowserDock { title: r.title.clone(), url: r.url.clone(), uuid: uuid.clone() }
            })
            .collect();
        (list, created)
    }
}

#[cfg(windows)]
pub use views::Views;

#[cfg(windows)]
mod views {
    use eframe::egui;
    use std::collections::HashMap;
    use wry::dpi::{PhysicalPosition, PhysicalSize};
    use wry::{Rect, WebContext, WebView, WebViewBuilder, WebViewExtWindows};

    struct View {
        web: WebView,
        parent: isize,
        url: String,
        visible: bool,
        /// Image où le bloc a été dessiné.
        seen: u64,
        /// Place du bloc (points) et fenêtre principale ou non.
        rect: egui::Rect,
        root: bool,
    }

    /// Les pages ouvertes, une par dock.
    #[derive(Default)]
    pub struct Views {
        context: Option<WebContext>,
        views: HashMap<u64, View>,
        frame: u64,
        /// Fenêtres des blocs détachés, par titre.
        windows: HashMap<egui::ViewportId, (String, isize)>,
    }

    impl Views {
        /// HWND de la fenêtre où l'on dessine.
        pub fn parent_of(&mut self, ui: &egui::Ui, main: isize, title: &str) -> Option<isize> {
            let vid = ui.ctx().viewport_id();
            // La page n'est posée que sur une fenêtre affichée : créée
            // avant le premier affichage, WebView2 laisse la fenêtre réduite.
            let ready = |h: isize| obs_platform::window_visible(h) && !obs_platform::window_minimized(h);
            if vid == egui::ViewportId::ROOT {
                return (main != 0 && ready(main)).then_some(main);
            }
            if let Some((t, h)) = self.windows.get(&vid)
                && t == title
                && ready(*h)
            {
                return Some(*h);
            }
            let h =
                obs_platform::find_main_windows(&[std::process::id()], title).first().copied().filter(|h| ready(*h))?;
            self.windows.insert(vid, (title.to_owned(), h));
            Some(h)
        }

        /// Place la page du dock `id` sur `rect` (points) de la fenêtre
        /// `parent`, en la créant si besoin.
        #[allow(clippy::too_many_arguments)]
        pub fn place(
            &mut self,
            id: u64,
            url: &str,
            script: Option<String>,
            parent: isize,
            root: bool,
            rect: egui::Rect,
            ppp: f32,
        ) -> Result<(), String> {
            let bounds = Rect {
                position: PhysicalPosition::new((rect.min.x * ppp).round() as i32, (rect.min.y * ppp).round() as i32)
                    .into(),
                size: PhysicalSize::new(
                    (rect.width() * ppp).round().max(1.0) as u32,
                    (rect.height() * ppp).round().max(1.0) as u32,
                )
                .into(),
            };
            if !self.views.contains_key(&id) {
                let dir = std::env::var_os("APPDATA")
                    .map(|d| std::path::PathBuf::from(d).join("obs-rs-studio").join("navigateur"));
                let ctx = self.context.get_or_insert_with(|| WebContext::new(dir));
                let mut b = WebViewBuilder::new_with_web_context(ctx).with_url(url).with_bounds(bounds);
                if let Some(s) = script {
                    b = b.with_initialization_script(s);
                }
                let web = b.build_as_child(&obs_platform::HwndParent(parent)).map_err(|e| e.to_string())?;
                log::info!("Browser dock created");
                self.views
                    .insert(id, View { web, parent, url: url.to_owned(), visible: true, seen: self.frame, rect, root });
                return Ok(());
            }
            let v = self.views.get_mut(&id).expect("vue présente");
            if v.parent != parent {
                v.web.reparent(parent).map_err(|e| e.to_string())?;
                v.parent = parent;
            }
            if v.url != url {
                v.web.load_url(url).map_err(|e| e.to_string())?;
                v.url = url.to_owned();
            }
            let _ = v.web.set_bounds(bounds);
            v.seen = self.frame;
            v.rect = rect;
            v.root = root;
            Ok(())
        }

        /// Fin d'image : les pages des blocs non dessinés (onglet caché,
        /// bloc fermé) ou recouverts par un menu ou une fenêtre de l'interface sont cachées ; celles des
        /// docks retirés sont détruites.
        pub fn end_frame(&mut self, ctx: &egui::Context, exists: impl Fn(u64) -> bool) {
            let covered = ctx.any_popup_open() || ctx.memory(|m| m.top_modal_layer().is_some());
            // Fenêtres de l'interface (boîtes de dialogue) au-dessus d'un bloc.
            let windows: Vec<egui::Rect> = ctx.memory(|m| {
                m.areas()
                    .visible_layer_ids()
                    .into_iter()
                    .filter(|l| matches!(l.order, egui::Order::Middle | egui::Order::Foreground))
                    .filter_map(|l| m.area_rect(l.id))
                    .collect()
            });
            self.views.retain(|id, _| exists(*id));
            for v in self.views.values_mut() {
                let over = v.root && windows.iter().any(|w| w.intersects(v.rect));
                let show = v.seen == self.frame && !covered && !over;
                if show != v.visible {
                    let _ = v.web.set_visible(show);
                    v.visible = show;
                }
            }
            self.frame += 1;
        }
    }
}

impl App {
    /// Titre d'un dock Internet.
    /// Les docks Internet affichés (sans ceux que le bloc « Chat »
    /// remplace).
    pub(crate) fn shown_browser_docks(&self) -> impl Iterator<Item = &BrowserDock> {
        self.browser_docks.iter().filter(|d| !d.replaced_by_chat())
    }

    pub(crate) fn browser_title(&self, id: u64) -> String {
        self.browser_docks.iter().find(|d| d.id() == id).map_or_else(|| "Dock Internet".to_owned(), |d| d.title.clone())
    }

    /// Contenu d'un dock Internet.
    pub(crate) fn browser_dock_ui(&mut self, ui: &mut egui::Ui, id: u64) {
        let Some(d) = self.browser_docks.iter().find(|d| d.id() == id).cloned() else { return };
        let rect = ui.max_rect();
        ui.allocate_rect(rect, egui::Sense::hover());
        #[cfg(windows)]
        if !self.test {
            let title = if ui.ctx().viewport_id() == egui::ViewportId::ROOT {
                String::new()
            } else {
                crate::layout::detached_title(&d.title)
            };
            let root = ui.ctx().viewport_id() == egui::ViewportId::ROOT;
            let main = self.main_hwnd;
            if let Some(parent) = self.browser_views.parent_of(ui, main, &title) {
                let ppp = ui.ctx().pixels_per_point();
                match self.browser_views.place(id, &d.url, startup_script(&d.url), parent, root, rect, ppp) {
                    Ok(()) => return,
                    Err(e) => {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            format!("{}  WebView2 indisponible : {e}", icon::WARNING),
                            medium(13.0),
                            WARNING(),
                        );
                        return;
                    }
                }
            }
        }
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("{}  {}", icon::GLOBE, d.url),
            medium(13.0),
            PARAGRAPH(),
        );
    }

    /// Fin d'image des pages ouvertes.
    pub(crate) fn browser_end_frame(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        {
            let ids: Vec<u64> = self.shown_browser_docks().map(BrowserDock::id).collect();
            self.browser_views.end_frame(ctx, |id| ids.contains(&id));
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    /// `ManageExtraBrowserDocks`
    pub(crate) fn open_browser_dialog(&mut self) {
        if self.browser_dialog.is_none() {
            self.browser_dialog = Some(Dialog::new(&self.browser_docks));
        }
    }

    /// `ExtraBrowsersModel::Apply` puis `SaveExtraBrowserDocks`.
    pub(crate) fn apply_browser_dialog(&mut self) {
        let Some(dlg) = self.browser_dialog.as_mut() else { return };
        let (list, created) = dlg.apply();
        let old: Vec<u64> = self.browser_docks.iter().map(|d| d.id()).collect();
        let new: Vec<u64> = list.iter().map(|d| d.id()).collect();
        for id in old.iter().filter(|id| !new.contains(id)) {
            self.layout.hide(crate::layout::Dock::Browser(*id));
        }
        self.browser_docks = list;
        for id in created {
            // `firstCreate` : le dock s'ouvre flottant.
            self.layout.detach(crate::layout::Dock::Browser(id), None);
        }
        self.save_browser_docks();
    }

    fn save_browser_docks(&mut self) {
        // OBS ouvert réécrirait user.ini en se fermant.
        if !self.can_manage() {
            return;
        }
        let Some(dir) = self.dir.clone() else { return };
        let json = dump(&self.browser_docks);
        let res = Config::open(dir.join("user.ini"), OpenType::Always).and_then(|mut c| {
            c.set_string("BasicWindow", "ExtraBrowserDocks", &json);
            c.save_safe("tmp", None)
        });
        if let Err(e) = res {
            self.notify(format!("user.ini non écrit : {e:?}"));
        }
    }

    /// Fenêtre « Docks Internet personnalisés ».
    pub(crate) fn browser_dialog_window(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.browser_dialog.take() else { return };
        let mut open = true;
        let mut apply = false;
        let mut close = false;
        crate::fenetre::Window::new("Docks Internet personnalisés")
            .open(&mut open)
            .collapsible(false)
            .default_width(620.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Ajoutez des docks en leur donnant un nom et une URL, puis cliquez sur Appliquer ou \
                         Fermer pour les ouvrir. Vous pouvez en ajouter ou en supprimer à tout moment.",
                    )
                    .color(PARAGRAPH()),
                );
                ui.add_space(6.0);
                let mut remove = None;
                egui::Grid::new("docks-internet").num_columns(3).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label(RichText::new("Nom du dock").strong());
                    ui.label(RichText::new("URL").strong());
                    ui.label("");
                    ui.end_row();
                    for (i, r) in dlg.rows.iter_mut().enumerate() {
                        let t = ui.add(egui::TextEdit::singleline(&mut r.title).desired_width(180.0));
                        t.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("Nom du dock {}", i + 1))
                        });
                        let u = ui.add(egui::TextEdit::singleline(&mut r.url).desired_width(340.0));
                        u.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("URL {}", i + 1))
                        });
                        if ui.button(icon::TRASH).on_hover_text("Supprimer").clicked() {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                    let t = ui.add(egui::TextEdit::singleline(&mut dlg.new_title).desired_width(180.0));
                    t.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Nom du nouveau dock"));
                    let u = ui.add(egui::TextEdit::singleline(&mut dlg.new_url).desired_width(340.0));
                    u.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "URL du nouveau dock"));
                    if t.lost_focus() || u.lost_focus() {
                        dlg.check_to_add();
                    }
                    ui.label("");
                    ui.end_row();
                });
                if let Some(i) = remove {
                    dlg.rows.remove(i);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Appliquer").clicked() {
                        apply = true;
                    }
                    if ui.button("Fermer").clicked() {
                        close = true;
                    }
                });
            });
        self.browser_dialog = Some(dlg);
        if apply || close || !open {
            // `closeEvent` applique aussi.
            self.apply_browser_dialog();
        }
        if close || !open {
            self.browser_dialog = None;
        } else if apply && let Some(d) = self.browser_dialog.as_mut() {
            // `Reset` : le tableau reprend la liste appliquée.
            *d = Dialog::new(&self.browser_docks);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reglage_d_obs() {
        let json = r#"[{"title":"Chat","url":"https://www.twitch.tv/popout/moi/chat","uuid":"0a1b2c3d4e5f60718293a4b5c6d7e8f9"},{"title":"Sans id","url":"https://exemple.org"}]"#;
        let l = parse(json);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].title, "Chat");
        assert_eq!(l[1].uuid.len(), 32);
        assert!(l[1].uuid.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(dump(&l[..1]), json.split(",{\"title\":\"Sans").next().unwrap().to_owned() + "]");
        assert!(parse("pas du json").is_empty());
        assert_ne!(dock_id("a"), dock_id("b"));
    }

    #[test]
    fn script_des_tableaux_de_bord_twitch() {
        assert!(startup_script("https://dashboard.twitch.tv/popout/u/moi/stream-manager").is_none());
        assert_eq!(
            startup_script("https://www.twitch.tv/popout/moi/dashboard/live/chat").as_deref(),
            Some("Object.defineProperty(document, 'referrer', { get: () => 'https://twitch.tv/moi/dashboard/live'});")
        );
    }

    #[test]
    fn tableau_comme_obs() {
        let mut d = Dialog::new(&[BrowserDock { title: "A".into(), url: "https://a".into(), uuid: "u1".into() }]);
        d.new_title = "B".into();
        d.check_to_add();
        assert_eq!(d.rows.len(), 1, "URL manquante : pas encore de ligne");
        d.new_url = "https://b".into();
        d.rows[0].title = "A2".into();
        let (list, created) = d.apply();
        assert_eq!(list.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(), ["A2", "B"]);
        assert_eq!(list[0].uuid, "u1");
        assert_eq!(created, [list[1].id()]);
        assert!(d.new_title.is_empty() && d.new_url.is_empty());
    }
}
