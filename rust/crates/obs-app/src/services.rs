//! Services de diffusion d'OBS (`plugins/rtmp-services`, `rtmp-common.c`) :
//! `services.json` (la copie mise à jour par OBS dans `plugin_config`
//! d'abord, sinon celle livrée avec OBS), serveurs, liens, protocole et
//! valeurs recommandées. Les serveurs de Twitch et d'Amazon IVS viennent du
//! cache qu'OBS garde (`twitch_ingests.json`, `amazon_ivs_ingests.json`) ;
//! rien n'est téléchargé ici.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// `RTMP_SERVICES_FORMAT_VERSION`.
const FORMAT_VERSION: i64 = 5;

const BUILTIN: &str = include_str!("../../../../plugins/rtmp-services/data/services.json");

/// Protocoles de sortie enregistrés par OBS sous Windows (obs-outputs,
/// obs-ffmpeg, obs-webrtc).
const PROTOCOLS: &[&str] = &["RTMP", "RTMPS", "HLS", "SRT", "RIST", "WHIP"];

/// `CustomServerUUID()` : valeur de « Spécifier un serveur personnalisé... ».
pub const CUSTOM_SERVER: &str = "{241da255-70f2-4bbb-bef7-509695bf8e65}";

/// Un serveur de diffusion d'OBS (`struct ingest`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Ingest {
    name: String,
    url: String,
    rtmps_url: String,
}

pub struct Catalog {
    services: Vec<Value>,
    twitch: Vec<Ingest>,
    ivs: Vec<Ingest>,
}

/// Dossier `plugin_config/rtmp-services` d'OBS.
pub fn config_dir(obs_dir: &Path) -> PathBuf {
    obs_dir.join("plugin_config").join("rtmp-services")
}

fn str_val<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str()
}

/// `sscanf(s, "%dx%d", &cx, &cy)` : valeurs lues, la seconde absente si le
/// texte s'arrête avant.
pub(crate) fn scan_res(s: &str) -> (Option<i64>, Option<i64>) {
    fn int(s: &str) -> Option<(i64, &str)> {
        let t = s.trim_start();
        let (sign, rest) = match t.as_bytes().first() {
            Some(b'-') => (-1, &t[1..]),
            Some(b'+') => (1, &t[1..]),
            _ => (1, t),
        };
        let n = rest.bytes().take_while(u8::is_ascii_digit).count();
        let v: i64 = rest[..n].parse().ok()?;
        Some((sign * v, &rest[n..]))
    }
    let Some((cx, rest)) = int(s) else { return (None, None) };
    let Some(rest) = rest.strip_prefix('x') else { return (Some(cx), None) };
    (Some(cx), int(rest).map(|(v, _)| v))
}

/// `open_json_file` : la liste des services, si la version est la bonne.
fn open_json(text: &str) -> Option<Vec<Value>> {
    let root: Value = serde_json::from_str(text).ok()?;
    if root.get("format_version")?.as_i64()? != FORMAT_VERSION {
        return None;
    }
    root.get("services")?.as_array().cloned()
}

/// `load_service_data` + `load_ingests` : « Default », remplacé par le
/// cache s'il en donne plus d'un.
fn load_ingests(dir: Option<&Path>, file: &str, default_url: &str) -> Vec<Ingest> {
    let def = vec![Ingest { name: "Default".into(), url: default_url.into(), rtmps_url: String::new() }];
    let Some(text) = dir.and_then(|d| std::fs::read_to_string(d.join(file)).ok()) else { return def };
    let Ok(root) = serde_json::from_str::<Value>(&text) else { return def };
    let Some(list) = root.get("ingests").and_then(Value::as_array) else { return def };
    if list.len() <= 1 {
        return def;
    }
    let out: Vec<Ingest> = list
        .iter()
        .filter_map(|item| {
            let name = str_val(item, "name")?;
            let url = str_val(item, "url_template")?;
            if name.contains("deprecated") || name.contains("depracated") {
                return None;
            }
            Some(Ingest {
                name: name.to_owned(),
                url: url.replace("/{stream_key}", ""),
                rtmps_url: str_val(item, "url_template_secure").unwrap_or("").replace("/{stream_key}", ""),
            })
        })
        .collect();
    if out.is_empty() { def } else { out }
}

/// Valeurs recommandées par un service (`UpdateServiceRecommendations`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recommended {
    pub video_bitrate: i64,
    pub audio_bitrate: i64,
    /// Plus grande résolution acceptée (`cx + cy` le plus grand).
    pub resolution: Option<(i64, i64)>,
    pub fps: i64,
}

impl Catalog {
    /// `open_services_file` : la copie de `plugin_config`, sinon celle
    /// d'OBS.
    pub fn load(plugin_config: Option<&Path>) -> Self {
        let services = plugin_config
            .and_then(|d| std::fs::read_to_string(d.join("services.json")).ok())
            .and_then(|t| open_json(&t))
            .or_else(|| open_json(BUILTIN))
            .unwrap_or_default();
        Self {
            services,
            twitch: load_ingests(
                plugin_config,
                "twitch_ingests.json",
                "rtmp://ingest.global-contribute.live-video.net/app",
            ),
            ivs: load_ingests(
                plugin_config,
                "amazon_ivs_ingests.json",
                "rtmps://ingest.global-contribute.live-video.net:443/app/",
            ),
        }
    }

    /// Serveur « Auto » d'après la liste gardée par OBS (premier ingest) :
    /// `auto` de Twitch, `auto-rtmps` / `auto-rtmp` d'Amazon IVS.
    pub fn ingest(&self, service: &str, server: &str) -> Option<String> {
        match (service, server) {
            ("Twitch", "auto") => self.twitch.first().map(|i| i.url.clone()),
            ("Amazon IVS", "auto-rtmp") => self.ivs.first().map(|i| i.url.clone()),
            ("Amazon IVS", "auto-rtmps") => {
                self.ivs.first().map(|i| if i.rtmps_url.is_empty() { i.url.clone() } else { i.rtmps_url.clone() })
            }
            _ => None,
        }
    }

    /// `is_protocol_available`.
    fn available(service: &Value) -> bool {
        if let Some(p) = str_val(service, "protocol") {
            return PROTOCOLS.contains(&p);
        }
        service.get("servers").and_then(Value::as_array).is_some_and(|servers| {
            servers.iter().any(|s| {
                let url = str_val(s, "url").unwrap_or("");
                url.starts_with("rtmp://") || url.starts_with("rtmps://")
            })
        })
    }

    /// `find_service` : par nom ou par ancien nom ; rend aussi le nom actuel.
    pub fn find(&self, name: &str) -> Option<(&Value, &str)> {
        self.services.iter().filter(|s| Self::available(s)).find_map(|s| {
            let cur = str_val(s, "name")?;
            if cur == name {
                return Some((s, cur));
            }
            let alt = s.get("alt_names").and_then(Value::as_array)?;
            alt.iter().any(|a| a.as_str() == Some(name)).then_some((s, cur))
        })
    }

    /// `add_services` : services courants (ou tous), dans l'ordre du
    /// fichier ; triés sans casse quand tous sont montrés (`LoadServices`).
    pub fn names(&self, show_all: bool) -> Vec<String> {
        let mut names: Vec<String> = self
            .services
            .iter()
            .filter(|s| Self::available(s))
            .filter_map(|s| {
                let name = str_val(s, "name")?;
                let common = s.get("common").and_then(Value::as_bool).unwrap_or(false);
                if !show_all && !common {
                    return None;
                }
                s.get("servers").and_then(Value::as_array)?;
                Some(name.to_owned())
            })
            .collect();
        if show_all {
            names.sort_by_key(|n| n.to_lowercase());
        }
        names
    }

    /// `fill_servers` puis `UpdateServerList` : (nom, adresse).
    pub fn servers(&self, name: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let Some((service, name)) = self.find(name) else { return out };
        let Some(servers) = service.get("servers").and_then(Value::as_array) else { return out };
        let mut from_json = true;
        if name == "Twitch" {
            out.push(("Auto (Recommandé)".to_owned(), "auto".to_owned()));
            if self.twitch.len() > 1 {
                out.extend(self.twitch.iter().map(|i| (i.name.clone(), i.url.clone())));
                from_json = false;
            }
        }
        if name == "Nimo TV" {
            out.push(("Auto (Recommandé)".to_owned(), "auto".to_owned()));
        }
        if name == "Amazon IVS" {
            out.push(("Auto (RTMPS, Recommandé)".to_owned(), "auto-rtmps".to_owned()));
            out.push(("Auto (RTMP)".to_owned(), "auto-rtmp".to_owned()));
            if self.ivs.len() > 1 {
                out.extend(self.ivs.iter().map(|i| (format!("{} (RTMPS)", i.name), i.rtmps_url.clone())));
                out.extend(self.ivs.iter().map(|i| (format!("{} (RTMP)", i.name), i.url.clone())));
                from_json = false;
            }
        }
        if from_json {
            for s in servers {
                if let (Some(n), Some(u)) = (str_val(s, "name"), str_val(s, "url")) {
                    out.push((n.to_owned(), u.to_owned()));
                }
            }
        }
        if name == "Twitch" || name == "Amazon IVS" {
            out.push(("Spécifier un serveur personnalisé...".to_owned(), CUSTOM_SERVER.to_owned()));
        }
        out
    }

    /// `rtmp_common_get_supported_video_codecs` / `…_audio_codecs` : liste
    /// du service, s'il en donne une.
    pub fn codecs(&self, name: &str, key: &str) -> Option<Vec<&'static str>> {
        let list = self.find(name)?.0.get(key)?.as_array()?;
        Some(list.iter().filter_map(|v| v.as_str()).filter_map(crate::encoders::known_codec).collect())
    }

    pub fn link(&self, name: &str, key: &str) -> Option<String> {
        self.find(name).and_then(|(s, _)| str_val(s, key)).map(str::to_owned)
    }

    /// `update_protocol` / `get_protocol`.
    pub fn protocol(&self, name: &str) -> String {
        let Some((s, _)) = self.find(name) else { return "RTMP".into() };
        if let Some(p) = str_val(s, "protocol") {
            return p.to_owned();
        }
        let first = s.get("servers").and_then(|v| v.get(0)).and_then(|v| str_val(v, "url")).unwrap_or("");
        if first.starts_with("rtmps://") { "RTMPS".into() } else { "RTMP".into() }
    }

    /// Vidéo multipiste : nom donné par le service (`multitrack_video_name`)
    /// s'il en propose une (`multitrack_video_configuration_url`).
    pub fn multitrack(&self, name: &str) -> Option<String> {
        let (s, _) = self.find(name)?;
        str_val(s, "multitrack_video_configuration_url")?;
        Some(str_val(s, "multitrack_video_name").unwrap_or("Multitrack Video").to_owned())
    }

    /// `copy_info_to_settings` : champs qu'OBS ajoute aux réglages du
    /// service, dans son ordre.
    pub fn info_fields(&self, name: &str) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let Some((s, cur)) = self.find(name) else { return out };
        for k in ["more_info_link", "stream_key_link", "multitrack_video_configuration_url", "multitrack_video_name"] {
            if let Some(v) = str_val(s, k) {
                out.push((k, v.to_owned()));
            }
        }
        let mtv_name = str_val(s, "multitrack_video_name").unwrap_or("Multitrack Video");
        if str_val(s, "multitrack_video_name").is_none() {
            out.push(("multitrack_video_name", mtv_name.to_owned()));
        }
        let mut disclaimer = "%1 optimise automatiquement vos paramètres de flux, ce qui peut inclure l'encodage de \
                              plusieurs qualités vidéo et/ou orientations de canevas. Sélectionner cette option \
                              enverra à %2 des informations sur votre ordinateur et votre configuration logicielle."
            .replace("%1", mtv_name)
            .replace("%2", cur);
        if let Some(link) = str_val(s, "multitrack_video_learn_more_link") {
            disclaimer.push_str(&"<a href='%1'>En savoir plus</a>".replace("%1", link));
        }
        out.push(("multitrack_video_disclaimer", disclaimer));
        out
    }

    /// `rtmp_common_get_max_bitrate`, `get_supported_resolutions`,
    /// `get_max_fps` ; la matrice de débits dépend de la sortie vidéo.
    pub fn recommended(&self, name: &str, output: (u32, u32), fps: f64) -> Recommended {
        let mut r = Recommended::default();
        let Some(rec) = self.find(name).and_then(|(s, _)| s.get("recommended")) else { return r };
        r.audio_bitrate = rec.get("max audio bitrate").and_then(Value::as_i64).unwrap_or(0);
        if let Some(matrix) = rec.get("bitrate matrix").and_then(Value::as_array) {
            for item in matrix {
                let Some(res) = str_val(item, "res") else { continue };
                let Some((cx, cy)) = res.split_once('x') else { continue };
                let (Ok(cx), Ok(cy)) = (cx.trim().parse::<u32>(), cy.trim().parse::<u32>()) else { continue };
                let max_fps = item.get("fps").and_then(Value::as_i64).unwrap_or(0) as f64 + 0.0000001;
                if output == (cx, cy) && fps <= max_fps {
                    r.video_bitrate = item.get("max bitrate").and_then(Value::as_i64).unwrap_or(0);
                    break;
                }
            }
        }
        if r.video_bitrate == 0 {
            r.video_bitrate = rec.get("max video bitrate").and_then(Value::as_i64).unwrap_or(0);
        }
        let (list, max_fps) = self.limits(name);
        r.resolution = list.into_iter().fold(None, |best: Option<(i64, i64)>, r| match best {
            Some(b) if b.0 + b.1 >= r.0 + r.1 => Some(b),
            _ => Some(r),
        });
        r.fps = max_fps;
        r
    }

    /// `rtmp_common_get_supported_resolutions` et `rtmp_common_get_max_fps` :
    /// résolutions imposées par le service (« %dx%d », valeurs positives)
    /// et débit d'images maximal (0 : aucun).
    pub fn limits(&self, name: &str) -> (Vec<(i64, i64)>, i64) {
        let Some(rec) = self.find(name).and_then(|(s, _)| s.get("recommended")) else { return (Vec::new(), 0) };
        let res = rec
            .get("supported resolutions")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .filter_map(|v| match scan_res(v.as_str()?) {
                        (Some(cx), Some(cy)) if cx > 0 && cy > 0 => Some((cx, cy)),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        (res, rec.get("max fps").and_then(Value::as_i64).unwrap_or(0))
    }

    /// `ensure_valid_url` : pour Facebook, une adresse hors liste devient la
    /// première.
    pub fn valid_server(&self, name: &str, server: &str) -> Option<String> {
        if !name.to_lowercase().contains("facebook") {
            return None;
        }
        let (s, _) = self.find(name)?;
        let urls: Vec<&str> = s.get("servers")?.as_array()?.iter().filter_map(|v| str_val(v, "url")).collect();
        if urls.iter().any(|u| u.eq_ignore_ascii_case(server)) { None } else { urls.first().map(|u| (*u).to_owned()) }
    }
}

/// Codecs de la sortie qui sert le protocole (`encoded_video_codecs`,
/// `encoded_audio_codecs` de `rtmp_output`, `ffmpeg_hls_muxer`,
/// `ffmpeg_mpegts_muxer`, `whip_output`).
pub fn output_codecs(protocol: &str) -> (Vec<&'static str>, Vec<&'static str>) {
    match protocol {
        "HLS" => (vec!["h264", "hevc"], vec!["aac"]),
        "SRT" | "RIST" => (vec!["h264", "hevc"], vec!["aac", "opus"]),
        "WHIP" => (vec!["h264", "hevc", "av1"], vec!["opus"]),
        _ => (vec!["h264", "hevc", "av1"], vec!["aac"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_d_obs() {
        let c = Catalog::load(None);
        let common = c.names(false);
        assert_eq!(common.first().map(String::as_str), Some("Twitch"));
        assert!(common.iter().any(|n| n == "YouTube - RTMPS"));
        let all = c.names(true);
        assert!(all.len() > common.len());
        assert!(all.windows(2).all(|w| w[0].to_lowercase() <= w[1].to_lowercase()));
        // Ancien nom : le service actuel.
        assert_eq!(c.find("YouTube / YouTube Gaming").map(|(_, n)| n), Some("YouTube - RTMPS"));
        // Twitch sans cache : « Auto », serveurs du fichier, puis le
        // serveur personnalisé.
        let t = c.servers("Twitch");
        assert_eq!(t[0], ("Auto (Recommandé)".to_owned(), "auto".to_owned()));
        assert_eq!(t.last().unwrap().1, CUSTOM_SERVER);
        assert!(t.len() > 3);
        assert_eq!(c.protocol("YouTube - RTMPS"), "RTMPS");
        assert_eq!(c.protocol("Twitch"), "RTMP");
        assert_eq!(c.multitrack("Twitch").as_deref(), Some("Enhanced Broadcasting"));
        let r = c.recommended("Twitch", (1920, 1080), 60.0);
        assert_eq!((r.video_bitrate, r.audio_bitrate), (6000, 320));
        assert!(c.link("Twitch", "stream_key_link").unwrap().starts_with("https://"));
    }

    #[test]
    fn serveurs_twitch_du_cache() {
        let dir = std::env::temp_dir().join(format!("obs-rs-ingests-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("twitch_ingests.json"),
            r#"{"ingests":[{"name":"Paris","url_template":"rtmp://par/app/{stream_key}"},
                {"name":"old (deprecated)","url_template":"rtmp://x/app/{stream_key}"},
                {"name":"Berlin","url_template":"rtmp://ber/app/{stream_key}"}]}"#,
        )
        .unwrap();
        let c = Catalog::load(Some(&dir));
        let t = c.servers("Twitch");
        let names: Vec<&str> = t.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Auto (Recommandé)", "Paris", "Berlin", "Spécifier un serveur personnalisé..."]);
        assert_eq!(t[1].1, "rtmp://par/app");
        std::fs::remove_dir_all(&dir).ok();
    }
}
