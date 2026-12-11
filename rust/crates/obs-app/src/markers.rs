//! Repères posés pendant un enregistrement, comme les « recording markers »
//! de Streamlabs et les chapitres des MP4 hybrides d'OBS : un raccourci ou
//! le bouton du dock Commandes marque l'instant. À la fermeture de la vidéo,
//! les repères sont écrits à côté d'elle (`<vidéo>.reperes.csv`) et, pour un
//! MP4 ou un MOV hybride, dans la vidéo elle-même, en chapitres. La page
//! Enregistrements les montre et les exporte (YouTube, DaVinci Resolve).

use crate::App;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Un repère : sa place dans la vidéo, en secondes, et son nom.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mark {
    pub at: f64,
    pub name: String,
}

/// Fichier des repères d'une vidéo.
pub(crate) fn sidecar(video: &Path) -> PathBuf {
    video.with_extension("reperes.csv")
}

/// `1:02:03` ou `2:03`.
pub(crate) fn clock(secs: f64) -> String {
    let t = secs.max(0.0) as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}

fn csv(marks: &[Mark]) -> String {
    let mut out = String::from("temps,secondes,nom\r\n");
    for m in marks {
        out.push_str(&format!("{},{:.3},\"{}\"\r\n", clock(m.at), m.at, m.name.replace('"', "\"\"")));
    }
    out
}

fn parse(text: &str) -> Vec<Mark> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let mut it = l.splitn(3, ',');
            it.next()?;
            let at = it.next()?.trim().parse().ok()?;
            let name = it.next()?.trim();
            let name = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')).unwrap_or(name);
            Some(Mark { at, name: name.replace("\"\"", "\"") })
        })
        .collect()
}

/// Repères écrits à côté de la vidéo.
pub(crate) fn write(video: &Path, marks: &[Mark]) -> std::io::Result<()> {
    // La marque d'ordre des octets : Excel lit alors les accents.
    std::fs::write(sidecar(video), format!("\u{feff}{}", csv(marks)))
}

/// Repères d'une vidéo, dans l'ordre (aucun si elle n'en a pas).
pub(crate) fn read(video: &Path) -> Vec<Mark> {
    let mut v = std::fs::read_to_string(sidecar(video)).map(|t| parse(&t)).unwrap_or_default();
    v.sort_by(|a, b| a.at.total_cmp(&b.at));
    v
}

/// Chapitres du MP4 : début en millisecondes et titre. Comme OBS
/// (`mp4_mux_add_chapter`), un chapitre « Démarrer » ouvre la vidéo quand le
/// premier repère n'est pas au début.
pub(crate) fn chapters(marks: &[Mark]) -> Vec<(i64, String)> {
    let mut v: Vec<(i64, String)> = marks.iter().map(|m| ((m.at * 1000.0).round() as i64, m.name.clone())).collect();
    if v.first().is_some_and(|(t, _)| *t > 0) {
        v.insert(0, (0, "Démarrer".into()));
    }
    v
}

/// Texte des chapitres pour la description d'une vidéo YouTube (qui veut un
/// premier chapitre à 0:00).
pub(crate) fn youtube(marks: &[Mark]) -> String {
    let mut v: Vec<String> = marks.iter().map(|m| format!("{} {}", clock(m.at), m.name)).collect();
    if marks.first().is_some_and(|m| m.at >= 1.0) {
        v.insert(0, "0:00 Début".into());
    }
    v.join("\n")
}

/// Liste de marqueurs (EDL) que DaVinci Resolve importe sur une timeline.
pub(crate) fn edl(marks: &[Mark], fps: f64, title: &str) -> String {
    let rate = (fps.round() as u64).max(1);
    let code = |frames: u64| {
        let s = frames / rate;
        // Une timeline de Resolve commence à 01:00:00:00.
        format!("{:02}:{:02}:{:02}:{:02}", s / 3600 + 1, (s / 60) % 60, s % 60, frames % rate)
    };
    let mut out = format!("TITLE: {title}\r\nFCM: NON-DROP FRAME\r\n\r\n");
    for (i, m) in marks.iter().enumerate() {
        let f = (m.at * fps).round() as u64;
        let (a, b) = (code(f), code(f + 1));
        let name = m.name.replace('|', "/");
        out.push_str(&format!(
            "{:03}  001      V     C        {a} {b} {a} {b}\r\n |C:ResolveColorBlue |M:{name} |D:1\r\n\r\n",
            i + 1
        ));
    }
    out
}

/// Les quatre repères nommés, réglés dans la page Enregistrements.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Markers {
    pub names: [String; 4],
    #[serde(skip)]
    persist: bool,
}

impl Default for Markers {
    fn default() -> Self {
        Self { names: ["Moment fort", "Drôle", "À couper", "Nouvelle partie"].map(str::to_owned), persist: false }
    }
}

impl Markers {
    fn path() -> Option<PathBuf> {
        Some(crate::journal::data_dir()?.join("reperes.json"))
    }

    /// `persist` : noms lus et enregistrés (pas dans les essais).
    pub fn new(persist: bool) -> Self {
        let mut m: Self = persist
            .then(|| std::fs::read_to_string(Self::path()?).ok())
            .flatten()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        m.persist = persist;
        m
    }

    /// Nom d'un des quatre repères.
    pub fn name(&self, i: usize) -> String {
        match self.names.get(i).map(|n| n.trim()) {
            Some(n) if !n.is_empty() => n.to_owned(),
            _ => format!("Repère {}", i + 1),
        }
    }

    pub fn save(&self) {
        let Some(p) = Self::path().filter(|_| self.persist) else { return };
        let text = serde_json::to_string_pretty(self).unwrap_or_default();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = std::fs::write(p, text) {
            log::warn!("reperes.json: {e}");
        }
    }
}

impl App {
    /// `obs_frontend_recording_add_chapter` : faux hors d'un
    /// enregistrement, ou pendant sa pause.
    pub(crate) fn add_marker(&mut self, name: Option<&str>) -> bool {
        let Some(r) = self.rec_ui.rec.as_ref().filter(|r| !r.is_paused()) else { return false };
        let at = clock(r.elapsed().as_secs_f64());
        r.chapter(name);
        self.notify(match name {
            Some(n) => format!("Repère « {n} » ajouté à {at}"),
            None => format!("Repère ajouté à {at}"),
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks() -> Vec<Mark> {
        vec![Mark { at: 12.5, name: "But de \"Zed\", enfin".into() }, Mark { at: 3723.0, name: "Fin".into() }]
    }

    #[test]
    fn fichier_aller_retour() {
        assert_eq!(parse(&csv(&marks())), marks());
        assert_eq!(sidecar(Path::new("d/2026-12-11 a.mkv")), Path::new("d/2026-12-11 a.reperes.csv"));
    }

    #[test]
    fn exports() {
        assert_eq!(youtube(&marks()), "0:00 Début\n0:12 But de \"Zed\", enfin\n1:02:03 Fin");
        let c = chapters(&marks());
        assert_eq!(c[0], (0, "Démarrer".to_owned()));
        assert_eq!(c[1].0, 12_500);
        let e = edl(&marks(), 30.0, "essai");
        assert!(e.contains("001  001      V     C        01:00:12:15 01:00:12:16 01:00:12:15 01:00:12:16"), "{e}");
        assert!(e.contains("02:02:03:00"), "{e}");
    }
}
