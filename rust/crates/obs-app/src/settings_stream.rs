//! Page « Stream (flux) » des paramètres (`OBSBasicSettings_Stream.cpp`) :
//! service, serveur, clé, authentification, vidéo multipiste, WHIP et
//! valeurs recommandées. `service.json` du profil est réécrit comme
//! `SaveStream1Settings` puis `SaveService`, et `[Stream1]` de `basic.ini`
//! reçoit les seules valeurs touchées.
//!
//! La connexion d'un compte passe chez OBS par un navigateur intégré (CEF) ;
//! sans lui, OBS montre directement la clé de stream, comme ici.

use crate::services::{CUSTOM_SERVER, Catalog, Recommended};
use crate::settings::group;
use crate::settings_general::check;
use crate::theme::*;
use eframe::egui::{self, RichText};
use obs_config::Config;
use obs_data::Data;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    /// `rtmp_common` : un service de la liste.
    Common,
    /// `rtmp_custom` : « Personnalisé... ».
    Custom,
    /// `whip_custom`.
    Whip,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct StreamValues {
    pub kind: Kind,
    pub service: String,
    /// Adresse choisie dans la liste (ou `CUSTOM_SERVER`).
    pub server: String,
    /// « Serveur personnalisé » d'un service de la liste.
    pub service_custom_server: String,
    /// Adresse de « Personnalisé... » et de WHIP.
    pub custom_server: String,
    pub key: String,
    pub use_auth: bool,
    pub username: String,
    pub password: String,
    pub ignore_recommended: bool,
    pub whip_layers: i64,
    pub multitrack: bool,
    pub mt_bitrate_auto: bool,
    pub mt_bitrate: i64,
    pub mt_tracks_auto: bool,
    pub mt_tracks: i64,
    pub mt_dump: bool,
    pub mt_override_on: bool,
    pub mt_override: String,
}

pub(crate) struct StreamForm {
    catalog: Catalog,
    pub original: StreamValues,
    pub now: StreamValues,
    /// `service.json` du profil.
    path: PathBuf,
    show_all: bool,
    /// Service inconnu de la liste, gardé comme OBS (`insertItem(1, …)`).
    extra_service: Option<String>,
    /// Serveur hors liste, gardé en tête (`insertItem(0, …)`).
    extra_server: Option<String>,
    show_key: bool,
    show_pw: bool,
    /// Confirmation de « Ignorer les paramètres recommandés ».
    ask_ignore: bool,
    output: (u32, u32),
    fps: f64,
}

/// `FindProtocol` d'une adresse personnalisée.
fn custom_protocol(server: &str) -> &'static str {
    if server.starts_with("rtmps://") {
        "RTMPS"
    } else if server.starts_with("srt://") {
        "SRT"
    } else if server.starts_with("rist://") {
        "RIST"
    } else {
        "RTMP"
    }
}

/// `DeserializeConfigText` / `SaveText` : texte rangé dans un objet JSON.
fn deserialize_text(v: &str) -> String {
    Data::from_json(v).map(|d| d.get_string("text").to_owned()).unwrap_or_default()
}

fn serialize_text(text: &str) -> String {
    let mut d = Data::new();
    d.set_string("text", text);
    d.to_json()
}

impl StreamForm {
    pub fn load(profile_dir: &Path, c: &Config, catalog: Catalog, output: (u32, u32), fps: f64) -> Self {
        let path = profile_dir.join("service.json");
        let data = Data::from_json_file_safe(&path, Some("bak")).unwrap_or_default();
        let ty = match data.get_string("type") {
            "" => "rtmp_common",
            t => t,
        };
        let empty = Data::new();
        let s = data.get_obj("settings").unwrap_or(&empty);
        let b = |k: &str, d: bool| if c.has_user_value("Stream1", k) { c.get_bool("Stream1", k) } else { d };
        let i = |k: &str, d: i64| if c.has_user_value("Stream1", k) { c.get_int("Stream1", k) } else { d };
        let kind = match ty {
            "rtmp_custom" => Kind::Custom,
            "whip_custom" => Kind::Whip,
            _ => Kind::Common,
        };
        let mut v = StreamValues {
            kind,
            service: String::new(),
            server: String::new(),
            service_custom_server: String::new(),
            custom_server: String::new(),
            key: String::new(),
            use_auth: false,
            username: String::new(),
            password: String::new(),
            ignore_recommended: b("IgnoreRecommended", false),
            whip_layers: i("WHIPSimulcastTotalLayers", 1).clamp(1, 4),
            multitrack: b("EnableMultitrackVideo", false),
            mt_bitrate_auto: b("MultitrackVideoMaximumAggregateBitrateAuto", true),
            mt_bitrate: i("MultitrackVideoMaximumAggregateBitrate", 0).clamp(0, 1_000_000),
            mt_tracks_auto: b("MultitrackVideoMaximumVideoTracksAuto", true),
            mt_tracks: i("MultitrackVideoMaximumVideoTracks", 0).clamp(0, 100),
            mt_dump: b("MultitrackVideoStreamDumpEnabled", false),
            mt_override_on: b("MultitrackVideoConfigOverrideEnabled", false),
            mt_override: c
                .get_string("Stream1", "MultitrackVideoConfigOverride")
                .map(deserialize_text)
                .unwrap_or_default(),
        };
        let mut extra_service = None;
        let mut extra_server = None;
        match kind {
            Kind::Custom => {
                v.custom_server = s.get_string("server").to_owned();
                v.use_auth = s.get_bool("use_auth");
                v.username = s.get_string("username").to_owned();
                v.password = s.get_string("password").to_owned();
                v.key = s.get_string("key").to_owned();
            }
            Kind::Whip => {
                v.custom_server = s.get_string("server").to_owned();
                v.key = s.get_string("bearer_token").to_owned();
            }
            Kind::Common => {
                let service = s.get_string("service");
                // Ancien nom : le service d'aujourd'hui (`find_service`).
                v.service = match catalog.find(service) {
                    Some((_, cur)) => cur.to_owned(),
                    None if !service.is_empty() => {
                        extra_service = Some(service.to_owned());
                        service.to_owned()
                    }
                    None => catalog.names(false).into_iter().next().unwrap_or_default(),
                };
                let server = s.get_string("server");
                let servers = catalog.servers(&v.service);
                if s.get_bool("using_custom_server") {
                    v.server = CUSTOM_SERVER.to_owned();
                    v.service_custom_server = server.to_owned();
                } else if servers.iter().any(|(_, u)| u == server) {
                    v.server = server.to_owned();
                } else if !server.is_empty() {
                    extra_server = Some(server.to_owned());
                    v.server = server.to_owned();
                } else {
                    v.server = servers.first().map(|(_, u)| u.clone()).unwrap_or_default();
                }
                v.key = s.get_string("key").to_owned();
            }
        }
        // Un service sans vidéo multipiste la décoche (`UpdateMultitrackVideo`).
        let mut form = Self {
            catalog,
            original: v.clone(),
            now: v,
            path,
            show_all: false,
            extra_service,
            extra_server,
            show_key: false,
            show_pw: false,
            ask_ignore: false,
            output,
            fps,
        };
        if !form.multitrack_available() {
            form.now.multitrack = false;
        }
        form.original = form.now.clone();
        form
    }

    pub fn any(&self) -> bool {
        self.now != self.original
    }

    /// `FindProtocol`.
    pub(crate) fn protocol(&self) -> String {
        match self.now.kind {
            Kind::Custom => custom_protocol(&self.now.custom_server).to_owned(),
            _ => self.catalog.protocol(&self.now.service),
        }
    }

    /// Nom de la vidéo multipiste, si elle est offerte (`UpdateMultitrackVideo`).
    fn multitrack_name(&self) -> Option<String> {
        if !self.protocol().starts_with("RTMP") {
            return None;
        }
        match self.now.kind {
            Kind::Custom => Some("Vidéo multipiste".to_owned()),
            Kind::Common => self.catalog.multitrack(&self.now.service),
            // `IsCustomService()` faux : WHIP est cherché dans la liste.
            Kind::Whip => self.catalog.multitrack("WHIP"),
        }
    }

    fn multitrack_available(&self) -> bool {
        self.multitrack_name().is_some()
    }

    /// Nom de la vidéo multipiste quand elle est offerte et cochée.
    pub(crate) fn multitrack_on(&self) -> Option<String> {
        if self.now.multitrack { self.multitrack_name() } else { None }
    }

    /// Texte de la liste des services (`ui->service->currentText()`).
    pub(crate) fn service_text(&self) -> String {
        match self.now.kind {
            Kind::Custom => "Personnalisé...".to_owned(),
            Kind::Whip => "WHIP".to_owned(),
            Kind::Common => self.now.service.clone(),
        }
    }

    fn select_service(&mut self, kind: Kind, name: &str) {
        self.now.kind = kind;
        if kind == Kind::Common {
            self.now.service = name.to_owned();
            // `UpdateServerList` : la liste est refaite, le premier choisi.
            self.now.server = self.catalog.servers(name).first().map(|(_, u)| u.clone()).unwrap_or_default();
        }
        if !self.multitrack_available() {
            self.now.multitrack = false;
        }
    }

    /// Service choisi, s'il vient de la liste (« Twitch » pour la piste de
    /// VOD).
    pub(crate) fn service_name(&self) -> Option<&str> {
        (self.now.kind == Kind::Common).then_some(self.now.service.as_str())
    }

    pub(crate) fn is_custom(&self) -> bool {
        self.now.kind == Kind::Custom
    }

    pub(crate) fn ignore_recommended(&self) -> bool {
        self.now.ignore_recommended
    }

    /// Codecs vidéo et audio acceptés (`ResetEncoders`) : ceux du service
    /// de la liste, sinon ceux de la sortie du protocole.
    pub(crate) fn codecs(&self) -> (Vec<&'static str>, Vec<&'static str>) {
        let from_output = || crate::services::output_codecs(&self.protocol());
        if self.now.kind != Kind::Common {
            return from_output();
        }
        let (ov, oa) = from_output();
        let v = self.catalog.codecs(&self.now.service, "supported video codecs").unwrap_or(ov);
        let a = self.catalog.codecs(&self.now.service, "supported audio codecs").unwrap_or(oa);
        (v, a)
    }

    /// `UpdateServiceRecommendations`.
    pub fn recommended(&self) -> Recommended {
        match self.now.kind {
            Kind::Common => self.catalog.recommended(&self.now.service, self.output, self.fps),
            _ => Recommended::default(),
        }
    }

    /// `SaveStream1Settings` + `SaveService` : `service.json` refait à neuf,
    /// puis `[Stream1]`.
    pub fn save(&self, c: &mut Config) -> std::io::Result<()> {
        let n = &self.now;
        let mut s = Data::new();
        let id = match n.kind {
            Kind::Common => {
                s.set_string("service", &n.service);
                s.set_string("protocol", &self.protocol());
                if n.server == CUSTOM_SERVER {
                    s.set_bool("using_custom_server", true);
                    s.set_string("server", &n.service_custom_server);
                } else {
                    s.set_string("server", &n.server);
                }
                "rtmp_common"
            }
            Kind::Custom | Kind::Whip => {
                s.set_string("server", n.custom_server.trim());
                s.set_bool("use_auth", n.use_auth);
                if n.use_auth {
                    s.set_string("username", &n.username);
                    s.set_string("password", &n.password);
                }
                if n.kind == Kind::Custom { "rtmp_custom" } else { "whip_custom" }
            }
        };
        s.set_bool("bwtest", false);
        if n.kind == Kind::Whip {
            s.set_string("service", "WHIP");
            s.set_string("bearer_token", &n.key);
        } else {
            s.set_string("key", &n.key);
        }
        // `rtmp_common_update` : nom actuel, informations du service,
        // protocole, adresse de Facebook valide.
        if n.kind == Kind::Common {
            for (k, v) in self.catalog.info_fields(&n.service) {
                s.set_string(k, &v);
            }
            s.set_string("protocol", &self.catalog.protocol(&n.service));
            if let Some(url) = self.catalog.valid_server(&n.service, s.get_string("server")) {
                s.set_string("server", &url);
            }
        }
        let mut data = Data::new();
        data.set_string("type", id);
        data.set_obj("settings", s);
        data.save_json_safe(&self.path, "tmp", Some("bak"))?;

        let o = &self.original;
        let bool_if = |c: &mut Config, k: &str, a: bool, b: bool| {
            if a != b {
                c.set_bool("Stream1", k, a);
            }
        };
        bool_if(c, "IgnoreRecommended", n.ignore_recommended, o.ignore_recommended);
        if n.whip_layers != o.whip_layers {
            c.set_int("Stream1", "WHIPSimulcastTotalLayers", n.whip_layers);
        }
        if n.kind == Kind::Custom || self.multitrack_available() {
            bool_if(c, "EnableMultitrackVideo", n.multitrack, o.multitrack);
        } else {
            c.remove_value("Stream1", "EnableMultitrackVideo");
        }
        bool_if(c, "MultitrackVideoMaximumAggregateBitrateAuto", n.mt_bitrate_auto, o.mt_bitrate_auto);
        if n.mt_bitrate != o.mt_bitrate {
            c.set_int("Stream1", "MultitrackVideoMaximumAggregateBitrate", n.mt_bitrate);
        }
        bool_if(c, "MultitrackVideoMaximumVideoTracksAuto", n.mt_tracks_auto, o.mt_tracks_auto);
        if n.mt_tracks != o.mt_tracks {
            c.set_int("Stream1", "MultitrackVideoMaximumVideoTracks", n.mt_tracks);
        }
        bool_if(c, "MultitrackVideoStreamDumpEnabled", n.mt_dump, o.mt_dump);
        bool_if(c, "MultitrackVideoConfigOverrideEnabled", n.mt_override_on, o.mt_override_on);
        if n.mt_override != o.mt_override {
            c.set_string("Stream1", "MultitrackVideoConfigOverride", &serialize_text(&n.mt_override));
        }
        Ok(())
    }
}

fn label(ui: &mut egui::Ui, text: &str, changed: bool) {
    ui.label(RichText::new(text).color(if changed { WARNING() } else { PARAGRAPH() }));
}

/// Champ secret avec « Afficher » / « Masquer » (`on_show_clicked`).
fn secret(ui: &mut egui::Ui, value: &mut String, shown: &mut bool, name: &str) {
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(value).password(!*shown).desired_width(300.0));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::PasswordInput, true, name));
        let b = ui.button(if *shown { "Masquer" } else { "Afficher" });
        b.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                format!("{} : {name}", if *shown { "Masquer" } else { "Afficher" }),
            )
        });
        if b.clicked() {
            *shown = !*shown;
        }
    });
}

fn text_field(ui: &mut egui::Ui, value: &mut String, name: &str) {
    let r = ui.add(egui::TextEdit::singleline(value).desired_width(360.0));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
}

fn link_button(ui: &mut egui::Ui, text: &str, url: &str) {
    if ui.button(format!("{}  {text}", egui_phosphor::regular::ARROW_SQUARE_OUT)).on_hover_text(url).clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

pub(crate) fn stream_page(ui: &mut egui::Ui, f: &mut StreamForm) {
    let o = f.original.clone();
    group(ui, "", |ui| {
        egui::Grid::new("diffusion-service").num_columns(2).spacing([16.0, 10.0]).min_col_width(170.0).show(ui, |ui| {
            label(ui, "Service", f.now.kind != o.kind || f.now.service != o.service);
            ui.horizontal(|ui| {
                // `LoadServices` : « Personnalisé... », services, WHIP,
                // « Afficher tout... ».
                let shown = match f.now.kind {
                    Kind::Custom => "Personnalisé...".to_owned(),
                    Kind::Whip => "WHIP".to_owned(),
                    Kind::Common => f.now.service.clone(),
                };
                let mut names = f.catalog.names(f.show_all);
                if let Some(x) = &f.extra_service
                    && !names.contains(x)
                {
                    names.insert(0, x.clone());
                }
                let mut pick: Option<(Kind, String)> = None;
                let mut show_all = false;
                let r = egui::ComboBox::from_id_salt("service-diffusion")
                    .selected_text(&shown)
                    .width(300.0)
                    .height(420.0)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(f.now.kind == Kind::Custom, "Personnalisé...").clicked() {
                            pick = Some((Kind::Custom, String::new()));
                        }
                        for n in &names {
                            let on = f.now.kind == Kind::Common && f.now.service == *n;
                            if ui.selectable_label(on, n).clicked() && !on {
                                pick = Some((Kind::Common, n.clone()));
                            }
                        }
                        if ui.selectable_label(f.now.kind == Kind::Whip, "WHIP").clicked() {
                            pick = Some((Kind::Whip, String::new()));
                        }
                        if !f.show_all && ui.selectable_label(false, "Afficher tout...").clicked() {
                            show_all = true;
                        }
                    });
                r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Service"));
                if show_all {
                    // `on_service_currentIndexChanged` : la liste complète
                    // s'ouvre aussitôt.
                    f.show_all = true;
                    egui::Popup::open_id(ui.ctx(), r.response.id.with("popup"));
                }
                if let Some((k, n)) = pick {
                    f.select_service(k, &n);
                }
                if f.now.kind == Kind::Common
                    && let Some(link) = f.catalog.link(&f.now.service, "more_info_link")
                {
                    link_button(ui, "En savoir plus", &link);
                }
            });
            ui.end_row();
        });
    });

    group(ui, "Destination", |ui| {
        egui::Grid::new("diffusion-destination").num_columns(2).spacing([16.0, 10.0]).min_col_width(170.0).show(
            ui,
            |ui| {
                match f.now.kind {
                    Kind::Common => {
                        label(ui, "Serveur", f.now.server != o.server);
                        let mut servers = f.catalog.servers(&f.now.service);
                        if let Some(x) = &f.extra_server
                            && f.now.service == o.service
                            && !servers.iter().any(|(_, u)| u == x)
                        {
                            servers.insert(0, (x.clone(), x.clone()));
                        }
                        let shown = servers
                            .iter()
                            .find(|(_, u)| *u == f.now.server)
                            .map_or(f.now.server.clone(), |(n, _)| n.clone());
                        let mut pick = None;
                        let r = egui::ComboBox::from_id_salt("serveur-diffusion")
                            .selected_text(shown)
                            .width(300.0)
                            .height(420.0)
                            .show_ui(ui, |ui| {
                                for (n, u) in &servers {
                                    if ui.selectable_label(*u == f.now.server, n).clicked() {
                                        pick = Some(u.clone());
                                    }
                                }
                            });
                        r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Serveur"));
                        if let Some(u) = pick {
                            f.now.server = u;
                        }
                        ui.end_row();
                        if f.now.server == CUSTOM_SERVER {
                            label(ui, "Serveur personnalisé", f.now.service_custom_server != o.service_custom_server);
                            text_field(ui, &mut f.now.service_custom_server, "Serveur personnalisé");
                            ui.end_row();
                        }
                    }
                    Kind::Custom | Kind::Whip => {
                        label(ui, "Serveur", f.now.custom_server != o.custom_server);
                        text_field(ui, &mut f.now.custom_server, "Serveur");
                        ui.end_row();
                    }
                }
                // `UpdateKeyLink`.
                let key_label = if f.now.kind == Kind::Common && f.now.service == "Dacast" {
                    "Clé de l'encodeur"
                } else if f.now.kind == Kind::Whip {
                    "Jeton du porteur"
                } else {
                    "Clé de stream"
                };
                let l =
                    ui.label(RichText::new(key_label).color(if f.now.key != o.key { WARNING() } else { PARAGRAPH() }));
                if f.now.kind == Kind::Custom {
                    l.on_hover_text(
                    "RIST : entrez la clé de chiffrement.\nRTMP : entrez la clé fournie par le service.\nSRT : entrez \
                     le streamid si le service en utilise un.",
                );
                }
                ui.horizontal(|ui| {
                    secret(ui, &mut f.now.key, &mut f.show_key, key_label);
                    let mut link = match f.now.kind {
                        Kind::Common => f.catalog.link(&f.now.service, "stream_key_link"),
                        _ => None,
                    };
                    if f.now.kind == Kind::Custom && f.now.custom_server.contains("fbcdn.net") {
                        link = Some("https://www.facebook.com/live/producer?ref=OBS".to_owned());
                    }
                    if let Some(link) = link {
                        link_button(ui, "Récupérer la clé de stream", &link);
                    }
                });
                ui.end_row();
                // `ServiceChanged` / `on_useAuth_toggled` : seulement pour
                // « Personnalisé... ».
                if f.now.kind == Kind::Custom {
                    ui.label("");
                    check(ui, &mut f.now.use_auth, o.use_auth, "Utiliser l'authentification");
                    ui.end_row();
                    if f.now.use_auth {
                        label(ui, "Nom d'utilisateur", f.now.username != o.username);
                        text_field(ui, &mut f.now.username, "Nom d'utilisateur");
                        ui.end_row();
                        label(ui, "Mot de passe", f.now.password != o.password);
                        secret(ui, &mut f.now.password, &mut f.show_pw, "Mot de passe");
                        ui.end_row();
                    }
                }
            },
        );
    });

    if let Some(mtv) = f.multitrack_name() {
        group(ui, "Vidéo multipiste", |ui| {
            let service = match f.now.kind {
                Kind::Custom => "Personnalisé...".to_owned(),
                Kind::Whip => "WHIP".to_owned(),
                Kind::Common => f.now.service.clone(),
            };
            let info = match f.now.kind {
                Kind::Common => f
                    .catalog
                    .info_fields(&service)
                    .into_iter()
                    .find(|(k, _)| *k == "multitrack_video_disclaimer")
                    .map(|(_, v)| v.split("<a href=").next().unwrap_or("").to_owned()),
                _ => None,
            }
            .unwrap_or_else(|| {
                format!(
                    "{mtv} optimise automatiquement vos paramètres de flux, ce qui peut inclure l'encodage de plusieurs \
                     qualités vidéo et/ou orientations de canevas. Sélectionner cette option enverra à {service} des \
                     informations sur votre ordinateur et votre configuration logicielle."
                )
            });
            ui.label(RichText::new(info).small().color(ICON()));
            if let Some(link) = f
                .catalog
                .find(&service)
                .and_then(|(s, _)| s.get("multitrack_video_learn_more_link")?.as_str().map(str::to_owned))
            {
                link_button(ui, "En savoir plus", &link);
            }
            ui.add_space(6.0);
            check(ui, &mut f.now.multitrack, o.multitrack, &format!("Activer {mtv}"));
            let on = f.now.multitrack;
            egui::Grid::new("multipiste").num_columns(3).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.add_enabled_ui(on, |ui| {
                    label(ui, "Bande passante de streaming maximale", f.now.mt_bitrate != o.mt_bitrate)
                });
                ui.add_enabled_ui(on, |ui| check(ui, &mut f.now.mt_bitrate_auto, o.mt_bitrate_auto, "Auto"));
                ui.add_enabled_ui(on && !f.now.mt_bitrate_auto, |ui| {
                    let r = ui.add(
                        egui::DragValue::new(&mut f.now.mt_bitrate).range(0..=1_000_000).speed(50).suffix(" kbps"),
                    );
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Bande passante de streaming maximale")
                    });
                });
                ui.end_row();
                ui.add_enabled_ui(on, |ui| label(ui, "Nombre maximal de pistes vidéo", f.now.mt_tracks != o.mt_tracks));
                ui.add_enabled_ui(on, |ui| check(ui, &mut f.now.mt_tracks_auto, o.mt_tracks_auto, "Auto "));
                ui.add_enabled_ui(on && !f.now.mt_tracks_auto, |ui| {
                    let r = ui.add(egui::DragValue::new(&mut f.now.mt_tracks).range(0..=100));
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Nombre maximal de pistes vidéo")
                    });
                });
                ui.end_row();
                ui.add_enabled_ui(on, |ui| label(ui, "Canevas supplémentaire", false));
                // Seul le canevas principal existe : pas de canevas en plus.
                ui.add_enabled_ui(false, |ui| {
                    egui::ComboBox::from_id_salt("canevas-multipiste").selected_text("Aucune").show_ui(ui, |_| {});
                });
                ui.end_row();
            });
            if f.now.kind == Kind::Custom {
                ui.add_enabled_ui(on, |ui| {
                    check(
                        ui,
                        &mut f.now.mt_dump,
                        o.mt_dump,
                        "Activer le transfert de flux au format FLV (utilise les paramètres d'enregistrement simples)",
                    );
                    check(ui, &mut f.now.mt_override_on, o.mt_override_on, "Activer la configuration de remplacement");
                    ui.add_enabled_ui(f.now.mt_override_on, |ui| {
                        label(ui, "Configuration de remplacement (JSON)", f.now.mt_override != o.mt_override);
                        let r = ui.add(
                            egui::TextEdit::multiline(&mut f.now.mt_override)
                                .code_editor()
                                .desired_rows(5)
                                .desired_width(f32::INFINITY),
                        );
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::MultilineTextInput,
                                true,
                                "Configuration de remplacement (JSON)",
                            )
                        });
                    });
                });
            }
        });
    }

    if f.now.kind == Kind::Whip {
        group(ui, "Streaming en simultané", |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(
                        "Le streaming en simultané vous permet d'encoder et d'envoyer plusieurs qualités vidéo.",
                    )
                    .color(ICON()),
                );
                link_button(ui, "En savoir plus", "https://obsproject.com/kb/whip-streaming-guide");
            });
            ui.horizontal(|ui| {
                label(ui, "Nombre total de couches", f.now.whip_layers != o.whip_layers);
                let r = ui.add(egui::DragValue::new(&mut f.now.whip_layers).range(1..=4));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Nombre total de couches"));
            });
        });
    }

    // `UpdateServiceRecommendations` : caché pour « Personnalisé... ».
    if f.now.kind != Kind::Custom {
        group(ui, "Options avancées", |ui| {
            let before = f.now.ignore_recommended;
            check(
                ui,
                &mut f.now.ignore_recommended,
                o.ignore_recommended,
                "Ignorer les paramètres recommandés du service de streaming",
            );
            if f.now.ignore_recommended && !before {
                // `DisplayEnforceWarning` : il faut le confirmer.
                f.now.ignore_recommended = false;
                f.ask_ignore = true;
            }
            let r = f.recommended();
            let mut lines = Vec::new();
            if r.video_bitrate > 0 {
                lines.push(format!("Débit vidéo maximal : {} kbps", r.video_bitrate));
            }
            if r.audio_bitrate > 0 {
                lines.push(format!("Débit audio maximal : {} kbps", r.audio_bitrate));
            }
            if let Some((cx, cy)) = r.resolution {
                lines.push(format!("Résolution maximale : {cx}x{cy}"));
            }
            if r.fps > 0 {
                lines.push(format!("FPS Maximum : {}", r.fps));
            }
            if !lines.is_empty() {
                ui.label(RichText::new(lines.join("\n")).color(ICON()));
            }
        });
    }

    if f.ask_ignore {
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("ignorer-recommandations")).show(ui.ctx(), |ui| {
            ui.set_max_width(460.0);
            ui.label(RichText::new("Remplacer les paramètres recommandés").font(medium(15.0)).color(TITLE()));
            ui.add_space(8.0);
            ui.label(
                "Attention : ignorer les limitations du service de diffusion peut entraîner une dégradation de la \
                 qualité du flux voir vous empêcher de diffuser.\n\nContinuer ?",
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Oui").clicked() {
                    answer = Some(true);
                }
                if ui.button("Non").clicked() {
                    answer = Some(false);
                }
            });
        });
        if let Some(yes) = answer {
            f.ask_ignore = false;
            f.now.ignore_recommended = yes;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "obs-rs-stream-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn service_de_la_liste_enregistre_comme_obs() {
        let d = dir();
        std::fs::write(
            d.join("service.json"),
            r#"{"type":"rtmp_common","settings":{"service":"Twitch","server":"auto","key":"cle-essai"}}"#,
        )
        .unwrap();
        let mut c = Config::open(d.join("basic.ini"), obs_config::OpenType::Always).unwrap();
        let mut f = StreamForm::load(&d, &c, Catalog::load(None), (1920, 1080), 60.0);
        assert_eq!((f.now.kind, f.now.service.as_str(), f.now.server.as_str()), (Kind::Common, "Twitch", "auto"));
        assert!(!f.any());
        f.select_service(Kind::Common, "YouTube - RTMPS");
        assert!(f.now.server.starts_with("rtmps://"));
        f.save(&mut c).unwrap();
        let saved = Data::from_json_file(d.join("service.json")).unwrap();
        assert_eq!(saved.get_string("type"), "rtmp_common");
        let s = saved.get_obj("settings").unwrap();
        let keys: Vec<&str> = s.iter().map(|(k, _)| k).collect();
        assert_eq!(&keys[..5], ["service", "protocol", "server", "bwtest", "key"]);
        assert_eq!(s.get_string("protocol"), "RTMPS");
        assert_eq!(s.get_string("key"), "cle-essai");
        assert!(s.get_string("multitrack_video_disclaimer").contains("YouTube - RTMPS"));
        // Sans vidéo multipiste pour ce service : la clé est retirée.
        assert!(!c.has_user_value("Stream1", "EnableMultitrackVideo"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn personnalise_et_whip() {
        let d = dir();
        std::fs::write(
            d.join("service.json"),
            r#"{"type":"rtmp_custom","settings":{"server":"rtmps://exemple/app","use_auth":true,"username":"u","password":"p","key":"k"}}"#,
        )
        .unwrap();
        let mut c = Config::open(d.join("basic.ini"), obs_config::OpenType::Always).unwrap();
        let mut f = StreamForm::load(&d, &c, Catalog::load(None), (1920, 1080), 30.0);
        assert_eq!(f.now.kind, Kind::Custom);
        assert_eq!(f.protocol(), "RTMPS");
        assert!(f.now.use_auth);
        f.now.use_auth = false;
        f.now.ignore_recommended = true;
        f.save(&mut c).unwrap();
        let s = Data::from_json_file(d.join("service.json")).unwrap();
        let s = s.get_obj("settings").unwrap();
        let keys: Vec<&str> = s.iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ["server", "use_auth", "bwtest", "key"]);
        assert!(c.get_bool("Stream1", "IgnoreRecommended"));
        // WHIP : jeton du porteur.
        let mut f = StreamForm::load(&d, &c, Catalog::load(None), (1920, 1080), 30.0);
        f.select_service(Kind::Whip, "");
        f.now.key = "jeton".into();
        f.save(&mut c).unwrap();
        let s = Data::from_json_file(d.join("service.json")).unwrap();
        assert_eq!(s.get_string("type"), "whip_custom");
        let s = s.get_obj("settings").unwrap();
        assert_eq!((s.get_string("service"), s.get_string("bearer_token")), ("WHIP", "jeton"));
        assert_eq!(s.get_string("key"), "");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn texte_de_remplacement_serialise() {
        assert_eq!(deserialize_text(&serialize_text("{\"a\": 1}\nb")), "{\"a\": 1}\nb");
    }
}
