//! Thèmes d'overlays prêts à l'emploi, comme ceux de Streamlabs : un thème
//! ajoute quatre scènes habillées (Démarrage, En direct, Pause, Fin). Le
//! fond animé et l'habillage (cadre de la caméra, plaque du pseudo, pastille
//! « En direct ») sont des pages du serveur local des overlays
//! (`/theme/<thème>/<scène>`) ; les widgets (alertes, objectif, chat,
//! générique) sont posés à leur place. Tout est ajouté en une seule étape
//! d'annulation.

use crate::App;
use crate::overlay_widgets::PAGES;
use crate::theme::*;
use eframe::egui::{self, Color32, RichText};
use obs_data::Vec2;

/// Un thème : ses couleurs et son effet de fond.
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    pub bg: &'static str,
    /// Couleur principale (mise en valeur) et seconde couleur.
    pub c1: &'static str,
    pub c2: &'static str,
    pub text: &'static str,
    /// `lueurs`, `etoiles`, `braises` ou `aucun`.
    pub effect: &'static str,
}

pub const THEMES: [Theme; 4] = [
    Theme {
        id: "neon",
        name: "Néon",
        desc: "Violet et cyan, lueurs qui dérivent, titres lumineux.",
        bg: "#0b0618",
        c1: "#a855f7",
        c2: "#22d3ee",
        text: "#ffffff",
        effect: "lueurs",
    },
    Theme {
        id: "minuit",
        name: "Minuit",
        desc: "Bleu nuit, ciel étoilé qui scintille, touches roses.",
        bg: "#050b1f",
        c1: "#60a5fa",
        c2: "#f472b6",
        text: "#f8fafc",
        effect: "etoiles",
    },
    Theme {
        id: "braise",
        name: "Braise",
        desc: "Orange et or sur fond sombre, étincelles qui montent.",
        bg: "#140703",
        c1: "#f97316",
        c2: "#facc15",
        text: "#fff7ed",
        effect: "braises",
    },
    Theme {
        id: "sobre",
        name: "Sobre",
        desc: "Gris anthracite, lignes nettes, aucun effet.",
        bg: "#14161b",
        c1: "#e5e7eb",
        c2: "#9ca3af",
        text: "#ffffff",
        effect: "aucun",
    },
];

/// Les scènes d'un thème : chemin de la page, nom.
pub const SCENES: [(&str, &str); 4] =
    [("demarrage", "Démarrage"), ("direct", "En direct"), ("pause", "Pause"), ("fin", "Fin")];

/// Ce que contient une scène, en pixels d'un canevas 1920 × 1080 : la page
/// du thème (`None`) ou un widget, et sa position.
fn layout(kind: &str) -> Vec<(Option<&'static str>, f32, f32)> {
    match kind {
        "demarrage" | "pause" => vec![(None, 0.0, 0.0), (Some("chat"), 1460.0, 400.0)],
        "direct" => vec![(None, 0.0, 0.0), (Some("alertes"), 560.0, 60.0), (Some("objectif"), 1240.0, 40.0)],
        "fin" => vec![(None, 0.0, 0.0), (Some("credits"), 560.0, 260.0)],
        _ => Vec::new(),
    }
}

/// Texte pour une adresse (`%XX` hors lettres, chiffres et `-_.~`).
pub(crate) fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Paramètres de la page : pseudo affiché, minutes du compte à rebours.
pub fn query(name: &str, minutes: u32) -> String {
    format!("?nom={}&min={minutes}", encode(name.trim()))
}

const PAGE: &str = r#"<!DOCTYPE html><html lang="fr"><head><meta charset="utf-8"><style>
:root { --bg: BG; --c1: C1; --c2: C2; --text: TEXT; }
html, body { margin: 0; width: 100%; height: 100%; overflow: hidden; background: transparent;
  font-family: "Segoe UI", system-ui, sans-serif; color: var(--text); }
#fond { position: absolute; inset: 0; background: var(--bg); overflow: hidden; }
.lueur { position: absolute; width: 60vw; height: 60vw; border-radius: 50%; filter: blur(110px); opacity: .5;
  animation: derive 20s ease-in-out infinite alternate; }
.l1 { background: var(--c1); left: -18vw; top: -26vw; }
.l2 { background: var(--c2); right: -22vw; bottom: -30vw; animation-delay: -10s; opacity: .38; }
@keyframes derive { to { transform: translate(14vw, 9vw) scale(1.18); } }
#fx { position: absolute; inset: 0; width: 100%; height: 100%; }
#centre { position: absolute; left: 0; right: 0; top: 50%; transform: translateY(-55%); text-align: center; }
body.fin #centre { top: 7%; transform: none; }
#titre { font-size: 104px; font-weight: 900; line-height: 1.05; margin: 0 8%;
  text-shadow: 0 0 28px var(--c1), 0 0 4px rgba(0,0,0,.6); animation: entre 1s cubic-bezier(.2,.8,.2,1) both; }
body.fin #titre { font-size: 64px; }
#trait { height: 6px; width: 380px; margin: 30px auto 0; border-radius: 3px;
  background: linear-gradient(90deg, var(--c1), var(--c2)); animation: trait 1.2s .3s cubic-bezier(.2,.8,.2,1) both; }
#sous { font-size: 42px; font-weight: 700; margin-top: 26px; color: var(--c2); font-variant-numeric: tabular-nums;
  animation: entre 1s .5s cubic-bezier(.2,.8,.2,1) both; }
#nom { position: absolute; left: 0; right: 0; bottom: 70px; text-align: center; font-size: 34px; font-weight: 800;
  letter-spacing: .3em; text-transform: uppercase; opacity: .85; }
@keyframes entre { from { opacity: 0; transform: translateY(30px); } }
@keyframes trait { from { width: 0; } }
/* En direct : habillage transparent. */
#cadre { position: absolute; left: 40px; top: 690px; width: 560px; height: 315px; border-radius: 20px; }
#cadre::before { content: ""; position: absolute; inset: 0; border-radius: 20px; padding: 7px;
  background: linear-gradient(135deg, var(--c1), var(--c2));
  -webkit-mask: linear-gradient(#000 0 0) content-box, linear-gradient(#000 0 0); -webkit-mask-composite: xor; }
#cadre::after { content: ""; position: absolute; inset: -10px; border-radius: 26px; box-shadow: 0 0 34px var(--c1);
  opacity: .55; -webkit-mask: linear-gradient(#000 0 0) content-box, linear-gradient(#000 0 0);
  -webkit-mask-composite: xor; padding: 10px; }
#plaque { position: absolute; left: 70px; top: 982px; padding: 8px 22px; border-radius: 10px; font-size: 28px;
  font-weight: 800; letter-spacing: .12em; text-transform: uppercase; color: #fff;
  background: linear-gradient(90deg, var(--c1), var(--c2)); box-shadow: 0 6px 20px rgba(0,0,0,.45); }
#plaque:empty { display: none; }
#live { position: absolute; left: 40px; top: 40px; display: flex; align-items: center; gap: 12px; padding: 10px 20px;
  border-radius: 999px; background: rgba(0,0,0,.6); font-size: 24px; font-weight: 800; letter-spacing: .14em; color: #fff; }
#live i { width: 14px; height: 14px; border-radius: 50%; background: #ef4444; box-shadow: 0 0 12px #ef4444;
  animation: pouls 1.6s ease-in-out infinite; }
@keyframes pouls { 50% { opacity: .35; transform: scale(.8); } }
/* Sans effet : lignes nettes, ni lueur ni dégradé. */
[data-effet=aucun] .lueur, [data-effet=aucun] #fx { display: none; }
[data-effet=aucun] #titre { font-size: 88px; font-weight: 700; text-shadow: none; }
[data-effet=aucun] #trait { height: 3px; width: 220px; border-radius: 0; background: var(--c1); }
[data-effet=aucun] #sous { font-size: 36px; font-weight: 400; }
[data-effet=aucun] #nom { letter-spacing: .12em; font-weight: 600; }
[data-effet=aucun] #cadre, [data-effet=aucun] #cadre::before { border-radius: 4px; }
[data-effet=aucun] #cadre::before { padding: 4px; background: var(--c1); }
[data-effet=aucun] #cadre::after { display: none; }
[data-effet=aucun] #plaque { left: 40px; border-radius: 0; padding: 8px 18px; font-weight: 600; letter-spacing: .04em;
  background: var(--bg); border-left: 5px solid var(--c1); box-shadow: none; }
[data-effet=aucun] #live { border-radius: 4px; font-size: 20px; background: var(--bg); }
[data-effet=aucun] #live i { box-shadow: none; }
</style></head><body class="KIND" data-effet="EFFECT">
BODY
<script>
const q = new URLSearchParams(location.search), kind = 'KIND', effect = 'EFFECT';
const nom = q.get('nom') || '';
for (const id of ['nom', 'plaque']) { const e = document.getElementById(id); if (e) e.textContent = nom; }
const sous = document.getElementById('sous');
// Compte à rebours du démarrage, relancé quand la scène passe à l'antenne.
let fin = 0;
function lancer() { const m = parseFloat(q.get('min') || '0'); fin = m > 0 ? Date.now() + m * 60000 : 0; }
function tic() {
  if (kind === 'demarrage' && sous) {
    if (!fin) sous.textContent = 'Installez-vous, on arrive';
    else {
      const r = Math.max(0, Math.ceil((fin - Date.now()) / 1000));
      sous.textContent = r > 0 ? 'Début dans ' + String(Math.floor(r / 60)).padStart(2, '0') + ':' +
        String(r % 60).padStart(2, '0') : "C'est parti !";
    }
  }
}
lancer(); tic(); setInterval(tic, 250);
window.addEventListener('obsSourceActiveChanged', e => { if (e.detail.active) { lancer(); tic(); } });
// Effet de fond.
const cv = document.getElementById('fx');
if (cv && effect !== 'lueurs' && effect !== 'aucun') {
  const g = cv.getContext('2d'); let W, H, parts = [];
  const c1 = getComputedStyle(document.documentElement).getPropertyValue('--c1').trim();
  const c2 = getComputedStyle(document.documentElement).getPropertyValue('--c2').trim();
  function taille() { W = cv.width = innerWidth; H = cv.height = innerHeight; }
  taille(); addEventListener('resize', taille);
  function neuf(debut) {
    return effect === 'etoiles'
      ? { x: Math.random() * W, y: Math.random() * H, r: Math.random() * 1.8 + .4, p: Math.random() * 6.28,
          v: Math.random() * 1.5 + .5, c: Math.random() < .15 ? c2 : '#ffffff' }
      : { x: Math.random() * W, y: debut ? Math.random() * H : H + 10, r: Math.random() * 2.6 + 1,
          vy: Math.random() * 60 + 30, vx: (Math.random() - .5) * 20, vie: Math.random() * 5 + 4, age: 0,
          c: Math.random() < .5 ? c1 : c2 };
  }
  for (let i = 0; i < (effect === 'etoiles' ? 220 : 90); i++) parts.push(neuf(true));
  let t0 = performance.now();
  function pas(t) {
    const dt = Math.min(.05, (t - t0) / 1000); t0 = t;
    g.clearRect(0, 0, W, H);
    for (let i = 0; i < parts.length; i++) {
      const s = parts[i];
      if (effect === 'etoiles') {
        s.p += dt * s.v; s.x -= dt * 6; if (s.x < -4) s.x = W + 4;
        g.globalAlpha = .35 + .65 * (Math.sin(s.p) * .5 + .5);
      } else {
        s.age += dt; s.y -= s.vy * dt; s.x += s.vx * dt + Math.sin(s.age * 2) * .3;
        if (s.age > s.vie || s.y < -10) { parts[i] = neuf(false); continue; }
        g.globalAlpha = Math.max(0, 1 - s.age / s.vie);
        g.shadowColor = s.c; g.shadowBlur = 12;
      }
      g.fillStyle = s.c; g.beginPath(); g.arc(s.x, s.y, s.r, 0, 6.283); g.fill();
    }
    g.globalAlpha = 1; g.shadowBlur = 0;
    requestAnimationFrame(pas);
  }
  requestAnimationFrame(pas);
}
</script></body></html>"#;

/// La page d'un thème (`theme/<thème>/<scène>`), `None` sinon.
pub fn html(path: &str) -> Option<String> {
    let mut it = path.strip_prefix("theme/")?.split('/');
    let (id, kind) = (it.next()?, it.next()?);
    let t = THEMES.iter().find(|t| t.id == id)?;
    let fond =
        r#"<div id="fond"><div class="lueur l1"></div><div class="lueur l2"></div><canvas id="fx"></canvas></div>"#;
    let body = match kind {
        "demarrage" => format!(
            r#"{fond}<div id="centre"><div id="titre">Le stream commence bientôt</div><div id="trait"></div><div id="sous"></div></div><div id="nom"></div>"#
        ),
        "pause" => format!(
            r#"{fond}<div id="centre"><div id="titre">Je reviens vite</div><div id="trait"></div><div id="sous">Restez dans le coin</div></div><div id="nom"></div>"#
        ),
        "fin" => format!(
            r#"{fond}<div id="centre"><div id="titre">Fin du direct</div><div id="trait"></div></div><div id="nom"></div>"#
        ),
        "direct" => r#"<div id="live"><i></i>EN DIRECT</div><div id="cadre"></div><div id="plaque"></div>"#.to_owned(),
        _ => return None,
    };
    Some(
        PAGE.replace("BG", t.bg)
            .replace("C1", t.c1)
            .replace("C2", t.c2)
            .replace("TEXT", t.text)
            .replace("KIND", kind)
            .replace("EFFECT", t.effect)
            .replace("BODY", &body),
    )
}

pub(crate) fn color(hex: &str) -> Color32 {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Ce que l'onglet « Thèmes » garde entre deux images.
pub(crate) struct ThemeForm {
    pub name: String,
    pub minutes: u32,
    /// Couleurs des alertes et des widgets prises au thème.
    pub colors: bool,
}

impl Default for ThemeForm {
    fn default() -> Self {
        Self { name: String::new(), minutes: 5, colors: true }
    }
}

/// L'onglet « Thèmes » ; renvoie le thème à appliquer.
pub(crate) fn themes_tab(ui: &mut egui::Ui, f: &mut ThemeForm, running: bool, editable: bool) -> Option<usize> {
    ui.label(
        RichText::new(
            "Un thème ajoute quatre scènes habillées à la collection : Démarrage (compte à rebours et chat), \
             En direct (cadre de la caméra, plaque du pseudo, alertes et objectif), Pause (et chat), Fin \
             (générique). Mettez ensuite votre caméra dans le cadre et votre jeu sous l'habillage. Un seul \
             « Annuler » retire tout.",
        )
        .small()
        .color(ICON()),
    );
    ui.add_space(8.0);
    egui::Grid::new("theme-form").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label("Pseudo affiché");
        let r = ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(260.0).hint_text("votre pseudo"));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Pseudo affiché"));
        ui.end_row();
        ui.label("Compte à rebours");
        ui.horizontal(|ui| {
            let r = ui.add(egui::DragValue::new(&mut f.minutes).range(0..=120).suffix(" min"));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Compte à rebours"));
            ui.label(RichText::new("0 : pas de compte à rebours").small().color(ICON()));
        });
        ui.end_row();
    });
    ui.checkbox(&mut f.colors, "Donner les couleurs du thème aux alertes et aux widgets");
    ui.add_space(8.0);
    let mut pick = None;
    for (i, t) in THEMES.iter().enumerate() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(160.0, 90.0), egui::Sense::hover());
                let p = ui.painter_at(rect);
                p.rect_filled(rect, 6.0, color(t.bg));
                p.circle_filled(rect.left_top() + egui::vec2(38.0, 30.0), 34.0, color(t.c1).gamma_multiply(0.55));
                p.circle_filled(rect.right_bottom() - egui::vec2(36.0, 26.0), 30.0, color(t.c2).gamma_multiply(0.45));
                p.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Bientôt",
                    egui::FontId::proportional(22.0),
                    color(t.text),
                );
                p.line_segment(
                    [rect.center() + egui::vec2(-36.0, 18.0), rect.center() + egui::vec2(36.0, 18.0)],
                    egui::Stroke::new(3.0, color(t.c2)),
                );
                ui.vertical(|ui| {
                    ui.label(RichText::new(t.name).font(medium(15.0)).color(TITLE()));
                    ui.label(RichText::new(t.desc).small().color(PARAGRAPH()));
                    ui.add_space(4.0);
                    let b = ui.add_enabled(running && editable, egui::Button::new("Appliquer ce thème"));
                    b.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            b.enabled(),
                            format!("Appliquer le thème {}", t.name),
                        )
                    });
                    if b.clicked() {
                        pick = Some(i);
                    }
                });
            });
        });
        ui.add_space(4.0);
    }
    pick
}

impl App {
    /// Ajoute les scènes d'un thème ; renvoie leurs noms.
    pub(crate) fn apply_theme(&mut self, idx: usize) -> Vec<String> {
        let t = &THEMES[idx];
        let Some(base_url) = self.alerts_ui.server.as_ref().map(|s| s.url("")) else { return Vec::new() };
        let q = query(&self.alerts_ui.theme.name, self.alerts_ui.theme.minutes);
        let Some(doc) = self.doc.as_mut() else { return Vec::new() };
        let canvas = doc.base();
        let k = canvas.size_f32().0 / 1920.0;
        let label = format!("Appliquer le thème {}", t.name);
        let scenes = doc.batch(&label, |doc| {
            let mut out = Vec::new();
            for (kind, title) in SCENES {
                let scene = doc.add_scene(&format!("{title} ({})", t.name), None);
                for (widget, x, y) in layout(kind) {
                    let (url, size, name) = match widget {
                        None => {
                            let name = if kind == "direct" { "Habillage" } else { "Fond" };
                            (
                                format!("{base_url}theme/{}/{kind}{q}", t.id),
                                (1920, 1080),
                                format!("{name} ({})", t.name),
                            )
                        }
                        Some(path) => {
                            let p = PAGES.iter().find(|p| p.path == path).expect("page connue");
                            (format!("{base_url}{path}"), p.size, format!("{} ({})", p.source, t.name))
                        }
                    };
                    let Some((uuid, id)) = doc.add_new_source(&scene, "browser_source", &name, true) else { continue };
                    doc.edit_source_quiet(&uuid, |s| {
                        s.settings.set_bool("is_local_file", false);
                        s.settings.set_string("url", &url);
                        s.settings.set_int("width", size.0);
                        s.settings.set_int("height", size.1);
                        s.settings.set_bool("reroute_audio", true);
                    });
                    doc.edit_item_quiet(&scene, id, |it| {
                        it.pos = obs_scene::item::pos_from_absolute(Vec2::new(x * k, y * k), canvas);
                        it.scale = Vec2::new(k, k);
                    });
                }
                out.push(scene);
            }
            out
        });
        log::info!("User applied theme '{}' ({} scenes)", t.id, scenes.len());
        if self.alerts_ui.theme.colors {
            let s = &mut self.alerts_ui.settings;
            s.accent = t.c1.to_owned();
            s.text_color = t.text.to_owned();
        }
        self.refresh();
        if let Some(first) = scenes.first() {
            self.pick_scene(first.clone());
        }
        scenes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_des_themes() {
        for t in &THEMES {
            for (kind, _) in SCENES {
                let h = html(&format!("theme/{}/{kind}", t.id)).unwrap();
                assert!(h.contains(t.c1) && h.contains(&format!("body class=\"{kind}\"")), "{} {kind}", t.id);
                assert!(!h.contains("BODY") && !h.contains("EFFECT"));
            }
        }
        assert!(html("theme/inconnu/demarrage").is_none());
        assert!(html("theme/neon/autre").is_none());
        assert_eq!(query(" Zoé & Co ", 5), "?nom=Zo%C3%A9%20%26%20Co&min=5");
    }
}
