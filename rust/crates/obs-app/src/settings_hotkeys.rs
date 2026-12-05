//! Page Raccourcis des paramètres (`LoadHotkeySettings`,
//! `SaveHotkeySettings`, `OBSHotkeyWidget`, `OBSHotkeyEdit`) : chaque
//! raccourci enregistré, groupé par source (triées par nom), avec ses
//! combinaisons ; une combinaison se saisit au clavier, s'ajoute, se retire
//! ou s'efface ; les doublons sont signalés ; filtre par nom ou par touche.

use crate::theme::*;
use eframe::egui::{self, RichText, Stroke};
use egui_phosphor::regular as icon;
use obs_hotkey::{HotkeyId, Hotkeys, Key, KeyCombination, modifiers};

pub(crate) const DUPLICATE: &str =
    "Ce raccourci clavier est partagé par une ou plusieurs autres actions, cliquez pour afficher les conflits";

/// Une ligne : un raccourci et ses combinaisons en cours d'édition.
#[derive(Clone, Debug)]
pub(crate) struct HotkeyRow {
    pub id: HotkeyId,
    /// Libellé affiché (« * » pour une paire) et nom complet (filtre).
    pub label: String,
    pub full_name: String,
    /// Info-bulle d'une paire (`Basic.Settings.Hotkeys.Pair`).
    pub tip: Option<String>,
    /// Ligne de l'autre membre de la paire.
    pub partner: Option<usize>,
    /// Source à laquelle le raccourci appartient (identifiant, nom).
    pub source: Option<(String, String)>,
    pub keys: Vec<KeyCombination>,
    pub original: Vec<KeyCombination>,
}

impl HotkeyRow {
    fn non_empty(v: &[KeyCombination]) -> Vec<KeyCombination> {
        v.iter().copied().filter(|k| !k.is_empty()).collect()
    }

    /// `OBSHotkeyWidget::Changed`
    pub fn changed(&self) -> bool {
        Self::non_empty(&self.keys) != Self::non_empty(&self.original)
    }
}

/// Champ qui écoute le clavier : une combinaison d'une ligne, ou le filtre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Listen {
    Edit(usize, usize),
    Filter,
}

/// Raccourcis d'un objet (scène, groupe ou source), dans l'ordre où ils
/// ont été enregistrés.
pub(crate) struct Group {
    pub uuid: String,
    pub name: String,
    /// Raccourcis de l'interface : en tête, sans titre de groupe.
    pub frontend: bool,
    /// Les scènes passent avant les autres sources (`AddHotkeys`).
    pub scene: bool,
    pub ids: Vec<HotkeyId>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HotkeysForm {
    pub rows: Vec<HotkeyRow>,
    pub search: String,
    /// Combinaison du filtre « Filtrer par Raccourci Clavier ».
    pub filter_key: KeyCombination,
    pub listening: Option<Listen>,
    /// Modificateurs vus au passage précédent (un modificateur seul forme
    /// une combinaison, comme dans `OBSHotkeyEdit::keyPressEvent`).
    last_mods: u32,
    /// Place du champ qui écoute : un bouton de souris s'y saisit.
    pub listen_rect: Option<egui::Rect>,
}

impl HotkeysForm {
    /// Scènes puis sources, chacune triée par nom (`AddHotkeys`), avec ses
    /// raccourcis dans l'ordre où ils ont été enregistrés.
    pub fn load(hk: &Hotkeys, mut groups: Vec<Group>) -> Self {
        let bindings = hk.bindings();
        // `stable_sort` sur `std::string` : ordre des octets.
        groups.sort_by(|a, b| {
            (b.frontend, b.scene).cmp(&(a.frontend, a.scene)).then_with(|| a.name.as_bytes().cmp(b.name.as_bytes()))
        });
        let mut rows: Vec<HotkeyRow> = Vec::new();
        for c in groups {
            for &id in &c.ids {
                let Some(info) = hk.info(id) else { continue };
                let keys: Vec<KeyCombination> = bindings.iter().filter(|b| b.hotkey_id == id).map(|b| b.key).collect();
                rows.push(HotkeyRow {
                    id,
                    label: info.description.to_string(),
                    full_name: info.description.to_string(),
                    tip: None,
                    partner: None,
                    source: (!c.frontend).then(|| (c.uuid.clone(), c.name.clone())),
                    keys: if keys.is_empty() { vec![KeyCombination::default()] } else { keys.clone() },
                    original: keys,
                });
            }
        }
        // Paires : « * » et l'info-bulle qui nomme l'autre membre.
        for i in 0..rows.len() {
            let Some(info) = hk.info(rows[i].id) else { continue };
            if info.pair_partner_id == obs_hotkey::INVALID_HOTKEY_ID || rows[i].partner.is_some() {
                continue;
            }
            let Some(j) = rows.iter().position(|r| r.id == info.pair_partner_id) else { continue };
            let (n1, n2) = (rows[i].full_name.clone(), rows[j].full_name.clone());
            rows[i].partner = Some(j);
            rows[j].partner = Some(i);
            rows[i].label = format!("{n1} *");
            rows[j].label = format!("{n2} *");
            rows[i].tip = Some(format!("Les combinaisons de touches partagées avec '{n2}' agissent comme déclencheur"));
            rows[j].tip = Some(format!("Les combinaisons de touches partagées avec '{n1}' agissent comme déclencheur"));
        }
        Self { rows, ..Self::default() }
    }

    pub fn any(&self) -> bool {
        self.rows.iter().any(HotkeyRow::changed)
    }

    /// `ScanDuplicateHotkeys` : combinaisons partagées entre raccourcis qui
    /// ne forment pas une paire.
    pub fn duplicates(&self) -> Vec<Vec<bool>> {
        let mut out: Vec<Vec<bool>> = self.rows.iter().map(|r| vec![false; r.keys.len()]).collect();
        let mut seen: Vec<(KeyCombination, usize, usize)> = Vec::new();
        for (i, r) in self.rows.iter().enumerate() {
            for (e, k) in r.keys.iter().enumerate() {
                if k.is_empty() {
                    continue;
                }
                for &(k2, i2, e2) in &seen {
                    if k2 != *k || r.partner == Some(i2) {
                        continue;
                    }
                    out[i2][e2] = true;
                    out[i][e] = true;
                }
                seen.push((*k, i, e));
            }
        }
        out
    }

    /// `SearchHotkeys` : nom contenant le texte (sans casse) et, si une
    /// combinaison de filtre est saisie, raccourcis qui l'utilisent.
    pub fn visible(&self, i: usize) -> bool {
        let r = &self.rows[i];
        let needle = self.search.to_lowercase();
        let by_name = needle.is_empty() || r.full_name.to_lowercase().contains(&needle);
        by_name && (self.filter_key.is_empty() || r.keys.contains(&self.filter_key))
    }

    /// `HandleNewKey` : la combinaison remplace celle du champ qui écoute.
    pub fn new_key(&mut self, combo: KeyCombination) {
        match self.listening {
            Some(Listen::Edit(r, e)) => {
                if let Some(k) = self.rows.get_mut(r).and_then(|row| row.keys.get_mut(e))
                    && !combo.is_empty()
                    && *k != combo
                {
                    *k = combo;
                }
            }
            Some(Listen::Filter) if !combo.is_empty() => self.filter_key = combo,
            _ => {}
        }
    }

    /// Nouvelles combinaisons, à charger dans le gestionnaire
    /// (`obs_hotkey_load_bindings`), pour chaque raccourci modifié.
    pub fn changes(&self) -> Vec<(HotkeyId, Vec<KeyCombination>, Option<String>)> {
        self.rows
            .iter()
            .filter(|r| r.changed())
            .map(|r| (r.id, HotkeyRow::non_empty(&r.keys), r.source.as_ref().map(|(u, _)| u.clone())))
            .collect()
    }

    /// Lit les touches de egui pour le champ qui écoute.
    pub fn capture(&mut self, ctx: &egui::Context) {
        if self.listening.is_none() {
            self.last_mods = 0;
            return;
        }
        let (events, mods) = ctx.input(|i| (i.events.clone(), i.modifiers));
        let m = obs_modifiers(mods);
        for ev in events {
            match ev {
                egui::Event::Key { key, pressed: true, repeat: false, .. } => {
                    if let Some(vk) = virtual_key(key) {
                        self.new_key(KeyCombination::new(m, Key::from_virtual_key(vk)));
                    }
                }
                // `mousePressEvent` : clic gauche et droit ignorés.
                egui::Event::PointerButton { pos, button, pressed: true, modifiers }
                    if self.listen_rect.is_some_and(|r| r.contains(pos)) =>
                {
                    let key = match button {
                        egui::PointerButton::Middle => Key::MOUSE3,
                        egui::PointerButton::Extra1 => Key::MOUSE4,
                        egui::PointerButton::Extra2 => Key::MOUSE5,
                        _ => continue,
                    };
                    self.new_key(KeyCombination::new(obs_modifiers(modifiers), key));
                }
                _ => {}
            }
        }
        // Un modificateur seul (Maj, Ctrl, Alt) : combinaison sans touche.
        if m != 0 && m != self.last_mods && m & !self.last_mods != 0 {
            self.new_key(KeyCombination::new(m, Key::NONE));
        }
        self.last_mods = m;
    }
}

/// `TranslateQtKeyboardEventModifiers` : Maj, Ctrl, Alt.
fn obs_modifiers(m: egui::Modifiers) -> u32 {
    let mut out = 0;
    if m.shift {
        out |= modifiers::SHIFT;
    }
    if m.ctrl {
        out |= modifiers::CONTROL;
    }
    if m.alt {
        out |= modifiers::ALT;
    }
    out
}

/// Code de touche virtuelle Windows d'une touche egui (`nativeVirtualKey`).
fn virtual_key(k: egui::Key) -> Option<i32> {
    use egui::Key as K;
    let name = k.name();
    // Lettres et chiffres : leur code ASCII.
    if name.len() == 1 {
        let c = name.as_bytes()[0];
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(c as i32);
        }
    }
    Some(match k {
        K::Escape => 0x1B,
        K::Tab => 0x09,
        K::Backspace => 0x08,
        K::Enter => 0x0D,
        K::Space => 0x20,
        K::Insert => 0x2D,
        K::Delete => 0x2E,
        K::Home => 0x24,
        K::End => 0x23,
        K::PageUp => 0x21,
        K::PageDown => 0x22,
        K::ArrowLeft => 0x25,
        K::ArrowUp => 0x26,
        K::ArrowRight => 0x27,
        K::ArrowDown => 0x28,
        K::Minus => 0xBD,
        K::Plus | K::Equals => 0xBB,
        K::Comma => 0xBC,
        K::Period => 0xBE,
        K::Semicolon | K::Colon => 0xBA,
        K::Slash | K::Questionmark => 0xBF,
        K::Backtick => 0xC0,
        K::OpenBracket | K::OpenCurlyBracket => 0xDB,
        K::Backslash | K::Pipe => 0xDC,
        K::CloseBracket | K::CloseCurlyBracket => 0xDD,
        K::Quote => 0xDE,
        K::F1 => 0x70,
        K::F2 => 0x71,
        K::F3 => 0x72,
        K::F4 => 0x73,
        K::F5 => 0x74,
        K::F6 => 0x75,
        K::F7 => 0x76,
        K::F8 => 0x77,
        K::F9 => 0x78,
        K::F10 => 0x79,
        K::F11 => 0x7A,
        K::F12 => 0x7B,
        K::F13 => 0x7C,
        K::F14 => 0x7D,
        K::F15 => 0x7E,
        K::F16 => 0x7F,
        K::F17 => 0x80,
        K::F18 => 0x81,
        K::F19 => 0x82,
        K::F20 => 0x83,
        K::F21 => 0x84,
        K::F22 => 0x85,
        K::F23 => 0x86,
        K::F24 => 0x87,
        _ => return None,
    })
}

/// Champ d'une combinaison (`OBSHotkeyEdit`) : un clic le met à l'écoute.
fn key_field(ui: &mut egui::Ui, hk: &Hotkeys, combo: KeyCombination, listening: bool, name: &str) -> egui::Response {
    let text = if combo.is_empty() { String::new() } else { obs_platform::combination_to_string(hk, combo) };
    let shown = if listening && text.is_empty() { "Appuyez sur une touche…".to_owned() } else { text.clone() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(260.0, 24.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::Text);
    let p = ui.painter();
    p.rect(
        rect,
        3.0,
        BACKGROUND(),
        Stroke::new(1.0, if listening { ACCENT() } else { BORDER() }),
        egui::StrokeKind::Inside,
    );
    p.text(
        rect.left_center() + egui::vec2(8.0, 0.0),
        egui::Align2::LEFT_CENTER,
        shown,
        text_font(13.0),
        if text.is_empty() { ICON() } else { TITLE() },
    );
    resp.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, true, name);
        info.current_text_value = Some(text.clone());
        info
    });
    resp
}

/// Contenu de la page.
pub(crate) fn hotkeys_page(ui: &mut egui::Ui, f: &mut HotkeysForm, hk: &Hotkeys) {
    // Filtres (`hotkeyFilterSearch`, `hotkeyFilterInput`).
    let filter_rect = ui
        .horizontal(|ui| {
            ui.label(RichText::new("Filtre").color(PARAGRAPH()));
            ui.add(egui::TextEdit::singleline(&mut f.search).desired_width(220.0));
            ui.add_space(16.0);
            ui.label(RichText::new("Filtrer par Raccourci Clavier").color(PARAGRAPH()));
            let listening = f.listening == Some(Listen::Filter);
            let r = key_field(ui, hk, f.filter_key, listening, "Filtrer par Raccourci Clavier");
            if r.clicked() {
                f.listening = Some(Listen::Filter);
            }
            if ui.add(egui::Button::new(icon::X).fill(SECTION())).on_hover_text("Effacer").clicked() {
                f.filter_key = KeyCombination::default();
            }
            listening.then_some(r.rect)
        })
        .inner;
    ui.add_space(12.0);
    let dupes = f.duplicates();
    let mut action: Option<(usize, usize, i8)> = None;
    let mut listen: Option<Listen> = None;
    let mut prev_source: Option<&str> = None;
    let mut listen_rect = filter_rect;
    egui::Grid::new("raccourcis").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
        for (i, r) in f.rows.iter().enumerate() {
            if !f.visible(i) {
                continue;
            }
            if let Some((_, name)) = &r.source
                && prev_source != Some(name.as_str())
            {
                prev_source = Some(name.as_str());
                // En-tête un peu détaché des lignes du groupe précédent.
                ui.allocate_ui_with_layout(
                    egui::vec2(0.0, 34.0),
                    egui::Layout::left_to_right(egui::Align::BOTTOM),
                    |ui| {
                        ui.set_min_height(34.0);
                        ui.label(RichText::new(name).font(medium(14.0)).color(TITLE()));
                    },
                );
                ui.end_row();
            }
            ui.allocate_ui_with_layout(
                egui::vec2(340.0, 24.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.set_min_size(egui::vec2(340.0, 24.0));
                    let l = ui.label(RichText::new(&r.label).color(if r.changed() { WARNING() } else { PARAGRAPH() }));
                    if let Some(t) = &r.tip {
                        l.on_hover_text(t);
                    }
                },
            );
            ui.vertical(|ui| {
                for (e, k) in r.keys.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let listening = f.listening == Some(Listen::Edit(i, e));
                        let resp = key_field(
                            ui,
                            hk,
                            *k,
                            listening,
                            &match &r.source {
                                Some((_, n)) => format!("Touches de « {} » ({n})", r.full_name),
                                None => format!("Touches de « {} »", r.full_name),
                            },
                        );
                        if resp.clicked() {
                            listen = Some(Listen::Edit(i, e));
                        }
                        if listening {
                            listen_rect = Some(resp.rect);
                        }
                        if dupes[i][e] {
                            ui.label(RichText::new(icon::WARNING).color(WARNING())).on_hover_text(DUPLICATE);
                        }
                        let b = |g: &str| egui::Button::new(RichText::new(g).color(TITLE())).fill(SECTION());
                        if ui.add(b(icon::X)).on_hover_text("Effacer").clicked() {
                            action = Some((i, e, 0));
                        }
                        if ui.add(b(icon::PLUS)).on_hover_text("Ajouter").clicked() {
                            action = Some((i, e, 1));
                        }
                        if ui.add_enabled(r.keys.len() > 1, b(icon::MINUS)).on_hover_text("Retirer").clicked() {
                            action = Some((i, e, -1));
                        }
                    });
                }
            });
            ui.end_row();
        }
    });
    if let Some(l) = listen {
        f.listening = Some(l);
    }
    if let Some((i, e, a)) = action {
        let keys = &mut f.rows[i].keys;
        match a {
            0 => keys[e] = KeyCombination::default(),
            1 => keys.insert(e + 1, KeyCombination::default()),
            _ => {
                keys.remove(e);
                f.listening = None;
            }
        }
    }
    // Un clic ailleurs termine l'écoute (perte du focus) ; un clic sur le
    // champ qui écoute est une combinaison (bouton du milieu, latéraux).
    let elsewhere = ui.input(|i| {
        i.pointer.any_pressed() && i.pointer.interact_pos().is_none_or(|p| !listen_rect.is_some_and(|r| r.contains(p)))
    });
    if listen.is_none() && elsewhere {
        f.listening = None;
    }
    f.listen_rect = if f.listening.is_some() { listen_rect } else { None };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: HotkeyId, keys: &[KeyCombination], partner: Option<usize>) -> HotkeyRow {
        HotkeyRow {
            id,
            label: String::new(),
            full_name: format!("raccourci {id}"),
            tip: None,
            partner,
            source: None,
            keys: keys.to_vec(),
            original: keys.to_vec(),
        }
    }

    #[test]
    fn doublons_sauf_entre_les_membres_d_une_paire() {
        let v = KeyCombination::new(0, Key::from_virtual_key(0x56));
        let m = KeyCombination::new(modifiers::CONTROL, Key::from_virtual_key(0x4D));
        let f = HotkeysForm {
            rows: vec![
                row(1, &[m], Some(1)),
                row(2, &[m], Some(0)),
                row(3, &[v, KeyCombination::default()], None),
                row(4, &[v], None),
            ],
            ..HotkeysForm::default()
        };
        let d = f.duplicates();
        assert_eq!(d, vec![vec![false], vec![false], vec![true, false], vec![true]]);
    }

    #[test]
    fn saisie_filtre_et_modifications() {
        let mut f = HotkeysForm { rows: vec![row(1, &[KeyCombination::default()], None)], ..HotkeysForm::default() };
        assert!(!f.any());
        f.listening = Some(Listen::Edit(0, 0));
        let ctrl_v = KeyCombination::new(modifiers::CONTROL, Key::from_virtual_key(0x56));
        f.new_key(ctrl_v);
        assert!(f.any());
        assert_eq!(f.changes(), vec![(1, vec![ctrl_v], None)]);
        // Combinaison vide : ignorée, comme `HandleNewKey`.
        f.new_key(KeyCombination::default());
        assert_eq!(f.rows[0].keys, vec![ctrl_v]);
        // Filtres : nom puis touche.
        f.search = "RACC".into();
        assert!(f.visible(0));
        f.search = "autre".into();
        assert!(!f.visible(0));
        f.search.clear();
        f.listening = Some(Listen::Filter);
        f.new_key(KeyCombination::new(0, Key::from_virtual_key(0x41)));
        assert!(!f.visible(0));
        f.filter_key = ctrl_v;
        assert!(f.visible(0));
        assert_eq!(virtual_key(egui::Key::A), Some(0x41));
        assert_eq!(virtual_key(egui::Key::Num7), Some(0x37));
        assert_eq!(virtual_key(egui::Key::F13), Some(0x7C));
    }

    /// Bouton du milieu et boutons latéraux sur le champ qui écoute ; un
    /// clic gauche ou hors du champ ne donne rien.
    #[test]
    fn boutons_de_souris() {
        let mut f = HotkeysForm { rows: vec![row(1, &[KeyCombination::default()], None)], ..HotkeysForm::default() };
        f.listening = Some(Listen::Edit(0, 0));
        f.listen_rect = Some(egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(260.0, 24.0)));
        let ctx = egui::Context::default();
        let click = |f: &mut HotkeysForm, x: f32, button, modifiers| {
            let ev = egui::Event::PointerButton { pos: egui::pos2(x, 20.0), button, pressed: true, modifiers };
            let input = egui::RawInput { events: vec![ev], ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| f.capture(ui.ctx()));
            out.textures_delta.clear();
        };
        click(&mut f, 50.0, egui::PointerButton::Primary, egui::Modifiers::NONE);
        assert!(!f.any());
        click(&mut f, 400.0, egui::PointerButton::Middle, egui::Modifiers::NONE);
        assert!(!f.any());
        click(&mut f, 50.0, egui::PointerButton::Extra1, egui::Modifiers::SHIFT);
        assert_eq!(f.rows[0].keys, [KeyCombination::new(modifiers::SHIFT, Key::MOUSE4)]);
        click(&mut f, 50.0, egui::PointerButton::Middle, egui::Modifiers::NONE);
        assert_eq!(f.rows[0].keys, [KeyCombination::new(0, Key::MOUSE3)]);
    }
}
