//! Contrôles d'OBS quand le service de diffusion change
//! (`OBSBasicSettings_Stream.cpp`) : encodeurs que le service n'accepte pas
//! (`ServiceSupportsCodecCheck`, puis `ResetEncoders`) et résolution ou
//! débit d'images imposés (`UpdateResFPSLimits`), avec les mêmes questions
//! et les mêmes retours en arrière quand on répond non.
//!
//! OBS lance aussi `UpdateResFPSLimits` juste après le chargement : la
//! question peut donc venir dès l'ouverture des paramètres.

use crate::settings::{FPS_COMMON, VideoForm};
use crate::settings_output::OutputForm;
use crate::settings_stream::{Kind, StreamForm};
use crate::theme::*;
use eframe::egui::{self, RichText};

type Sel = (Kind, String);
type Codecs = (Vec<&'static str>, Vec<&'static str>);

const CODEC_TITLE: &str = "Encodeur incompatible";
const CODEC_MSG: &str = "Le service de streaming \"%1\" ne prend pas en charge l'encodeur \"%2\". L'encodeur sera \
                         changé en \"%3\".\n\nVoulez-vous continuer ?";
const CODEC_MSG2: &str = "Le service de streaming \"%1\" ne prend pas en charge les encodeurs \"%2\" et \"%3\". Les \
                          encodeurs seront changés en \"%4\" et \"%5\".\n\nVoulez-vous continuer ?";
const RES_TITLE: &str = "Résolution ou débit d'images incompatible";
const RES_MSG: &str = "Ce service de streaming ne prend pas en charge la résolution de sortie et/ou le débit d'images \
                       actuel. Ils seront modifiés à la valeur compatible la plus proche :\n\n%1\n\n Voulez vous \
                       continuer ?";

/// `QString::arg` à plusieurs valeurs : `%1`… remplacés en une passe.
fn qarg(t: &str, args: &[&str]) -> String {
    let mut out = String::new();
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        if c == '%'
            && let Some(d) = it.peek().and_then(|d| d.to_digit(10))
            && (1..=args.len()).contains(&(d as usize))
        {
            it.next();
            out.push_str(args[d as usize - 1]);
            continue;
        }
        out.push(c);
    }
    out
}

#[derive(Clone, Debug)]
enum Ask {
    /// `ServiceSupportsCodecCheck` ; `from_custom` : venu du serveur
    /// personnalisé (`on_customServer_textChanged`).
    Codec { msg: String, from_custom: bool },
    /// `UpdateResFPSLimits` ; `accept` : appelé au changement de service
    /// (qui retient alors le nouveau service).
    Res { msg: String, accept: bool, res: Vec<(i64, i64)>, max_fps: i64, closest: (i64, i64), fps: Option<usize> },
}

pub(crate) struct StreamChecks {
    /// `lastServiceIdx`.
    last: Sel,
    /// `lastCustomServer`.
    last_custom: String,
    seen: Sel,
    seen_custom: String,
    seen_ignore: bool,
    /// Codecs des listes d'encodeurs affichées (dernier `ResetEncoders`).
    listed: Codecs,
    /// `UpdateResFPSLimits` mis en file au chargement.
    startup: bool,
    ask: Option<Ask>,
}

impl StreamChecks {
    pub fn new(stream: &StreamForm) -> Self {
        let sel = stream.selection();
        Self {
            last: sel.clone(),
            last_custom: stream.now.custom_server.clone(),
            seen: sel,
            seen_custom: stream.now.custom_server.clone(),
            seen_ignore: stream.now.ignore_recommended,
            listed: stream.codecs(),
            startup: true,
            ask: None,
        }
    }

    /// Une image : question en cours, sinon réaction au dernier changement
    /// de la page Stream (signaux de Qt).
    pub fn step(
        &mut self,
        ctx: &egui::Context,
        stream: &mut StreamForm,
        output: &mut OutputForm,
        video: &mut VideoForm,
    ) {
        if let Some(ask) = &self.ask {
            let (title, msg) = match ask {
                Ask::Codec { msg, .. } => (CODEC_TITLE, msg.clone()),
                Ask::Res { msg, .. } => (RES_TITLE, msg.clone()),
            };
            if let Some(yes) = question(ctx, title, &msg) {
                self.answer(yes, stream, output, video);
            }
            return;
        }
        self.react(stream, output, video);
    }

    fn react(&mut self, stream: &mut StreamForm, output: &mut OutputForm, video: &mut VideoForm) {
        if std::mem::take(&mut self.startup) {
            self.res_fps(stream, video, false);
            return;
        }
        let sel = stream.selection();
        if sel != self.seen {
            // `on_service_currentIndexChanged`.
            self.seen = sel;
            self.seen_custom.clone_from(&stream.now.custom_server);
            if self.codec_check(stream, output, false) && self.res_fps(stream, video, true) {
                self.accept(stream);
            }
        } else if stream.now.custom_server != self.seen_custom {
            // `on_customServer_textChanged` (champ de « Personnalisé... » et WHIP).
            self.seen_custom.clone_from(&stream.now.custom_server);
            if stream.now.kind != Kind::Common && self.codec_check(stream, output, true) {
                self.last_custom.clone_from(&stream.now.custom_server);
            }
        } else if stream.now.ignore_recommended != self.seen_ignore {
            // `ignoreRecommended` basculé.
            self.seen_ignore = stream.now.ignore_recommended;
            self.res_fps(stream, video, false);
        }
    }

    /// Service retenu (`lastServiceIdx`, `lastCustomServer`).
    fn accept(&mut self, stream: &StreamForm) {
        self.last = stream.selection();
        if stream.now.kind == Kind::Custom {
            self.last_custom.clone_from(&stream.now.custom_server);
        }
    }

    /// `ServiceSupportsCodecCheck` : vrai si les encodeurs conviennent ;
    /// sinon la question est posée.
    fn codec_check(&mut self, stream: &StreamForm, output: &mut OutputForm, from_custom: bool) -> bool {
        let (v, a) = stream.codecs();
        let (vok, aok) = output.codecs_ok(&v, &a);
        if vok && aok {
            if stream.selection() != self.last || stream.is_custom() {
                output.reset_encoders(&v, &a);
                self.listed = (v, a);
            }
            return true;
        }
        let [cv, fv, ca, fa] = output.codec_names((&self.listed.0, &self.listed.1));
        let service = stream.service_text();
        let msg = if !vok && !aok {
            qarg(CODEC_MSG2, &[&service, &cv, &ca, &fv, &fa])
        } else if vok {
            qarg(CODEC_MSG, &[&service, &ca, &fa])
        } else {
            qarg(CODEC_MSG, &[&service, &cv, &fv])
        };
        self.ask = Some(Ask::Codec { msg, from_custom });
        false
    }

    /// `UpdateResFPSLimits` : vrai si la sortie convient (la page Vidéo est
    /// alors limitée aux valeurs du service) ; sinon la question est posée.
    fn res_fps(&mut self, stream: &StreamForm, video: &mut VideoForm, accept: bool) -> bool {
        let (res, max_fps) = stream.limits();
        let (closest, fps) = video.closest(&res, max_fps);
        if video.res_fps_valid(&res, max_fps) {
            video.enforce(&res, max_fps, closest, fps, false);
            return true;
        }
        let mut lines = Vec::new();
        if !res.is_empty() {
            lines.push(format!("Résolution : {}x{}", closest.0, closest.1));
        }
        if max_fps > 0 {
            lines.push(format!("FPS : {}", fps.map_or("", |i| FPS_COMMON[i])));
        }
        let msg = qarg(RES_MSG, &[&lines.join("\n")]);
        self.ask = Some(Ask::Res { msg, accept, res, max_fps, closest, fps });
        false
    }

    /// Réponse à la question en cours.
    fn answer(&mut self, yes: bool, stream: &mut StreamForm, output: &mut OutputForm, video: &mut VideoForm) {
        let Some(ask) = self.ask.take() else { return };
        let sel = stream.selection();
        match ask {
            Ask::Codec { from_custom, .. } => {
                if !yes {
                    if self.last.0 == Kind::Custom && sel == self.last {
                        stream.now.custom_server.clone_from(&self.last_custom);
                    } else if sel != self.last {
                        stream.select(&self.last);
                    }
                    return;
                }
                let (v, a) = stream.codecs();
                output.reset_encoders(&v, &a);
                self.listed = (v, a);
                if from_custom {
                    self.last_custom.clone_from(&stream.now.custom_server);
                } else if self.res_fps(stream, video, true) {
                    self.accept(stream);
                }
            }
            Ask::Res { accept, res, max_fps, closest, fps, .. } => {
                if !yes {
                    if sel != self.last {
                        stream.select(&self.last);
                    } else {
                        stream.now.ignore_recommended = true;
                    }
                    return;
                }
                video.enforce(&res, max_fps, closest, fps, true);
                if accept {
                    self.accept(stream);
                }
            }
        }
    }
}

/// `OBSMessageBox::question` : Oui / Non.
pub(crate) fn question(ctx: &egui::Context, title: &str, msg: &str) -> Option<bool> {
    let mut answer = None;
    egui::Modal::new(egui::Id::unique(("question-service", title))).show(ctx, |ui| {
        ui.set_max_width(480.0);
        ui.label(RichText::new(title).font(medium(15.0)).color(TITLE()));
        ui.add_space(8.0);
        ui.label(msg);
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
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoders::Encoders;
    use crate::services::Catalog;
    use obs_config::{Config, OpenType};
    use std::path::PathBuf;

    fn dir() -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "obs-rs-checks-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn forms(service: &str, video: &str) -> (PathBuf, StreamForm, OutputForm, VideoForm) {
        let d = dir();
        std::fs::write(d.join("service.json"), service).unwrap();
        std::fs::write(d.join("basic.ini"), video).unwrap();
        let c = Config::open(d.join("basic.ini"), OpenType::Always).unwrap();
        let s = StreamForm::load(&d, &c, Catalog::load(None), (2560, 1440), 30.0);
        let mut e = Encoders::fallback();
        e.list.push(crate::encoders::Encoder { id: "ffmpeg_svt_av1".into(), name: "SVT-AV1".into(), video: true });
        let o = OutputForm::load(&c, &d, e, (2560, 1440), (2560, 1440), false);
        let v = VideoForm::load(&c, &[(2560, 1440)], (2560, 1440));
        (d, s, o, v)
    }

    const TWITCH: &str = r#"{"type":"rtmp_common","settings":{"service":"Twitch","server":"auto","key":"k"}}"#;
    const VIDEO_1440: &str = "[Video]\nBaseCX=2560\nBaseCY=1440\nOutputCX=2560\nOutputCY=1440\nFPSType=1\nFPSInt=120\n";

    #[test]
    fn qarg_une_passe() {
        assert_eq!(qarg("%1 et %2 (%3)", &["%2", "b"]), "%2 et b (%3)");
    }

    #[test]
    fn resolution_et_debit_imposes() {
        let (d, mut s, mut o, mut v) = forms(TWITCH, VIDEO_1440);
        let mut k = StreamChecks::new(&s);
        // Chargement : Twitch n'impose rien, la sortie reste libre.
        k.react(&mut s, &mut o, &mut v);
        assert!(k.ask.is_none() && v.locked_res.is_none());

        // Facebook Live : 2560x1440 à 120 FPS (entier) n'est pas accepté.
        s.select(&(Kind::Common, "Facebook Live".into()));
        k.react(&mut s, &mut o, &mut v);
        let Some(Ask::Res { msg, .. }) = &k.ask else { panic!("question attendue : {:?}", k.ask) };
        assert!(msg.contains("plus proche :\n\nRésolution : 1920x1080\nFPS : 60\n\n Voulez vous continuer ?"), "{msg}");

        // Non : retour à Twitch, rien n'a bougé.
        k.answer(false, &mut s, &mut o, &mut v);
        assert_eq!(s.selection(), (Kind::Common, "Twitch".to_owned()));
        k.react(&mut s, &mut o, &mut v);
        assert!(k.ask.is_none());
        assert_eq!((v.output_text.as_str(), v.fps_type), ("2560x1440", 1));

        // Oui : sortie dans la liste fermée, débit courant 60, types grisés.
        s.select(&(Kind::Common, "Facebook Live".into()));
        k.react(&mut s, &mut o, &mut v);
        k.answer(true, &mut s, &mut o, &mut v);
        assert_eq!(k.last, (Kind::Common, "Facebook Live".to_owned()));
        assert_eq!(v.output_text, "1920x1080");
        assert_eq!(v.locked_res.as_deref().map(<[String]>::len), Some(4));
        assert_eq!((v.fps_type, v.fps_common.as_str(), v.max_fps), (0, "60", 60));
        assert!(v.changed.output && v.changed.fps_type && v.changed.fps_common);
        assert_eq!(v.scaled_aspect, "Format d'image 16:9");
        let mut c = Config::open(d.join("basic.ini"), OpenType::Always).unwrap();
        v.save(&mut c);
        assert_eq!((c.get_uint("Video", "OutputCX"), c.get_uint("Video", "OutputCY")), (1920, 1080));
        assert_eq!((c.get_uint("Video", "FPSType"), c.get_string("Video", "FPSCommon")), (0, Some("60")));

        // Recommandations ignorées : la liste redevient libre, texte gardé.
        s.now.ignore_recommended = true;
        k.react(&mut s, &mut o, &mut v);
        assert!(k.ask.is_none() && v.locked_res.is_none() && v.max_fps == 0);
        assert_eq!(v.output_text, "1920x1080");
        assert!(v.output_list.contains(&"2560x1440".to_owned()));

        // Décochée avec une sortie hors liste : Non recoche la case.
        v.output_text = "1280x800".into();
        s.now.ignore_recommended = false;
        k.react(&mut s, &mut o, &mut v);
        assert!(matches!(k.ask, Some(Ask::Res { accept: false, .. })));
        k.answer(false, &mut s, &mut o, &mut v);
        assert!(s.now.ignore_recommended);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn question_des_l_ouverture() {
        let fb = r#"{"type":"rtmp_common","settings":{"service":"Facebook Live","server":"x","key":"k"}}"#;
        let (d, mut s, mut o, mut v) = forms(fb, VIDEO_1440);
        let mut k = StreamChecks::new(&s);
        k.react(&mut s, &mut o, &mut v);
        assert!(matches!(k.ask, Some(Ask::Res { accept: false, .. })));
        // Non au même service : les recommandations sont ignorées.
        k.answer(false, &mut s, &mut o, &mut v);
        assert!(s.now.ignore_recommended && s.any());
        k.react(&mut s, &mut o, &mut v);
        assert!(k.ask.is_none() && v.locked_res.is_none());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn encodeur_incompatible() {
        // WHIP n'accepte qu'Opus ; Twitch que l'AAC.
        let whip = r#"{"type":"whip_custom","settings":{"server":"https://exemple/whip","bearer_token":"t"}}"#;
        let (d, mut s, mut o, mut v) = forms(whip, "[SimpleOutput]\nStreamAudioEncoder=opus\n");
        let mut k = StreamChecks::new(&s);
        k.react(&mut s, &mut o, &mut v);
        assert!(k.ask.is_none());
        s.select(&(Kind::Common, "Twitch".into()));
        k.react(&mut s, &mut o, &mut v);
        let Some(Ask::Codec { msg, from_custom: false }) = &k.ask else { panic!("{:?}", k.ask) };
        assert_eq!(
            msg,
            "Le service de streaming \"Twitch\" ne prend pas en charge l'encodeur \"Opus\". L'encodeur sera changé \
             en \"AAC\".\n\nVoulez-vous continuer ?"
        );
        // Non : retour à WHIP, Opus gardé.
        k.answer(false, &mut s, &mut o, &mut v);
        assert_eq!(s.now.kind, Kind::Whip);
        k.react(&mut s, &mut o, &mut v);
        assert!(k.ask.is_none());
        assert_eq!(o.now.simple.stream_aenc, "opus");
        // Oui : AAC, service retenu.
        s.select(&(Kind::Common, "Twitch".into()));
        k.react(&mut s, &mut o, &mut v);
        k.answer(true, &mut s, &mut o, &mut v);
        assert_eq!(o.now.simple.stream_aenc, "aac");
        assert_eq!(k.last, (Kind::Common, "Twitch".to_owned()));
        assert!(o.blocker(&s).is_none());

        // Mode avancé, deux encodeurs : AV1 et Opus vers un service H.264/AAC.
        o.now.advanced = true;
        o.now.stream.encoder = "ffmpeg_svt_av1".into();
        o.now.stream.aencoder = "ffmpeg_opus".into();
        s.select(&(Kind::Common, "Facebook Live".into()));
        s.now.ignore_recommended = true;
        k.seen_ignore = true;
        k.react(&mut s, &mut o, &mut v);
        let Some(Ask::Codec { msg, .. }) = &k.ask else { panic!("{:?}", k.ask) };
        assert!(msg.contains("ne prend pas en charge les encodeurs \"SVT-AV1\" et \"FFmpeg Opus\""), "{msg}");
        assert!(msg.contains("changés en \"x264\" et \"FFmpeg AAC\""), "{msg}");
        k.answer(true, &mut s, &mut o, &mut v);
        assert_eq!((o.now.stream.encoder.as_str(), o.now.stream.aencoder.as_str()), ("obs_x264", "ffmpeg_aac"));
        std::fs::remove_dir_all(&d).ok();
    }
}
