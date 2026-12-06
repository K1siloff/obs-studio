//! Multistream, comme celui de Streamlabs Desktop : la diffusion part
//! aussi vers d'autres plateformes, avec les mêmes encodeurs (une seule
//! image encodée, envoyée à chacune). Chaque destination a sa connexion,
//! sa file, ses pertes et ses reconnexions : une plateforme qui tombe
//! n'arrête pas les autres.
//!
//! Rangé dans `multistream.json` du profil ; les clés y sont chiffrées
//! par DPAPI pour la session Windows (OBS garde la sienne en clair dans
//! `service.json`).

use crate::services::{CUSTOM_SERVER, Catalog};
use crate::streaming::{Target, common_server, target};
use base64::Engine as _;
use serde_json::{Value, json};
use std::path::Path;

pub const FILE: &str = "multistream.json";
/// Service « Personnalisé... » : adresse saisie.
pub const CUSTOM: &str = "";

/// Une plateforme de plus.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Destination {
    pub name: String,
    pub enabled: bool,
    /// Service de la liste d'OBS, ou [`CUSTOM`].
    pub service: String,
    /// Serveur choisi dans la liste du service, ou adresse saisie.
    pub server: String,
    pub key: String,
    /// Envoyée depuis le canevas vertical de la collection (sinon le
    /// programme principal).
    pub vertical: bool,
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// Destinations du profil (fichier absent ou illisible : aucune).
pub fn load(profile_dir: &Path) -> Vec<Destination> {
    let Ok(text) = std::fs::read_to_string(profile_dir.join(FILE)) else { return Vec::new() };
    let Ok(root) = serde_json::from_str::<Value>(&text) else { return Vec::new() };
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    root.get("destinations")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|d| Destination {
                    name: s(d, "name"),
                    enabled: d.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                    service: s(d, "service"),
                    server: s(d, "server"),
                    vertical: s(d, "canvas") == "vertical",
                    key: b64()
                        .decode(s(d, "key_dpapi"))
                        .ok()
                        .and_then(|c| obs_platform::system::unprotect(&c))
                        .and_then(|k| String::from_utf8(k).ok())
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Écrit les destinations (remplacement atomique).
pub fn save(profile_dir: &Path, list: &[Destination]) -> std::io::Result<()> {
    let path = profile_dir.join(FILE);
    if list.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let mut out = Vec::new();
    for d in list {
        let key = if d.key.is_empty() {
            String::new()
        } else {
            let c = obs_platform::system::protect(d.key.as_bytes())
                .ok_or_else(|| std::io::Error::other("chiffrement de la clé impossible"))?;
            b64().encode(c)
        };
        out.push(json!({
            "name": d.name, "enabled": d.enabled, "service": d.service, "server": d.server, "key_dpapi": key,
            "canvas": if d.vertical { "vertical" } else { "main" },
        }));
    }
    let text = serde_json::to_string_pretty(&json!({ "destinations": out })).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

/// `FindProtocol` d'une adresse saisie.
pub fn url_protocol(url: &str) -> &'static str {
    if url.starts_with("rtmps://") {
        "RTMPS"
    } else if url.starts_with("srt://") {
        "SRT"
    } else if url.starts_with("rist://") {
        "RIST"
    } else {
        "RTMP"
    }
}

/// Nom affiché d'une destination.
pub fn label(d: &Destination) -> String {
    if !d.name.trim().is_empty() {
        d.name.trim().to_owned()
    } else if d.service != CUSTOM {
        d.service.clone()
    } else {
        "Personnalisé".to_owned()
    }
}

/// Une destination prête : son nom et sa connexion (ou pourquoi elle ne
/// peut pas partir).
#[derive(Clone, Debug)]
pub struct Extra {
    pub name: String,
    pub target: Result<Target, String>,
    /// Depuis le canevas vertical.
    pub vertical: bool,
}

/// Connexions des destinations actives, résolues comme le service
/// principal (`rtmp_common_url` : serveur « auto » de Twitch…).
pub fn resolve(list: &[Destination], catalog: &Catalog, keyint_sec: i64) -> Vec<Extra> {
    list.iter()
        .filter(|d| d.enabled)
        .map(|d| {
            let name = label(d);
            let target = (|| {
                let (url, key, auth) = if d.service == CUSTOM {
                    (d.server.trim().to_owned(), d.key.clone(), None)
                } else {
                    let server = if d.server.is_empty() || d.server == CUSTOM_SERVER {
                        catalog.servers(&d.service).first().map(|(_, u)| u.clone()).unwrap_or_default()
                    } else {
                        d.server.clone()
                    };
                    common_server(catalog, &d.service, &server, &d.key)?
                };
                let protocol = if d.service == CUSTOM || url.starts_with("rtmps://") {
                    url_protocol(&url).to_owned()
                } else {
                    catalog.protocol(&d.service)
                };
                if protocol == "WHIP" {
                    return Err("WHIP n'accepte qu'une seule connexion : choisissez une autre adresse".to_owned());
                }
                target(&protocol, &url, &key, auth.as_ref().map(|(u, p)| (u.as_str(), p.as_str())), keyint_sec)
            })();
            Extra { name, target, vertical: d.vertical }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_et_cles_chiffrees() {
        let dir = std::env::temp_dir().join("obs-rs-multistream-essai");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(load(&dir).is_empty());
        let list = vec![
            Destination {
                name: "YouTube".into(),
                enabled: true,
                service: CUSTOM.into(),
                server: "rtmp://a.rtmp.youtube.com/live2".into(),
                key: "cle-secrete-123".into(),
                vertical: false,
            },
            Destination { name: String::new(), enabled: false, service: "Twitch".into(), ..Default::default() },
        ];
        save(&dir, &list).unwrap();
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!text.contains("cle-secrete-123"), "clé en clair");
        assert_eq!(load(&dir), list);
        save(&dir, &[]).unwrap();
        assert!(!dir.join(FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn connexions_resolues() {
        let catalog = Catalog::load(None);
        let list = vec![
            Destination {
                name: String::new(),
                enabled: true,
                service: CUSTOM.into(),
                server: "rtmps://live.exemple.net/app".into(),
                key: "k".into(),
                vertical: false,
            },
            Destination { name: "Coupée".into(), enabled: false, ..Default::default() },
            Destination { name: "Vide".into(), enabled: true, service: CUSTOM.into(), ..Default::default() },
        ];
        let r = resolve(&list, &catalog, 2);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].name, "Personnalisé");
        let t = r[0].target.as_ref().unwrap();
        assert_eq!((t.protocol.as_str(), t.format), ("RTMPS", "flv"));
        assert!(r[1].target.is_err());
    }
}
