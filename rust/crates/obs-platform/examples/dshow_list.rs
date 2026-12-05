//! Liste les périphériques DirectShow vus par `obs_platform::dshow`.
//! Avec un chemin en argument, écrit aussi `nom<TAB>chemin` de chaque
//! périphérique vidéo dans ce fichier (les chemins ne sont pas affichés).
fn main() {
    let out = std::env::args().nth(1);
    let mut lines = String::new();
    for d in obs_platform::dshow::video_devices() {
        println!("vidéo : {} ({} capacités)", d.name, d.caps.len());
        lines.push_str(&format!("{}\t{}\n", d.name, d.path));
    }
    for a in obs_platform::dshow::audio_devices() {
        println!("audio : {}", a.name);
    }
    if let Some(p) = out {
        std::fs::write(p, lines).expect("écriture");
    }
}
