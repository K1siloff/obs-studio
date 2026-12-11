//! Page « Stream (flux) » des paramètres (`OBSBasicSettings_Stream.cpp`) :
//! service, serveur, clé, authentification, vidéo multipiste, WHIP et
//! valeurs recommandées. `service.json` du profil est réécrit comme
//! `SaveStream1Settings` puis `SaveService`, et `[Stream1]` de `basic.ini`
//! reçoit les seules valeurs touchées.
//!
//! Compte connecté : celui qu'OBS a lié (`[Auth] Type` de `basic.ini`) est
//! repris quand le service le porte (`OnAuthConnected`) : clé masquée,
//! « Déconnecter le compte », test de bande passante et extensions du chat
//! Twitch. Lier un nouveau compte demande les identifiants d'application
//! qu'OBS reçoit à sa compilation (`TWITCH_CLIENTID`, `YOUTUBE_CLIENTID`,
//! `RESTREAM_CLIENTID`), absents de ses sources : cela reste fait dans OBS.

use crate::multistream::Destination;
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
    /// `MultitrackExtraCanvas` (uuid, vide : aucun).
    pub mt_canvas: String,
    /// Compte d'OBS repris par ce service (`auth`).
    pub auth: Option<String>,
    /// « Activer le mode Test de bande passante » (`bwtest`, Twitch connecté).
    pub bwtest: bool,
    /// Extensions du chat Twitch (`[Twitch] AddonChoice`).
    pub addon: i64,
}

/// Comptes qu'OBS sait lier (`twitchDef`, `restreamDef`, `youtubeServices`).
const AUTH_DEFS: [&str; 5] = ["Twitch", "Restream", "YouTube - RTMP", "YouTube - RTMPS", "YouTube - HLS"];

/// `Auth::Create` : premier compte dont le nom figure dans le type.
fn auth_service(t: &str) -> Option<&'static str> {
    AUTH_DEFS.into_iter().find(|d| t.contains(d))
}

/// `IsYouTubeService`.
fn is_youtube(s: &str) -> bool {
    AUTH_DEFS[2..].contains(&s)
}

const ADDONS: [&str; 4] = ["Aucun", "BetterTTV", "FrankerFaceZ", "BetterTTV et FrankerFaceZ"];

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
    /// Clé donnée par le compte du site.
    pub(crate) site: crate::site_live::SiteKey,
    show_pw: bool,
    /// Confirmation de « Ignorer les paramètres recommandés ».
    ask_ignore: bool,
    output: (u32, u32),
    fps: f64,
    /// `main->auth` : compte lié dans OBS (`Auth::Load`).
    main_auth: Option<String>,
    /// `[YouTube] ChannelName`.
    channel: Option<String>,
    ask_disconnect: bool,
    /// Compte déconnecté à l'instant : OBS l'applique tout de suite.
    pub(crate) disconnected: bool,
    /// Multistream : autres plateformes (`multistream.json` du profil).
    pub multi: Vec<Destination>,
    multi_original: Vec<Destination>,
    /// Clés des destinations affichées en clair.
    multi_shown: Vec<bool>,
    profile_dir: PathBuf,
    /// Canevas de la collection offerts à la vidéo multipiste : uuid, nom.
    pub(crate) canvases: Vec<(String, String)>,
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
            mt_canvas: c.get_string("Stream1", "MultitrackExtraCanvas").unwrap_or("").to_owned(),
            mt_override: c
                .get_string("Stream1", "MultitrackVideoConfigOverride")
                .map(deserialize_text)
                .unwrap_or_default(),
            auth: None,
            bwtest: s.get_bool("bwtest"),
            addon: c.get_int("Twitch", "AddonChoice"),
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
            site: Default::default(),
            show_pw: false,
            ask_ignore: false,
            output,
            fps,
            main_auth: c.get_string("Auth", "Type").and_then(auth_service).map(str::to_owned),
            channel: c.get_string("YouTube", "ChannelName").map(str::to_owned),
            ask_disconnect: false,
            disconnected: false,
            multi: crate::multistream::load(profile_dir),
            multi_original: Vec::new(),
            multi_shown: Vec::new(),
            profile_dir: profile_dir.to_owned(),
            canvases: Vec::new(),
        };
        form.multi_original = form.multi.clone();
        form.attach_auth();
        if !form.multitrack_available() {
            form.now.multitrack = false;
        }
        form.original = form.now.clone();
        form
    }

    pub fn any(&self) -> bool {
        self.now != self.original || self.multi != self.multi_original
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
        self.attach_auth();
    }

    /// Fin de `ServiceChanged` : le compte d'OBS suit le service qui le
    /// porte (`OnAuthConnected`, `OnOAuthStreamKeyConnected`).
    fn attach_auth(&mut self) {
        self.now.auth = None;
        let Some(a) = self.main_auth.clone() else { return };
        let name = self.service_text();
        if name.contains(a.as_str()) || (is_youtube(&a) && is_youtube(&name)) {
            if a != "Twitch" {
                self.now.bwtest = false;
            }
            if is_youtube(&a) {
                self.now.key.clear();
            }
            self.now.auth = Some(a);
        }
    }

    /// `on_disconnectAccount_clicked`, après confirmation.
    fn disconnect(&mut self) {
        self.main_auth = None;
        self.now.auth = None;
        self.now.bwtest = false;
        self.now.key.clear();
        self.disconnected = true;
    }

    /// Choix de la liste des services (`ui->service->currentIndex()`) :
    /// type et nom pour un service de la liste.
    pub(crate) fn selection(&self) -> (Kind, String) {
        let name = if self.now.kind == Kind::Common { self.now.service.clone() } else { String::new() };
        (self.now.kind, name)
    }

    /// Remet un choix de la liste (`setCurrentIndex(lastServiceIdx)`).
    pub(crate) fn select(&mut self, sel: &(Kind, String)) {
        self.select_service(sel.0, &sel.1);
    }

    /// `obs_service_get_supported_resolutions` et `obs_service_get_max_fps`
    /// tels que `UpdateResFPSLimits` les lit : rien pour « Personnalisé... »,
    /// WHIP ou quand les recommandations sont ignorées.
    pub(crate) fn limits(&self) -> (Vec<(i64, i64)>, i64) {
        if self.now.kind != Kind::Common || self.now.ignore_recommended {
            return (Vec::new(), 0);
        }
        self.catalog.limits(&self.now.service)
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
        match self.now.kind {
            Kind::Custom => return from_output(),
            // Le service WHIP donne ses codecs (`whip-service.cpp`) ; le
            // protocole d'OBS, lui, reste « RTMP » pour WHIP (`FindProtocol`).
            Kind::Whip => return crate::services::output_codecs("WHIP"),
            Kind::Common => {}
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
        if self.multi != self.multi_original {
            crate::multistream::save(&self.profile_dir, &self.multi)?;
        }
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
        if n.auth.as_deref() == Some("Twitch") {
            c.set_int("Twitch", "AddonChoice", n.addon);
            s.set_bool("bwtest", n.bwtest);
        } else {
            s.set_bool("bwtest", false);
        }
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
        // `main->auth = auth` puis `Auth::Save` : compte retenu, ou plus aucun.
        match &n.auth {
            Some(a) => c.set_string("Auth", "Type", a),
            None => {
                c.remove_value("Auth", "Type");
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
        if n.mt_canvas != o.mt_canvas {
            c.set_string("Stream1", "MultitrackExtraCanvas", &n.mt_canvas);
        }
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
                // Compte connecté : la clé vient du compte.
                if let Some(a) = f.now.auth.clone() {
                    auth_rows(ui, f, &a, &o);
                    return;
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
                let service = if f.now.kind == Kind::Common { f.now.service.as_str() } else { "" };
                let server = if f.now.kind == Kind::Custom { f.now.custom_server.as_str() } else { "" };
                let place = crate::site_live::platform_of(service, server);
                if f.site.offers(place) {
                    ui.label("");
                    let got = ui.horizontal(|ui| f.site.button(ui, place)).inner;
                    if let Some(i) = got {
                        f.now.key = i.key;
                        if f.now.kind == Kind::Custom && !i.server.is_empty() {
                            f.now.custom_server = i.server;
                        }
                    }
                    ui.end_row();
                }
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
                ui.add_enabled_ui(on, |ui| label(ui, "Canevas supplémentaire", f.now.mt_canvas != o.mt_canvas));
                // `multitrackVideoAdditionalCanvas` : un canevas de la
                // collection (le vertical, pour le double format de Twitch).
                ui.add_enabled_ui(on, |ui| {
                    let name = f
                        .canvases
                        .iter()
                        .find(|(u, _)| *u == f.now.mt_canvas)
                        .map_or_else(|| "Aucune".to_owned(), |(_, n)| n.clone());
                    egui::ComboBox::from_id_salt("canevas-multipiste").selected_text(name).show_ui(ui, |ui| {
                        ui.selectable_value(&mut f.now.mt_canvas, String::new(), "Aucune");
                        for (uuid, n) in &f.canvases {
                            egui::translate::untranslated(|| {
                                ui.selectable_value(&mut f.now.mt_canvas, uuid.clone(), n);
                            });
                        }
                    });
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

    if f.now.auth.is_none()
        && f.now.kind == Kind::Common
        && (auth_service(&f.now.service).is_some() || is_youtube(&f.now.service))
    {
        // Lier un compte demande les identifiants privés d'OBS.
        ui.label(
            RichText::new(
                "Pour lier un compte, utilisez « Lier un compte (recommandé) » dans OBS : le compte lié est ensuite repris ici.",
            )
            .color(ICON()),
        );
        ui.add_space(8.0);
    }

    if f.ask_disconnect {
        let mut answer = None;
        crate::fenetre::Modal::new(egui::Id::unique("deconnecter-compte")).show(ui.ctx(), |ui| {
            ui.set_max_width(460.0);
            crate::fenetre::heading(ui, "Déconnecter le compte ?", 15.0);
            ui.add_space(8.0);
            ui.label(
                "Cette modification s'appliquera immédiatement. Êtes-vous sûr de vouloir déconnecter votre compte ?",
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Oui").clicked() {
                    answer = Some(true);
                }
                if crate::fenetre::cancel(ui, "Non") {
                    answer = Some(false);
                }
            });
        });
        if let Some(yes) = answer {
            f.ask_disconnect = false;
            if yes {
                f.disconnect();
            }
        }
    }

    multistream_group(ui, f);

    if f.ask_ignore {
        let mut answer = None;
        crate::fenetre::Modal::new(egui::Id::unique("ignorer-recommandations")).show(ui.ctx(), |ui| {
            ui.set_max_width(460.0);
            crate::fenetre::heading(ui, "Remplacer les paramètres recommandés", 15.0);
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
                if crate::fenetre::cancel(ui, "Non") {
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

/// Multistream : chaque plateforme de plus, avec son service (ou son
/// adresse), son serveur et sa clé ; les mêmes encodeurs servent toutes.
fn multistream_group(ui: &mut egui::Ui, f: &mut StreamForm) {
    use crate::multistream::{CUSTOM, label as dest_label};
    use egui_phosphor::regular as icon;
    group(ui, "Multistream", |ui| {
        ui.label(
            RichText::new(
                "Diffusez en même temps sur d'autres plateformes. L'image est encodée une seule fois avec les \
                 réglages du service principal, puis envoyée à chacune : prévoyez le débit montant pour toutes. \
                 Une destination « Verticale » reçoit le canevas vertical de la collection (dock Vertical), \
                 encodée à part à sa taille.",
            )
            .small()
            .color(ICON()),
        );
        ui.add_space(8.0);
        f.multi_shown.resize(f.multi.len(), false);
        let names = f.catalog.names(false);
        let mut remove = None;
        for (i, d) in f.multi.iter_mut().enumerate() {
            let n = i + 1;
            let was = f.multi_original.get(i);
            egui::Frame::new()
                .stroke(egui::Stroke::new(1.0, BORDER()))
                .corner_radius(4.0)
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let mut on = d.enabled;
                        check(ui, &mut on, was.is_none_or(|w| w.enabled), &format!("Activer la destination {n}"));
                        d.enabled = on;
                        ui.label(RichText::new(dest_label(d)).font(medium(14.0)).color(TITLE()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let b = ui.button(format!("{}  Retirer", icon::TRASH));
                            b.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::Button,
                                    true,
                                    format!("Retirer la destination {n}"),
                                )
                            });
                            if b.clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                    ui.add_space(6.0);
                    egui::Grid::new(("multistream", i)).num_columns(2).spacing([16.0, 8.0]).min_col_width(150.0).show(
                        ui,
                        |ui| {
                            label(ui, "Nom", was.is_none_or(|w| w.name != d.name));
                            text_field(ui, &mut d.name, &format!("Nom de la destination {n}"));
                            ui.end_row();
                            label(ui, "Service", was.is_none_or(|w| w.service != d.service));
                            let shown =
                                if d.service == CUSTOM { "Personnalisé...".to_owned() } else { d.service.clone() };
                            let mut pick = None;
                            let r = egui::ComboBox::from_id_salt(("multistream-service", i))
                                .selected_text(shown)
                                .width(300.0)
                                .height(380.0)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(d.service == CUSTOM, "Personnalisé...").clicked() {
                                        pick = Some(CUSTOM.to_owned());
                                    }
                                    for s in &names {
                                        if ui.selectable_label(d.service == *s, s).clicked() {
                                            pick = Some(s.clone());
                                        }
                                    }
                                });
                            r.response.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::ComboBox,
                                    true,
                                    format!("Service de la destination {n}"),
                                )
                            });
                            if let Some(s) = pick
                                && s != d.service
                            {
                                d.server = if s == CUSTOM {
                                    String::new()
                                } else {
                                    f.catalog.servers(&s).first().map(|(_, u)| u.clone()).unwrap_or_default()
                                };
                                d.service = s;
                            }
                            ui.end_row();
                            label(ui, "Serveur", was.is_none_or(|w| w.server != d.server));
                            if d.service == CUSTOM {
                                text_field(ui, &mut d.server, &format!("Serveur de la destination {n}"));
                            } else {
                                let servers = f.catalog.servers(&d.service);
                                let shown = servers
                                    .iter()
                                    .find(|(_, u)| *u == d.server)
                                    .map_or(d.server.clone(), |(n, _)| n.clone());
                                let r = egui::ComboBox::from_id_salt(("multistream-serveur", i))
                                    .selected_text(shown)
                                    .width(300.0)
                                    .height(380.0)
                                    .show_ui(ui, |ui| {
                                        for (name, u) in &servers {
                                            if u != CUSTOM_SERVER && ui.selectable_label(*u == d.server, name).clicked()
                                            {
                                                d.server.clone_from(u);
                                            }
                                        }
                                    });
                                r.response.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::ComboBox,
                                        true,
                                        format!("Serveur de la destination {n}"),
                                    )
                                });
                            }
                            ui.end_row();
                            label(ui, "Clé de stream", was.is_none_or(|w| w.key != d.key));
                            secret(ui, &mut d.key, &mut f.multi_shown[i], &format!("Clé de la destination {n}"));
                            ui.end_row();
                            label(ui, "Image", was.is_none_or(|w| w.vertical != d.vertical));
                            ui.horizontal(|ui| {
                                for (v, text) in [(false, "Horizontale (programme)"), (true, "Verticale")] {
                                    let r = ui.radio(d.vertical == v, text);
                                    r.widget_info(|| {
                                        egui::WidgetInfo::selected(
                                            egui::Role::RadioButton,
                                            true,
                                            d.vertical == v,
                                            format!("Image {} de la destination {n}", text.to_lowercase()),
                                        )
                                    });
                                    if r.clicked() {
                                        d.vertical = v;
                                    }
                                }
                            });
                            ui.end_row();
                        },
                    );
                });
            ui.add_space(8.0);
        }
        if let Some(i) = remove {
            f.multi.remove(i);
            f.multi_shown.remove(i);
        }
        let add = ui.button(format!("{}  Ajouter une destination", icon::PLUS));
        add.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Ajouter une destination"));
        if add.clicked() {
            f.multi.push(Destination { enabled: true, service: CUSTOM.to_owned(), ..Destination::default() });
        }
    });
}

/// Lignes du compte lié (`OnOAuthStreamKeyConnected`) à la place de la clé.
fn auth_rows(ui: &mut egui::Ui, f: &mut StreamForm, a: &str, o: &StreamValues) {
    if is_youtube(a) {
        label(ui, "Compte connecté", false);
        let name = f.channel.clone().unwrap_or_else(|| "Impossible de récupérer les informations de la chaîne.".into());
        ui.label(RichText::new(name).color(PARAGRAPH()));
        ui.end_row();
    }
    ui.label("");
    if ui.button("Déconnecter le compte").clicked() {
        f.ask_disconnect = true;
    }
    ui.end_row();
    if a == "Twitch" {
        ui.label("");
        check(ui, &mut f.now.bwtest, o.bwtest, "Activer le mode Test de bande passante");
        ui.end_row();
        label(ui, "Extensions du chat Twitch", f.now.addon != o.addon);
        let cur = usize::try_from(f.now.addon).ok().filter(|i| *i < ADDONS.len());
        let r = egui::ComboBox::from_id_salt("extensions-twitch")
            .selected_text(cur.map_or("", |i| ADDONS[i]))
            .width(300.0)
            .show_ui(ui, |ui| {
                for (i, n) in ADDONS.iter().enumerate() {
                    if ui.selectable_label(cur == Some(i), *n).clicked() {
                        f.now.addon = i as i64;
                    }
                }
            });
        r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Extensions du chat Twitch"));
        ui.end_row();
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
    fn compte_lie_dans_obs() {
        let d = dir();
        std::fs::write(
            d.join("service.json"),
            r#"{"type":"rtmp_common","settings":{"service":"Twitch","server":"auto","bwtest":true,"key":"k"}}"#,
        )
        .unwrap();
        std::fs::write(
            d.join("basic.ini"),
            "[Auth]
Type=Twitch
[Twitch]
AddonChoice=2
",
        )
        .unwrap();
        let mut c = Config::open(d.join("basic.ini"), obs_config::OpenType::Always).unwrap();
        let mut f = StreamForm::load(&d, &c, Catalog::load(None), (1920, 1080), 30.0);
        assert_eq!((f.now.auth.as_deref(), f.now.bwtest, f.now.addon), (Some("Twitch"), true, 2));
        assert!(!f.any());
        // Un autre service perd le compte, Twitch le retrouve.
        f.select_service(Kind::Common, "YouTube - RTMPS");
        assert!(f.now.auth.is_none());
        f.select_service(Kind::Common, "Twitch");
        assert_eq!(f.now.auth.as_deref(), Some("Twitch"));
        f.now.addon = 3;
        f.save(&mut c).unwrap();
        assert_eq!((c.get_int("Twitch", "AddonChoice"), c.get_string("Auth", "Type")), (3, Some("Twitch")));
        let saved = Data::from_json_file(d.join("service.json")).unwrap();
        assert!(saved.get_obj("settings").unwrap().get_bool("bwtest"));
        // Déconnecté : plus de compte, clé vidée, test de bande passante coupé.
        f.disconnect();
        assert!(f.disconnected);
        f.save(&mut c).unwrap();
        assert!(!c.has_user_value("Auth", "Type"));
        let saved = Data::from_json_file(d.join("service.json")).unwrap();
        let st = saved.get_obj("settings").unwrap();
        assert!(!st.get_bool("bwtest"));
        assert_eq!(st.get_string("key"), "");
        // YouTube lié : la clé est retirée dès le chargement, sans rien marquer.
        std::fs::write(
            d.join("service.json"),
            r#"{"type":"rtmp_common","settings":{"service":"YouTube - RTMPS","server":"x","key":"k"}}"#,
        )
        .unwrap();
        std::fs::write(
            d.join("basic.ini"),
            "[Auth]
Type=YouTube - RTMPS
[YouTube]
ChannelName=Chaîne
",
        )
        .unwrap();
        let c = Config::open(d.join("basic.ini"), obs_config::OpenType::Always).unwrap();
        let f = StreamForm::load(&d, &c, Catalog::load(None), (1920, 1080), 30.0);
        assert!(f.now.auth.as_deref().is_some_and(is_youtube));
        assert_eq!((f.now.key.as_str(), f.channel.as_deref()), ("", Some("Chaîne")));
        assert!(!f.any());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn texte_de_remplacement_serialise() {
        assert_eq!(deserialize_text(&serialize_text("{\"a\": 1}\nb")), "{\"a\": 1}\nb");
    }
}
