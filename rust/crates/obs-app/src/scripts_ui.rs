//! Outils > Scripts (`ScriptsTool`) et « Journal du script »
//! (`ScriptLogWindow`) des outils d'OBS.
//!
//! Liste triée des scripts, ajout (plusieurs fichiers), suppression,
//! rechargement, valeurs par défaut, ouverture du fichier, journal ; à
//! droite la description (texte ou HTML simple, liens confirmés) et les
//! propriétés du script (`OBSPropertiesView` : la valeur part dans les
//! réglages, puis `script_update`, puis le rappel « modifié »). La ligne
//! choisie est gardée dans `user.ini` (`[scripts-tool] prevScriptRow`).

use crate::App;
use crate::props::{Edit, ViewState};
use crate::scripting_lua::LProps;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_config::{Config, OpenType};
use obs_properties::ButtonType;

/// La fenêtre ouverte.
pub(crate) struct Dialog {
    /// Script choisi (identifiant interne).
    pub selected: Option<u64>,
    pub view: Option<View>,
    /// Lien de la description ou d'un bouton URL à confirmer : titre,
    /// texte, adresse.
    pub confirm: Option<(String, String, String)>,
    /// Onglet : 0 Scripts, 1 Paramètres Python.
    pub tab: u8,
    /// « Python est déjà chargé » à montrer (texte du message).
    pub python_notice: Option<String>,
}

/// `PythonSettings.PythonInstallPath64bit`
const PYTHON_PATH_LABEL: &str = "Chemin d'installation de Python (64 bits)";

/// Propriétés du script choisi.
pub(crate) struct View {
    pub uid: u64,
    pub props: LProps,
    pub state: ViewState,
}

/// Morceau de description : texte et style.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub link: Option<String>,
    /// Titre `<h1>`…`<h6>` (1 à 6), 0 sinon.
    pub heading: u8,
}

/// Éléments HTML que `QTextHtmlParser::lookupElement` connaît.
const HTML_TAGS: &[&str] = &[
    "a",
    "address",
    "b",
    "big",
    "blockquote",
    "body",
    "br",
    "caption",
    "center",
    "cite",
    "code",
    "dd",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "font",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "hr",
    "html",
    "i",
    "img",
    "kbd",
    "meta",
    "li",
    "nobr",
    "ol",
    "p",
    "pre",
    "qt",
    "s",
    "samp",
    "small",
    "span",
    "strong",
    "sub",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "tt",
    "u",
    "ul",
    "var",
];

/// `Qt::mightBeRichText` : la première balise de la première ligne.
pub(crate) fn might_be_rich(text: &str) -> bool {
    let t = text.trim_start();
    let lower = t.chars().take(5).collect::<String>().to_lowercase();
    if lower.starts_with("<!doc") {
        return true;
    }
    let mut open = None;
    for (i, c) in t.char_indices() {
        if c == '\n' {
            break;
        }
        if c == '&' && t[i + 1..].starts_with("lt;") {
            return true;
        }
        if c == '<' {
            open = Some(i);
            break;
        }
    }
    let Some(open) = open else { return false };
    let Some(close) = t[open..].find('>').map(|c| open + c) else { return false };
    let mut tag = String::new();
    let inner: Vec<char> = t[open + 1..close].chars().collect();
    for (k, c) in inner.iter().enumerate() {
        if c.is_alphanumeric() {
            tag.extend(c.to_lowercase());
        } else if !tag.is_empty() && (c.is_whitespace() || (*c == '/' && k + 1 == inner.len())) {
            break;
        } else if !c.is_whitespace() && (!tag.is_empty() || *c != '!') {
            return false;
        }
    }
    HTML_TAGS.contains(&tag.as_str())
}

fn entity(s: &str) -> Option<char> {
    Some(match s {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        _ => {
            let n = s.strip_prefix('#')?;
            let v = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(v)?
        }
    })
}

/// Description en lignes de morceaux : texte brut (lignes telles quelles)
/// ou HTML simple (espaces regroupés, `<br>`, paragraphes, titres,
/// listes, gras, italique, souligné, liens).
pub(crate) fn parse_description(text: &str) -> Vec<Vec<Span>> {
    if !might_be_rich(text) {
        return text.split('\n').map(|l| vec![Span { text: l.to_owned(), ..Default::default() }]).collect();
    }
    let mut lines: Vec<Vec<Span>> = vec![Vec::new()];
    let mut style = Span::default();
    let (mut bold, mut italic, mut underline) = (0, 0, 0);
    let mut skip = 0;
    let mut space = false;
    let push_text = |lines: &mut Vec<Vec<Span>>, style: &Span, s: &str| {
        let line = lines.last_mut().expect("ligne");
        if let Some(last) = line.last_mut()
            && last.bold == style.bold
            && last.italic == style.italic
            && last.underline == style.underline
            && last.link == style.link
            && last.heading == style.heading
        {
            last.text.push_str(s);
            return;
        }
        line.push(Span { text: s.to_owned(), ..style.clone() });
    };
    let new_line = |lines: &mut Vec<Vec<Span>>| {
        if lines.last().is_some_and(|l| !l.is_empty()) {
            lines.push(Vec::new());
        }
    };
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |i| &r[i + 3..]);
            continue;
        }
        if rest.starts_with('<')
            && let Some(end) = rest.find('>')
        {
            let raw = &rest[1..end];
            rest = &rest[end + 1..];
            let closing = raw.starts_with('/');
            let body = raw.trim_start_matches('/').trim_end_matches('/');
            let name: String = body.chars().take_while(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
            match (name.as_str(), closing) {
                ("head" | "style" | "script" | "title", false) => skip += 1,
                ("head" | "style" | "script" | "title", true) => skip = (skip - 1).max(0),
                ("br", _) => {
                    lines.push(Vec::new());
                    space = false;
                }
                (
                    "p" | "div" | "li" | "ul" | "ol" | "tr" | "center" | "blockquote" | "pre" | "hr" | "dl" | "dt"
                    | "dd",
                    _,
                ) => {
                    new_line(&mut lines);
                    if name == "li" && !closing {
                        push_text(&mut lines, &style, "•  ");
                    }
                    space = false;
                }
                (h, c) if h.len() == 2 && h.starts_with('h') && h.as_bytes()[1].is_ascii_digit() => {
                    new_line(&mut lines);
                    style.heading = if c { 0 } else { h.as_bytes()[1] - b'0' };
                    space = false;
                }
                ("b" | "strong", c) => {
                    bold += if c { -1 } else { 1 };
                    style.bold = bold > 0;
                }
                ("i" | "em" | "cite" | "dfn" | "var", c) => {
                    italic += if c { -1 } else { 1 };
                    style.italic = italic > 0;
                }
                ("u", c) => {
                    underline += if c { -1 } else { 1 };
                    style.underline = underline > 0;
                }
                ("a", true) => style.link = None,
                ("a", false) => {
                    let href = body
                        .find("href")
                        .map(|i| body[i + 4..].trim_start().trim_start_matches('=').trim_start())
                        .map(|v| {
                            let q = v.chars().next().unwrap_or(' ');
                            if q == '"' || q == '\'' {
                                v[1..].split(q).next().unwrap_or("").to_owned()
                            } else {
                                v.split(char::is_whitespace).next().unwrap_or("").to_owned()
                            }
                        });
                    style.link = href;
                }
                _ => {}
            }
            continue;
        }
        let next = rest.find('<').filter(|&i| i > 0).unwrap_or(if rest.starts_with('<') { 1 } else { rest.len() });
        let chunk = &rest[..next];
        rest = &rest[next..];
        if skip > 0 {
            continue;
        }
        // Texte : entités, espaces regroupés.
        let mut out = String::new();
        let mut it = chunk.char_indices().peekable();
        while let Some((i, c)) = it.next() {
            if c == '&'
                && let Some(semi) = chunk[i..].find(';').filter(|&s| s <= 10)
                && let Some(ch) = entity(&chunk[i + 1..i + semi])
            {
                for _ in 0..semi {
                    it.next();
                }
                out.push(ch);
                space = false;
                continue;
            }
            if c.is_whitespace() {
                if !space {
                    out.push(' ');
                }
                space = true;
            } else {
                out.push(c);
                space = false;
            }
        }
        let line_empty = lines.last().is_some_and(Vec::is_empty);
        let out = if line_empty { out.trim_start().to_owned() } else { out };
        if !out.is_empty() {
            push_text(&mut lines, &style, &out);
        }
    }
    while lines.last().is_some_and(Vec::is_empty) && lines.len() > 1 {
        lines.pop();
    }
    lines
}

/// Ligne de la liste des scripts : nom à gauche, fond de sélection.
fn list_row(ui: &mut egui::Ui, selected: bool, text: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, text));
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            Some(PRIMARY())
        } else if resp.hovered() {
            Some(HOVER_BG())
        } else {
            None
        };
        if let Some(f) = fill {
            ui.painter().rect_filled(rect, 3.0, f);
        }
        ui.painter().text(
            rect.left_center() + egui::vec2(6.0, 0.0),
            egui::Align2::LEFT_CENTER,
            text,
            egui::TextStyle::Body.resolve(ui.style()),
            if selected { TITLE() } else { PARAGRAPH() },
        );
    }
    resp
}

fn http_url(link: &str) -> bool {
    link.starts_with("http://") || link.starts_with("https://")
}

/// Chemin de l'ini de l'utilisateur.
fn user_ini(app: &App) -> Option<std::path::PathBuf> {
    Some(app.dir.as_ref()?.join("user.ini"))
}

impl App {
    /// Scripts dans l'ordre de la liste (tri par nom de fichier).
    pub(crate) fn scripts_sorted(&self) -> Vec<(u64, String)> {
        let mut v: Vec<(u64, String)> = self.scripts.list.iter().map(|s| (s.uid, s.file.clone())).collect();
        v.sort_by(|a, b| a.1.cmp(&b.1));
        v
    }

    /// Outils > Scripts.
    pub(crate) fn open_scripts(&mut self) {
        if self.scripts_dialog.is_some() {
            return;
        }
        // `prevScriptRow`
        let row = user_ini(self)
            .and_then(|p| Config::open(p, OpenType::Existing).ok())
            .map_or(0, |c| c.get_int("scripts-tool", "prevScriptRow"));
        let sorted = self.scripts_sorted();
        let selected = usize::try_from(row).ok().and_then(|r| sorted.get(r)).map(|s| s.0);
        self.scripts_dialog = Some(Dialog { selected: None, view: None, confirm: None, tab: 0, python_notice: None });
        self.scripts_select(selected);
    }

    /// `on_scripts_currentRowChanged`
    pub(crate) fn scripts_select(&mut self, uid: Option<u64>) {
        let view = uid.map(|u| View { uid: u, props: self.script_properties(u), state: ViewState::default() });
        if let Some(d) = self.scripts_dialog.as_mut() {
            d.selected = uid;
            d.view = view;
        }
    }

    fn close_scripts(&mut self) {
        let Some(d) = self.scripts_dialog.take() else { return };
        let sorted = self.scripts_sorted();
        let row = d.selected.and_then(|u| sorted.iter().position(|s| s.0 == u)).map_or(-1, |r| r as i64);
        if let Some(p) = user_ini(self)
            && let Ok(mut c) = Config::open(&p, OpenType::Always)
        {
            c.set_int("scripts-tool", "prevScriptRow", row);
            let _ = c.save();
        }
        self.save_scripts();
    }

    /// Dossier d'ouverture : le dernier parcouru, sinon les scripts livrés
    /// avec OBS (`obs_module_file("scripts")`).
    fn scripts_browse_dir(&self) -> Option<std::path::PathBuf> {
        if let Some(d) = &self.scripts_last_dir {
            return Some(d.into());
        }
        let d = crate::encoder_props::obs_bin_dir()?.join("../../data/obs-plugins/frontend-tools/scripts");
        d.exists().then_some(d)
    }

    /// `on_pythonPathBrowse_clicked`
    fn scripts_python_browse(&mut self) {
        let cur = self.python_path();
        let mut dlg = rfd::FileDialog::new().set_title(PYTHON_PATH_LABEL);
        if !cur.is_empty() {
            dlg = dlg.set_directory(&cur);
        }
        let Some(dir) = dlg.pick_folder() else { return };
        let new = dir.to_string_lossy().replace(char::from(92), "/");
        self.scripts_python_path_chosen(&cur, &new);
    }

    /// Dossier de Python choisi : gardé dans `user.ini`, puis Python est
    /// chargé (s'il ne l'est pas encore) et les scripts Python rechargés.
    pub(crate) fn scripts_python_path_chosen(&mut self, cur: &str, new: &str) {
        if new.is_empty() {
            return;
        }
        if let Some(p) = user_ini(self)
            && let Ok(mut c) = Config::open(&p, OpenType::Always)
        {
            c.set_string("Python", crate::scripting_python::CONFIG_KEY, new);
            let _ = c.save();
        }
        if let Some(v) = crate::scripting_python::version() {
            if cur != new
                && let Some(d) = self.scripts_dialog.as_mut()
            {
                d.python_notice = Some(format!(
                    "Une copie de Python {v} est déjà chargée. Pour charger la version de Python nouvellement sélectionnée, veuillez redémarrer OBS."
                ));
            }
            return;
        }
        if !crate::scripting_python::load(new) {
            return;
        }
        let python: Vec<u64> = self.scripts.list.iter().filter(|s| s.python).map(|s| s.uid).collect();
        for uid in python {
            self.script_reload(uid);
        }
        let selected = self.scripts_dialog.as_ref().and_then(|d| d.selected);
        self.scripts_select(selected);
    }

    /// `on_addScripts_clicked`
    fn scripts_add_clicked(&mut self) {
        let ext: Vec<&str> = crate::scripting::FORMATS.to_vec();
        let mut dlg = rfd::FileDialog::new().set_title(crate::langue::tr("Ajouter des scripts")).add_filter(
            format!("Fichiers de script ({})", ext.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(" ")),
            &ext,
        );
        if let Some(d) = self.scripts_browse_dir() {
            dlg = dlg.set_directory(d);
        }
        let Some(files) = dlg.pick_files() else { return };
        self.scripts_add_files(files.iter().map(|f| f.to_string_lossy().replace('\\', "/")).collect());
    }

    /// Ajout des fichiers choisis : chacun est chargé, puis devient la
    /// ligne courante.
    pub(crate) fn scripts_add_files(&mut self, files: Vec<String>) {
        for f in files {
            if let Some(i) = f.rfind('/') {
                self.scripts_last_dir = Some(f[..i].to_owned());
            }
            if let Some(uid) = self.script_add(&f) {
                self.scripts_select(Some(uid));
            }
        }
    }

    /// `on_reloadScripts_clicked` (la ligne choisie).
    pub(crate) fn scripts_reload_clicked(&mut self) {
        let Some(uid) = self.scripts_dialog.as_ref().and_then(|d| d.selected) else { return };
        self.script_reload_and_apply(uid);
        self.scripts_select(Some(uid));
    }

    /// `on_removeScripts_clicked` : la liste est refaite sans ligne choisie.
    pub(crate) fn scripts_remove_clicked(&mut self) {
        let Some(uid) = self.scripts_dialog.as_ref().and_then(|d| d.selected) else { return };
        self.script_remove(uid);
        self.scripts_select(None);
    }

    /// `on_defaults_clicked`
    pub(crate) fn scripts_defaults_clicked(&mut self) {
        let Some(uid) = self.scripts_dialog.as_ref().and_then(|d| d.selected) else { return };
        self.script_defaults(uid);
        self.scripts_select(Some(uid));
    }

    /// Changements de la vue des propriétés d'un script.
    pub(crate) fn scripts_apply_edits(&mut self, uid: u64, props: &LProps, edits: Vec<(String, Edit)>) {
        for (key, e) in edits {
            if e == Edit::Click {
                let url = props.root.borrow().get(&key).and_then(|p| {
                    let b = p.button()?;
                    (b.button_type == ButtonType::Url)
                        .then(|| b.url.as_ref().map(|u| u.to_string()).unwrap_or_default())
                });
                match url {
                    Some(u) if !u.is_empty() => {
                        if http_url(&u)
                            && let Some(d) = self.scripts_dialog.as_mut()
                        {
                            d.confirm = Some((
                                "Ouvrir l'URL".into(),
                                format!("Ouvrir ce lien dans votre navigateur par défaut ?\n\nURL : {u}"),
                                u,
                            ));
                        }
                    }
                    Some(_) => {}
                    None => {
                        self.script_button(uid, props, &key);
                    }
                }
                continue;
            }
            if let Some(s) = self.scripts.list.iter().find(|s| s.uid == uid)
                && let crate::scripting_lua::Node::Obj(d) = &mut *s.settings.borrow_mut()
            {
                crate::props::apply(d, &key, e.clone());
            }
            self.script_update(uid, None);
            self.script_modified(uid, props, &key);
        }
    }

    pub(crate) fn scripts_window(&mut self, ctx: &egui::Context) {
        self.scripts_log_window(ctx);
        let Some(d) = self.scripts_dialog.as_ref() else { return };
        let selected = d.selected;
        let sorted = self.scripts_sorted();
        let desc = selected
            .and_then(|u| self.scripts.list.iter().find(|s| s.uid == u))
            .map(|s| s.desc.clone())
            .unwrap_or_default();
        let settings = selected.and_then(|u| self.scripts.list.iter().find(|s| s.uid == u)).map(|s| s.settings_data());
        let python_path = self.python_path();
        // `updatePythonVersionLabel`
        let python_version = match crate::scripting_python::version() {
            Some(v) => format!("Version de Python chargée : {v}"),
            None => "Python n'est pas chargé actuellement".to_owned(),
        };
        let mut open = true;
        let mut action: Option<&str> = None;
        let mut pick: Option<Option<u64>> = None;
        let mut edits: Vec<(String, Edit)> = Vec::new();
        let mut link: Option<String> = None;
        let mut close = false;
        let d = self.scripts_dialog.as_mut().expect("fenêtre ouverte");
        crate::fenetre::Window::new("Scripts")
            .id(egui::Id::unique("fenetre-scripts"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([960.0, 492.0])
            .min_width(820.0)
            .min_height(320.0)
            .show(ctx, |ui| {
                egui::Panel::bottom("scripts-bas")
                    .frame(egui::Frame::new().inner_margin(egui::Margin { top: 8, ..Default::default() }))
                    .show(ui, |ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Fermer").clicked() {
                                close = true;
                            }
                        });
                    });
                egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut d.tab, 0, "Scripts");
                        ui.selectable_value(&mut d.tab, 1, "Paramètres Python");
                    });
                    ui.separator();
                    if d.tab == 1 {
                        ui.label(RichText::new(PYTHON_PATH_LABEL).color(TITLE()));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let mut p = python_path.clone();
                            ui.add(
                                egui::TextEdit::singleline(&mut p)
                                    .interactive(false)
                                    .desired_width((ui.available_width() - 110.0).max(200.0)),
                            );
                            if ui.button("Parcourir").on_hover_text("Parcourir le chemin Python").clicked() {
                                action = Some("python-browse");
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(RichText::new(&python_version).color(PARAGRAPH()));
                        return;
                    }
                    let h = ui.available_height();
                    let left_w = 520.0;
                    ui.horizontal_top(|ui| {
                        // Colonne de gauche : liste et boutons.
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_w, h),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.label(RichText::new("Scripts chargés").color(TITLE()));
                                let list_h = (h - 72.0).max(120.0);
                                egui::Frame::new()
                                    .stroke(egui::Stroke::new(1.0, BORDER()))
                                    .corner_radius(4)
                                    .inner_margin(4)
                                    .show(ui, |ui| {
                                        ui.set_min_size(egui::vec2(left_w - 12.0, list_h));
                                        egui::ScrollArea::vertical().id_salt("scripts-liste").max_height(list_h).show(
                                            ui,
                                            |ui| {
                                                for (uid, file) in &sorted {
                                                    let r = list_row(ui, selected == Some(*uid), file);
                                                    if r.clicked() {
                                                        pick = Some(Some(*uid));
                                                    }
                                                    r.context_menu(|ui| {
                                                        if ui.button("Ajouter").clicked() {
                                                            action = Some("add");
                                                            ui.close();
                                                        }
                                                        ui.separator();
                                                        if ui.button("Recharger").clicked() {
                                                            pick = Some(Some(*uid));
                                                            action = Some("reload");
                                                            ui.close();
                                                        }
                                                        if ui.button("Ouvrir l'emplacement du fichier").clicked() {
                                                            pick = Some(Some(*uid));
                                                            action = Some("folder");
                                                            ui.close();
                                                        }
                                                        ui.separator();
                                                        if ui.button("Supprimer").clicked() {
                                                            pick = Some(Some(*uid));
                                                            action = Some("remove");
                                                            ui.close();
                                                        }
                                                    });
                                                }
                                                let rest =
                                                    ui.allocate_response(ui.available_size(), egui::Sense::click());
                                                rest.context_menu(|ui| {
                                                    if ui.button("Ajouter").clicked() {
                                                        action = Some("add");
                                                        ui.close();
                                                    }
                                                });
                                            },
                                        );
                                    });
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    if ui.button(icon::PLUS).on_hover_text("Ajouter des scripts").clicked() {
                                        action = Some("add");
                                    }
                                    if ui.button(icon::MINUS).on_hover_text("Supprimer des scripts").clicked() {
                                        action = Some("remove");
                                    }
                                    if ui.button(icon::ARROW_CLOCKWISE).on_hover_text("Recharger les scripts").clicked()
                                    {
                                        action = Some("reload");
                                    }
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.button("Journal du script").clicked() {
                                            action = Some("log");
                                        }
                                        if ui.button("Modifier le script").clicked() {
                                            action = Some("edit");
                                        }
                                        if ui.button("Valeurs par défaut").clicked() {
                                            action = Some("defaults");
                                        }
                                    });
                                });
                            },
                        );
                        ui.separator();
                        // Colonne de droite : description et propriétés.
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), h),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.label(RichText::new("Description").color(TITLE()));
                                ui.add_space(4.0);
                                for line in parse_description(&desc) {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        if line.is_empty() {
                                            ui.label(" ");
                                        }
                                        for s in line {
                                            let mut t = RichText::new(s.text.clone());
                                            if s.heading > 0 {
                                                t = t.size(match s.heading {
                                                    1 => 22.0,
                                                    2 => 18.0,
                                                    3 => 16.0,
                                                    _ => 14.0,
                                                });
                                                t = t.strong();
                                            }
                                            if s.bold {
                                                t = t.strong();
                                            }
                                            if s.italic {
                                                t = t.italics();
                                            }
                                            if s.underline {
                                                t = t.underline();
                                            }
                                            match &s.link {
                                                Some(href) => {
                                                    if ui
                                                        .link(t.color(ACCENT_LIGHT()))
                                                        .on_hover_text(href.as_str())
                                                        .clicked()
                                                    {
                                                        link = Some(href.clone());
                                                    }
                                                }
                                                None => {
                                                    ui.add(egui::Label::new(t.color(PARAGRAPH())).wrap());
                                                }
                                            }
                                        }
                                    });
                                }
                                ui.add_space(8.0);
                                if let (Some(v), Some(s)) = (d.view.as_mut(), settings.as_ref()) {
                                    egui::ScrollArea::vertical()
                                        .id_salt("scripts-proprietes")
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            let props = v.props.root.borrow();
                                            crate::props::view(ui, &props, s, &mut v.state, &mut edits);
                                        });
                                }
                            },
                        );
                    });
                });
            });
        if let Some((title, text, url)) = d.confirm.clone() {
            let mut answer = None;
            crate::fenetre::Modal::new(egui::Id::unique("scripts-lien")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                crate::fenetre::heading(ui, &title, 14.0);
                ui.add_space(6.0);
                ui.label(&text);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button(&title).clicked() {
                        answer = Some(true);
                    }
                    if crate::fenetre::cancel(ui, "Annuler") {
                        answer = Some(false);
                    }
                });
            });
            if let Some(yes) = answer {
                d.confirm = None;
                if yes {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                }
            }
        }
        if let Some(msg) = d.python_notice.clone() {
            let mut done = false;
            crate::fenetre::Modal::new(egui::Id::unique("scripts-python-charge")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                crate::fenetre::heading(ui, "Python est déjà chargé", 14.0);
                ui.add_space(6.0);
                ui.label(&msg);
                ui.add_space(10.0);
                if crate::fenetre::cancel(ui, "OK") {
                    done = true;
                }
            });
            if done {
                d.python_notice = None;
            }
        }
        if let Some(l) = link
            && http_url(&l)
        {
            d.confirm = Some((
                "Ouvrir l'URL".into(),
                format!("Ouvrir ce lien dans votre navigateur web par défaut ?\n\nURL : {l}"),
                l,
            ));
        }
        if !edits.is_empty()
            && let Some(v) = d.view.as_ref()
        {
            let (uid, props) = (v.uid, v.props.clone());
            self.scripts_apply_edits(uid, &props, edits);
        }
        if let Some(p) = pick
            && p != selected
        {
            self.scripts_select(p);
        }
        match action {
            Some("add") => self.scripts_add_clicked(),
            Some("remove") => self.scripts_remove_clicked(),
            Some("reload") => self.scripts_reload_clicked(),
            Some("defaults") => self.scripts_defaults_clicked(),
            Some("log") => self.scripts_log_open = true,
            Some("python-browse") => self.scripts_python_browse(),
            Some("edit") => {
                if let Some(s) = self
                    .scripts_dialog
                    .as_ref()
                    .and_then(|d| d.selected)
                    .and_then(|u| self.scripts.list.iter().find(|s| s.uid == u))
                {
                    let _ = std::process::Command::new("explorer").arg(s.path.replace('/', "\\")).spawn();
                }
            }
            Some("folder") => {
                if let Some(s) = self
                    .scripts_dialog
                    .as_ref()
                    .and_then(|d| d.selected)
                    .and_then(|u| self.scripts.list.iter().find(|s| s.uid == u))
                {
                    crate::help::open_folder(std::path::Path::new(&s.dir.replace('/', "\\")));
                }
            }
            _ => {}
        }
        if !open || close {
            self.close_scripts();
        }
    }

    /// « Journal du script » : s'ouvre seul pour un avertissement ou une
    /// erreur ; Effacer, Fermer.
    pub(crate) fn scripts_log_window(&mut self, ctx: &egui::Context) {
        {
            let mut log = self.scripts.log.borrow_mut();
            if log.popup {
                log.popup = false;
                self.scripts_log_open = true;
            }
        }
        if !self.scripts_log_open {
            return;
        }
        let text = self.scripts.log.borrow().text.clone();
        let mut open = true;
        let mut clear = false;
        let mut close = false;
        crate::fenetre::Window::new("Journal du script")
            .id(egui::Id::unique("journal-des-scripts"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([600.0, 400.0])
            .show(ctx, |ui| {
                let h = (ui.available_height() - 40.0).max(120.0);
                egui::ScrollArea::both()
                    .id_salt("journal-scripts")
                    .max_height(h)
                    .auto_shrink(false)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(&text).monospace().color(PARAGRAPH())).extend());
                    });
                ui.separator();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Fermer").clicked() {
                        close = true;
                    }
                    if ui.button("Effacer").clicked() {
                        clear = true;
                    }
                });
            });
        if clear {
            self.scripts.log.borrow_mut().clear();
        }
        if !open || close {
            self.scripts_log_open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texte_riche_comme_qt() {
        assert!(!might_be_rich("Sets a text source to act as a countdown timer.\n\nMade by Lain"));
        assert!(might_be_rich("<h2>Titre</h2>"));
        assert!(might_be_rich("  <b>gras</b> et texte"));
        assert!(!might_be_rich("a < b"));
        assert!(!might_be_rich("<inconnue>"));
        assert!(might_be_rich("x &lt; y"));
        assert!(!might_be_rich("ligne\n<b>gras</b>"));
        assert!(might_be_rich("<!DOCTYPE html>"));
        assert!(might_be_rich("<br/>"));
    }

    #[test]
    fn description_html() {
        let l = parse_description(
            "<h2>Titre</h2><p>Un   <b>gras</b> et <a href=\"https://obsproject.com\">lien</a>.<br>Fin &amp; suite</p>",
        );
        assert_eq!(l[0][0].text, "Titre");
        assert_eq!(l[0][0].heading, 2);
        assert_eq!(l[1][0].text, "Un ");
        assert!(l[1][1].bold && l[1][1].text == "gras");
        assert_eq!(l[1][3].link.as_deref(), Some("https://obsproject.com"));
        assert_eq!(l[2][0].text, "Fin & suite");
        let plain = parse_description("a\n\nb");
        assert_eq!(plain.len(), 3);
    }
}
