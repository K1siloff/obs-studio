//! Outils > « Paramètres du serveur WebSocket » (`SettingsDialog`) et
//! « Informations de connexion WebSocket » (`ConnectInfo`), avec leurs
//! textes français d'obs-websocket.

use crate::App;
use crate::theme::*;
use crate::ws_server as ws;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;

/// État de la fenêtre (champs du formulaire, pas encore enregistrés).
pub struct Dialog {
    pub(crate) enabled: bool,
    alerts: bool,
    debug: bool,
    port: u16,
    pub(crate) auth: bool,
    pub(crate) password: String,
    /// `passwordManuallyEdited`
    pub(crate) edited: bool,
    ask: Option<Ask>,
    connect_info: bool,
}

enum Ask {
    /// Mot de passe de moins de six caractères.
    TooShort,
    /// Mot de passe saisi à la main : confirmation, puis enregistrement
    /// (`close` : bouton OK).
    OwnPassword { close: bool },
}

/// `QUrl::toPercentEncoding`
fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `QTime(0, 0, s).toString("hh:mm:ss")`
fn duration(secs: u64) -> String {
    let s = secs % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// Chaîne du QR code (`obsws://ip:port/mot-de-passe`).
pub fn connect_string(ip: &str, port: u16, password: Option<&str>) -> String {
    match password {
        Some(p) => format!("obsws://{ip}:{port}/{}", percent_encode(p)),
        None => format!("obsws://{ip}:{port}"),
    }
}

/// `DrawQr` : modules noirs sur fond blanc de 236 px, une marge d'un
/// module.
pub(crate) fn draw_qr(ui: &mut egui::Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(236.0, 236.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 0.0, egui::Color32::WHITE);
    let Ok(qr) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium) else { return };
    let s = qr.size().max(1);
    let scale = 236.0 / (s + 2) as f32;
    for y in 0..s {
        for x in 0..s {
            if qr.get_module(x, y) {
                let min = rect.min + egui::vec2((x + 1) as f32 * scale, (y + 1) as f32 * scale);
                p.rect_filled(egui::Rect::from_min_size(min, egui::vec2(scale, scale)), 0.0, egui::Color32::BLACK);
            }
        }
    }
}

impl App {
    /// Ouvre la fenêtre (`showEvent` : formulaire relu).
    pub(crate) fn open_ws_dialog(&mut self) {
        let c = &self.ws_cfg;
        self.ws_dialog = Some(Dialog {
            // `RefreshData` : case décochée tant que le mode sans échec
            // retient le serveur.
            enabled: c.server_enabled && !self.ws_off_safe,
            alerts: c.alerts_enabled,
            debug: c.debug,
            port: c.server_port,
            auth: c.auth_required,
            password: c.server_password.clone(),
            edited: false,
            ask: None,
            connect_info: false,
        });
    }

    /// `SaveFormData` (sans les contrôles, déjà faits).
    fn ws_save_form(&mut self, d: &Dialog) {
        // `ClearServerOffBySafeMode`
        self.ws_off_safe = false;
        let c = &self.ws_cfg;
        let restart =
            c.server_enabled != d.enabled || c.server_port != d.port || (d.auth && c.server_password != d.password);
        self.ws_cfg.server_enabled = d.enabled;
        self.ws_cfg.alerts_enabled = d.alerts;
        self.ws_cfg.debug = d.debug;
        self.ws_cfg.server_port = d.port;
        self.ws_cfg.auth_required = d.auth;
        self.ws_cfg.server_password = d.password.clone();
        if let Some(dir) = self.dir.clone().filter(|_| self.can_manage()) {
            self.ws_cfg.save(&dir);
        }
        if let Some(s) = &self.ws {
            s.set_debug(d.debug);
            s.set_alerts(d.alerts);
        }
        if restart {
            ws::wslog!("[SettingsDialog::SaveFormData] A setting was changed which requires a server restart.");
            self.ws_apply_config();
        }
    }

    /// Contrôles de `SaveFormData` ; vrai si le formulaire est enregistré.
    fn ws_try_save(&mut self, d: &mut Dialog, close: bool) -> bool {
        if d.password.chars().count() < 6 {
            d.ask = Some(Ask::TooShort);
            return false;
        }
        if d.edited && self.ws_cfg.server_password != d.password {
            d.ask = Some(Ask::OwnPassword { close });
            return false;
        }
        self.ws_save_form(d);
        d.edited = false;
        true
    }

    pub(crate) fn ws_dialog_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.ws_dialog.take() else { return };
        let mut open = true;
        let mut close = false;
        let sessions = self.ws.as_ref().map(|s| s.sessions()).unwrap_or_default();
        let mut kick = None;
        let (port_locked, pass_locked) = (self.ws_cfg.port_overridden, self.ws_cfg.password_overridden);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs());
        let mut save: Option<bool> = None;
        crate::fenetre::Window::new("Paramètres du serveur WebSocket")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                // `frame-notice` du mode sans échec, en tête.
                if self.safe_mode {
                    crate::plugin_manager::notice(
                        ui,
                        "Le serveur ne démarre pas automatiquement quand le Mode Sécurisé est activé.",
                    );
                    ui.add_space(6.0);
                }
                ui.label(RichText::new("Paramètres du plugin").font(medium(13.0)).color(TITLE()));
                ui.checkbox(&mut d.enabled, "Activer le serveur WebSocket");
                ui.checkbox(&mut d.alerts, "Activer les alertes de la zone de notification");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut d.debug, "Activer les journaux de débogage");
                    ui.label(RichText::new(icon::INFO).color(ICON())).on_hover_text(
                        "Active la journalisation du débogage pour l'instance actuelle d'OBS. Ne persiste pas au chargement.\nUtilisez --websocket_debug pour l'activer lors du chargement.",
                    );
                });
                ui.add_space(8.0);
                ui.label(RichText::new("Paramètres du serveur").font(medium(13.0)).color(TITLE()));
                egui::Grid::new("ws-serveur").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label("Port du serveur");
                    ui.add_enabled(!port_locked, egui::DragValue::new(&mut d.port).range(1..=65534));
                    ui.end_row();
                    ui.label("");
                    ui.add_enabled(!pass_locked, egui::Checkbox::new(&mut d.auth, "Utiliser l'authentification"));
                    ui.end_row();
                    ui.label("Mot de passe du serveur");
                    ui.horizontal(|ui| {
                        let on = d.auth && !pass_locked;
                        let r = ui.add_enabled(on, egui::TextEdit::singleline(&mut d.password).password(true).desired_width(220.0));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, on, "Mot de passe du serveur"));
                        if r.changed() {
                            d.edited = true;
                        }
                        if ui.add_enabled(on, egui::Button::new("Générer un mot de passe")).clicked() {
                            d.password = ws::generate_password(16);
                            d.edited = false;
                        }
                    });
                    ui.end_row();
                });
                if ui.button(format!("{}  Afficher les informations de connexion", icon::QR_CODE)).clicked() {
                    d.connect_info = true;
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Sessions WebSocket connectées").font(medium(13.0)).color(TITLE()));
                egui::Frame::new().fill(WRAPPER()).corner_radius(4).inner_margin(6).show(ui, |ui| {
                    ui.set_min_height(90.0);
                    ui.set_width(ui.available_width());
                    egui::Grid::new("ws-sessions").num_columns(5).spacing([14.0, 6.0]).striped(true).show(ui, |ui| {
                        for h in ["Adresse distante", "Durée de session", "Messages entrant/sortant", "Identifié", "Expulser ?"] {
                            ui.label(RichText::new(h).color(ICON()));
                        }
                        ui.end_row();
                        for s in &sessions {
                            ui.label(&s.remote);
                            ui.label(duration(now.saturating_sub(s.connected_at)));
                            ui.label(format!("{}/{}", s.incoming, s.outgoing));
                            if s.identified {
                                ui.label(RichText::new(icon::CHECK_CIRCLE).color(METER_GREEN()))
                                    .on_hover_text("Identifié");
                            } else {
                                ui.label(RichText::new(icon::X_CIRCLE).color(METER_RED())).on_hover_text("Non identifié");
                            }
                            if ui.button("Expulser").clicked() {
                                kick = Some(s.id);
                            }
                            ui.end_row();
                        }
                    });
                });
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Appliquer").clicked() {
                        save = Some(false);
                    }
                    if ui.button("Annuler").clicked() {
                        close = true;
                    }
                    if ui.add(egui::Button::new(RichText::new("OK").color(TITLE())).fill(PRIMARY())).clicked() {
                        save = Some(true);
                    }
                });
            });
        // Le tableau se met à jour chaque seconde (`sessionTableTimer`).
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        if let (Some(id), Some(s)) = (kick, &self.ws) {
            s.kick(id);
        }
        if let Some(close_after) = save
            && self.ws_try_save(&mut d, close_after)
            && close_after
        {
            close = true;
        }
        self.ws_ask(ctx, &mut d, &mut close);
        if d.connect_info {
            self.ws_connect_info(ctx, &mut d);
        }
        if open && !close {
            self.ws_dialog = Some(d);
        }
    }

    /// Boîtes de message de `SaveFormData`.
    fn ws_ask(&mut self, ctx: &egui::Context, d: &mut Dialog, close: &mut bool) {
        let Some(ask) = d.ask.take() else { return };
        let mut keep = true;
        crate::fenetre::Modal::new(egui::Id::unique("ws-question")).show(ctx, |ui| {
            ui.set_width(420.0);
            match ask {
                Ask::TooShort => {
                    crate::fenetre::heading(ui, "Erreur : Configuration invalide", 15.0);
                    ui.add_space(6.0);
                    ui.label("Vous devez utiliser un mot de passe de 6 caractères ou plus.");
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::fenetre::cancel(ui, "OK") {
                            keep = false;
                        }
                    });
                }
                Ask::OwnPassword { close: then_close } => {
                    crate::fenetre::heading(ui, "Avertissement : Problème potentiel de sécurité", 15.0);
                    ui.add_space(6.0);
                    ui.label(
                        "obs-websocket enregistre le mot de passe du serveur en texte brut. L'utilisation d'un mot de passe généré par obs-websocket est fortement recommandée.",
                    );
                    ui.label("Êtes-vous sûr(e) de vouloir utiliser votre propre mot de passe ?");
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::fenetre::cancel(ui, "Non") {
                            // Le mot de passe enregistré revient.
                            d.password = self.ws_cfg.server_password.clone();
                            keep = false;
                        }
                        if ui.button("Oui").clicked() {
                            self.ws_save_form(d);
                            d.edited = false;
                            keep = false;
                            if then_close {
                                *close = true;
                            }
                        }
                    });
                }
            }
        });
        if keep {
            d.ask = Some(ask);
        }
    }

    /// `ConnectInfo`
    fn ws_connect_info(&mut self, ctx: &egui::Context, d: &mut Dialog) {
        let c = &self.ws_cfg;
        let ip = ws::local_address();
        let port = c.server_port.to_string();
        let password = c.auth_required.then(|| percent_encode(&c.server_password));
        let qr = connect_string(&ip, c.server_port, c.auth_required.then_some(c.server_password.as_str()));
        let mut open = true;
        crate::fenetre::Window::new("Informations de connexion WebSocket")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("ws-connexion").num_columns(3).spacing([10.0, 6.0]).show(ui, |ui| {
                    let row = |ui: &mut egui::Ui, label: &str, value: &str, can_copy: bool| {
                        ui.label(label);
                        let mut v = value.to_owned();
                        ui.add(egui::TextEdit::singleline(&mut v).desired_width(220.0).interactive(false));
                        if ui.add_enabled(can_copy, egui::Button::new("Copier")).clicked() {
                            ui.ctx().copy_text(value.to_owned());
                        }
                        ui.end_row();
                    };
                    row(ui, "IP du serveur (meilleure estimation)", &ip, true);
                    row(ui, "Port serveur", &port, true);
                    match &password {
                        Some(p) => row(ui, "Mot de passe du serveur", p, true),
                        None => row(ui, "Mot de passe du serveur", "[Authentification désactivée]", false),
                    }
                });
                ui.add_space(8.0);
                ui.label(RichText::new("QR code de connexion").font(medium(13.0)).color(TITLE()));
                draw_qr(ui, &qr);
            });
        if !open {
            d.connect_info = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn informations_de_connexion() {
        assert_eq!(connect_string("192.168.1.20", 4455, Some("a b/c")), "obsws://192.168.1.20:4455/a%20b%2Fc");
        assert_eq!(connect_string("10.0.0.2", 4456, None), "obsws://10.0.0.2:4456");
        assert_eq!(duration(3_725), "01:02:05");
        let qr = qrcodegen::QrCode::encode_text("obsws://10.0.0.2:4455/abcdefghijklmnop", qrcodegen::QrCodeEcc::Medium)
            .expect("QR code");
        assert_eq!(qr.size(), 29);
    }
}
