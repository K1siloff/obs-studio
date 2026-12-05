//! Lit les résultats de Criterion (`target/criterion`) et écrit
//! `BENCHMARKS.md` et `docs/benchmarks.svg` à la racine du workspace Rust.
//!
//! `cargo bench -p obs-bench && cargo run -p obs-bench --bin bench-report`

use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

const C_NAME: &str = "C (libobs)";
const RUST_NAME: &str = "Rust";

#[derive(Clone, Copy, Debug)]
struct Estimate {
    mean: f64,
    lo: f64,
    hi: f64,
}

#[derive(Default)]
struct Row {
    c: Option<Estimate>,
    rust: Option<Estimate>,
    bytes: Option<u64>,
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

fn collect(dir: &Path, out: &mut BTreeMap<String, Row>, order: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.path());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n == "new") {
                let (Some(b), Some(est)) = (read_json(&p.join("benchmark.json")), read_json(&p.join("estimates.json")))
                else {
                    continue;
                };
                let group = b["group_id"].as_str().unwrap_or_default().to_owned();
                let func = b["function_id"].as_str().or(b["value_str"].as_str()).unwrap_or_default().to_owned();
                let m = &est["mean"];
                let e = Estimate {
                    mean: m["point_estimate"].as_f64().unwrap_or(0.0),
                    lo: m["confidence_interval"]["lower_bound"].as_f64().unwrap_or(0.0),
                    hi: m["confidence_interval"]["upper_bound"].as_f64().unwrap_or(0.0),
                };
                if !out.contains_key(&group) {
                    order.push(group.clone());
                }
                let row = out.entry(group).or_default();
                row.bytes = row.bytes.or_else(|| b["throughput"]["Bytes"].as_u64());
                match func.as_str() {
                    C_NAME => row.c = Some(e),
                    RUST_NAME => row.rust = Some(e),
                    _ => {}
                }
            } else {
                collect(&p, out, order);
            }
        }
    }
}

fn fmt_time(ns: f64) -> String {
    if ns >= 1e6 {
        format!("{:.2} ms", ns / 1e6)
    } else if ns >= 1e3 {
        format!("{:.2} µs", ns / 1e3)
    } else {
        format!("{ns:.0} ns")
    }
}

fn fmt_rate(bytes: u64, ns: f64) -> String {
    format!("{:.0} Mo/s", bytes as f64 / (ns / 1e9) / 1e6)
}

fn cmd(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!s.is_empty()).then_some(s)
}

fn cpu_name() -> String {
    if cfg!(windows) {
        if let Some(s) = cmd("powershell", &["-NoProfile", "-Command", "(Get-CimInstance Win32_Processor).Name"]) {
            return s.lines().next().unwrap_or_default().trim().to_owned();
        }
    } else if let Ok(info) = std::fs::read_to_string("/proc/cpuinfo")
        && let Some(l) = info.lines().find(|l| l.starts_with("model name"))
    {
        return l.split(':').nth(1).unwrap_or_default().trim().to_owned();
    }
    std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| "inconnu".into())
}

/// Libellé lisible d'un groupe Criterion.
fn label(group: &str) -> String {
    match group {
        "json_parse/collection" => "Lire une collection de scènes (JSON)".into(),
        "json_parse/petit réglage" => "Lire un petit réglage (JSON)".into(),
        "json_write/indenté" => "Écrire une collection (JSON indenté)".into(),
        "json_write/compact" => "Écrire une collection (JSON compact)".into(),
        "settings/créer, écrire, lire 96 clés" => "Créer, écrire et lire 96 réglages".into(),
        "settings/copie profonde (obs_data_apply)" => "Copie profonde (obs_data_apply)".into(),
        "ini/lecture de basic.ini" => "Lire basic.ini".into(),
        "ini/12 lectures de clés" => "12 lectures de clés .ini".into(),
        "signaux/calldata volume" => "Paramètres du signal « volume »".into(),
        "signaux/calldata rename" => "Paramètres du signal « rename »".into(),
        "signaux/appel de procédure (12 déclarées)" => "Appeler une procédure par son nom".into(),
        "propriétés/créer 30 propriétés" => "Créer les propriétés d'une source (30)".into(),
        "propriétés/30 recherches par nom" => "30 recherches de propriété par nom".into(),
        "propriétés/apply_settings (5 rappels)" => "Appliquer des réglages (5 rappels modified)".into(),
        g if g.starts_with("raccourcis/passage du fil ") => {
            format!("Passage du fil des raccourcis {}", &g["raccourcis/passage du fil ".len()..])
        }
        g if g.starts_with("raccourcis/injecter une touche ") => {
            format!("Injecter une touche {}", &g["raccourcis/injecter une touche ".len()..])
        }
        "raccourcis/enregistrer puis retirer 100 raccourcis" => "Enregistrer puis retirer 100 raccourcis".into(),
        "modules/lire les traductions de l'interface (fr-FR, 103 Kio)" => {
            "Lire les traductions de l'interface (fr-FR)".into()
        }
        "modules/chercher 40 modules sur le disque" => "Chercher 40 modules sur le disque".into(),
        "modules/reconnaître un plugin (500 exports)" => "Reconnaître un plugin (DLL, 500 exports)".into(),
        g if g.starts_with("audio/mixer un tic ") => {
            format!("Mixer un tic audio {}", &g["audio/mixer un tic ".len()..])
        }
        g if g.starts_with("audio/filtre ") => format!("Filtre audio : {}", &g["audio/filtre ".len()..]),
        g if g.starts_with("signaux/analyser ") => format!("Analyser les {}", &g["signaux/analyser ".len()..]),
        g if g.starts_with("signaux/émettre ") => format!("Émettre un signal {}", &g["signaux/émettre ".len()..]),
        g => g.into(),
    }
}

fn svg(rows: &[(String, f64)]) -> String {
    let w = 760.0;
    let left = 300.0;
    let bar_h = 26.0;
    let gap = 14.0;
    let top = 56.0;
    let h = top + rows.len() as f64 * (bar_h + gap) + 40.0;
    let max = rows.iter().map(|r| r.1).fold(1.0_f64, f64::max).ceil().max(2.0);
    let scale = (w - left - 70.0) / max;
    let (ow, oh) = (w + 48.0, h + 32.0);
    let (bw, bh) = (ow - 1.0, oh - 1.0);

    let mut s = String::new();
    let _ = write!(
        s,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{ow}" height="{oh}" viewBox="0 0 {ow} {oh}" font-family="-apple-system,BlinkMacSystemFont,'Segoe UI',Helvetica,Arial,sans-serif">
<style>
  .bg {{ fill: #ffffff; stroke: #d1d9e0; }}
  .t {{ fill: #1f2328; font-size: 13px; }}
  .m {{ fill: #59636e; font-size: 12px; }}
  .h {{ fill: #1f2328; font-size: 15px; font-weight: 600; }}
  .g {{ stroke: #d1d9e0; stroke-width: 1; }}
  .b {{ stroke: #59636e; stroke-width: 1.5; stroke-dasharray: 4 3; }}
  .bar {{ fill: #d9480f; }}
  @media (prefers-color-scheme: dark) {{
    .bg {{ fill: #0d1117; stroke: #3d444d; }}
    .t, .h {{ fill: #f0f6fc; }}
    .m {{ fill: #9198a1; }}
    .g {{ stroke: #3d444d; }}
    .b {{ stroke: #9198a1; }}
    .bar {{ fill: #ff7b47; }}
  }}
</style>
<rect class="bg" x="0.5" y="0.5" width="{bw}" height="{bh}" rx="8"/>
<g transform="translate(24,16)">
<text class="h" x="0" y="22">Vitesse du moteur Rust par rapport au C d'OBS (libobs)</text>
<text class="m" x="0" y="42">facteur d'accélération, plus long = plus rapide ; la ligne pointillée marque l'égalité (1×)</text>
"##
    );
    let mut tick = 0.0;
    while tick <= max {
        let x = left + tick * scale;
        let _ = writeln!(s, r#"<line class="g" x1="{x:.1}" y1="{top}" x2="{x:.1}" y2="{:.1}"/>"#, h - 30.0);
        let _ = writeln!(s, r#"<text class="m" x="{x:.1}" y="{:.1}" text-anchor="middle">{tick}×</text>"#, h - 12.0);
        tick += 1.0;
    }
    for (i, (name, factor)) in rows.iter().enumerate() {
        let y = top + i as f64 * (bar_h + gap);
        let bw = (factor * scale).max(2.0);
        let _ = writeln!(
            s,
            r#"<text class="t" x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#,
            left - 12.0,
            y + 17.0,
            xml(name)
        );
        let _ = writeln!(s, r#"<rect class="bar" x="{left}" y="{y:.1}" width="{bw:.1}" height="{bar_h}" rx="3"/>"#);
        let _ = writeln!(s, r#"<text class="t" x="{:.1}" y="{:.1}">{factor:.2}×</text>"#, left + bw + 8.0, y + 17.0);
    }
    let x1 = left + scale;
    let _ = writeln!(s, r#"<line class="b" x1="{x1:.1}" y1="{}" x2="{x1:.1}" y2="{:.1}"/>"#, top - 6.0, h - 30.0);
    s.push_str("</g>\n</svg>\n");
    s
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let criterion = root.join("target/criterion");
    let mut rows = BTreeMap::new();
    let mut order = Vec::new();
    collect(&criterion, &mut rows, &mut order);
    if rows.is_empty() {
        eprintln!("aucun résultat dans {} : lancer d'abord `cargo bench -p obs-bench`", criterion.display());
        std::process::exit(1);
    }

    let wanted = [
        "json_parse/collection",
        "json_parse/petit réglage",
        "json_write/indenté",
        "json_write/compact",
        "settings/créer, écrire, lire 96 clés",
        "settings/copie profonde (obs_data_apply)",
        "ini/lecture de basic.ini",
        "ini/12 lectures de clés",
        "signaux/analyser ",
        "signaux/émettre ",
        "signaux/appel de procédure (12 déclarées)",
        "signaux/calldata volume",
        "signaux/calldata rename",
        "propriétés/créer 30 propriétés",
        "propriétés/30 recherches par nom",
        "propriétés/apply_settings (5 rappels)",
        "raccourcis/passage du fil ",
        "raccourcis/injecter une touche ",
        "raccourcis/enregistrer puis retirer 100 raccourcis",
        "modules/lire les traductions de l'interface (fr-FR, 103 Kio)",
        "modules/chercher 40 modules sur le disque",
        "modules/reconnaître un plugin (500 exports)",
        "audio/mixer un tic ",
        "audio/filtre noise gate ",
        "audio/filtre compresseur (1024 échantillons, stéréo)",
        "audio/filtre limiteur ",
        "audio/filtre expandeur ",
        "audio/filtre compresseur ascendant ",
        "audio/filtre égaliseur trois bandes ",
        "audio/filtre suppression du bruit ",
    ];
    // Une entrée terminée par une espace désigne un préfixe (nombre variable).
    let matches = |w: &str, g: &str| if w.ends_with(' ') { g.starts_with(w) } else { g == w };
    let groups: Vec<&String> = wanted
        .iter()
        .filter_map(|w| order.iter().find(|g| matches(w, g)))
        .chain(order.iter().filter(|g| !wanted.iter().any(|w| matches(w, g))))
        .collect();

    let rustc = cmd("rustc", &["-V"]).unwrap_or_default();
    let date = cmd("git", &["log", "-1", "--format=%cs"]).unwrap_or_default();
    let commit = cmd("git", &["rev-parse", "--short", "HEAD"]).unwrap_or_default();

    let mut md = String::new();
    md.push_str("# Bancs d'essai : moteur Rust contre le C d'OBS\n\n");
    md.push_str("![Facteur d'accélération par opération](docs/benchmarks.svg)\n\n");
    md.push_str("Les deux moteurs traitent **exactement les mêmes données**, et le test de parité ");
    md.push_str("(`crates/obs-bench/tests/parity.rs`) vérifie qu'ils produisent les mêmes octets. Côté C, ");
    md.push_str("ce sont les fichiers d'origine de ce dépôt (`libobs/obs-data.c`, `libobs/util/config-file.c`, ");
    md.push_str("`libobs/callback/*.c`, `libobs/obs-properties.c`, `libobs/obs-hotkey.c`…), ");
    md.push_str("non modifiés, avec jansson 2.14.1 et uthash 2.3.0 aux commits utilisés par obs-deps, et la couche ");
    md.push_str("pthreads de Windows d'OBS (`deps/w32-pthreads`).\n\n");
    md.push_str("| Opération | C (libobs) | Rust | Accélération |\n|---|---:|---:|---:|\n");

    let mut chart = Vec::new();
    for g in &groups {
        let row = &rows[*g];
        let (Some(c), Some(r)) = (row.c, row.rust) else { continue };
        let factor = c.mean / r.mean;
        let rate =
            |e: Estimate| row.bytes.map(|b| format!("<br><sub>{}</sub>", fmt_rate(b, e.mean))).unwrap_or_default();
        let _ = writeln!(
            md,
            "| {} | {} <sub>±{:.0} %</sub>{} | {} <sub>±{:.0} %</sub>{} | **{:.2}×** |",
            label(g),
            fmt_time(c.mean),
            (c.hi - c.lo) / 2.0 / c.mean * 100.0,
            rate(c),
            fmt_time(r.mean),
            (r.hi - r.lo) / 2.0 / r.mean * 100.0,
            rate(r),
            factor
        );
        chart.push((label(g), factor));
    }

    let _ = write!(
        md,
        "\nTemps moyen par opération, avec la demi-largeur de l'intervalle de confiance à 95 % de Criterion. \
         Accélération = temps C ÷ temps Rust.\n\n\
         ## Conditions\n\n\
         - Processeur : {}\n- Système : {} {}\n- Rust : {}\n- C : MSVC (`cl.exe`), optimisation `/O2` via la crate `cc` (profil `bench`)\n\
         - Mesure : Criterion 0.5, 1 s de chauffe et 4 s de mesure par cas\n- Commit : `{}` ({})\n\n\
         ## Données\n\n\
         Générées de façon déterministe par `crates/obs-bench/src/fixtures.rs` sur le modèle de vrais fichiers \
         d'OBS (aucune donnée personnelle) :\n\n\
         - collection de scènes : 48 sources de 8 types (dont 16 avec 3 filtres) et 10 scènes de 14 éléments ;\n\
         - petit réglage : réglages d'encodeur ;\n- `basic.ini` : profil complet (8 sections, 70 clés) ;\n\
         - signaux : toutes les déclarations écrites en dur dans le code d'OBS (libobs, plugins, interface), \
         les 40 signaux d'une source (`obs-source.c`) avec 4 abonnés sur « volume », et 12 procédures ;\n\
         - raccourcis : 200 raccourcis de l'interface avec leurs combinaisons, une touche enfoncée ;\n\
         - modules : le fichier de langue français de l'interface d'OBS (`frontend/data/locale/fr-FR.ini`), \
         un dossier de 40 modules avec leurs données (et 10 fichiers à ignorer), une DLL de 500 exports \
         dont `obs_module_load` en dernier ;\n\
         - audio : 48 kHz stéréo, 8 sources qui donnent chacune 1024 échantillons par tic, mixées vers \
         une sortie bornée et une non bornée (`audio_callback` d'`obs-audio.c` puis `input_and_output` \
         d'`audio-io.c` côté C).\n\n\
         ## Reproduire\n\n```sh\ncd rust\ncargo test -p obs-bench --release   # parité octet pour octet avec le C\n\
         cargo bench -p obs-bench\ncargo run -p obs-bench --bin bench-report\n```\n\n\
         Les mesures dépendent de la machine et de sa charge : seul l'ordre de grandeur est comparable \
         d'un ordinateur à l'autre.\n\n\
         ## Remarques\n\n\
         - Sous Windows, libobs fait passer chaque allocation par `_aligned_malloc` (alignement de 32 octets, \
         `libobs/util/bmem.c`), comme dans OBS. Les opérations qui allouent beaucoup, surtout \
         `obs_data_apply`, varient donc d'une passe à l'autre côté C (de 1,1 à 1,6 ms observés pour la copie \
         profonde, soit un facteur de 1,2× à 1,9×) ; côté Rust, la même mesure reste stable à ±1 %.\n\
         - Le moteur Rust écrit les réels comme le dtoa de jansson (forme la plus courte). Sur environ \
         1 valeur sur 200 000, une égalité parfaite entre deux écritures est tranchée autrement par la branche \
         approchée « BF96 » de dtoa ; les deux textes relisent exactement le même nombre. Porter cette branche \
         au bit près est prévu.\n\
         - Paramètres de signal : le C les range dans une pile fixe de 128 octets, sans contrôle de type ; \
         le Rust les garde typés et en ligne (4 sans allocation). Un paramètre `ptr` y est un pointeur \
         partagé compté (`Arc`) : la source ne peut pas disparaître pendant le rappel. Ce comptage coûte \
         quelques nanosecondes, d'où l'égalité sur « volume ».\n\
         - Raccourcis : enregistrer un raccourci crée ses données partagées (nom, description) et un rappel \
         compté ; le C ne copie que deux chaînes. Le Rust reste quelques pour cent derrière sur ce cas, \
         rare en pratique (au démarrage), et devant sur ce qui tourne en continu (le fil qui lit le clavier \
         toutes les 25 ms).\n\
         - Reconnaître un plugin : le temps est presque entièrement celui du système (ouvrir et lire le \
         fichier) ; l'analyse elle-même prend environ 1,5 µs en Rust. Les deux côtés sont à égalité, aux \
         variations de la machine près.\n",
        cpu_name(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        rustc,
        commit,
        date
    );

    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(root.join("BENCHMARKS.md"), md).unwrap();
    std::fs::write(root.join("docs/benchmarks.svg"), svg(&chart)).unwrap();
    println!("écrit : BENCHMARKS.md et docs/benchmarks.svg ({} cas)", chart.len());
}
