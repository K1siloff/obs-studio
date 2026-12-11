//! Calculs de l'assistant de configuration automatique
//! (`frontend/wizards/AutoConfigTestPage.cpp`, `AutoConfig.cpp`) : débits
//! estimés, échelle des résolutions essayées, choix du résultat, du serveur
//! et de la résolution imposée par le service.
//!
//! Ce fichier ne dépend de rien d'autre : le banc de parité (`obs-bench`)
//! l'inclut tel quel et le compare aux fonctions d'OBS compilées depuis
//! `AutoConfigTestPage.cpp`. Le `long double` de MSVC est un `double` : les
//! calculs en `f64` sont les mêmes au bit près.

/// Résolution et fréquence essayées (`struct Result`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Res {
    pub cx: i32,
    pub cy: i32,
    pub fps_num: i32,
    pub fps_den: i32,
}

/// `EstimateBitrateVal` : la fréquence passe par un `long`, donc tronquée.
pub fn estimate_bitrate_val(cx: i32, cy: i32, fps_num: i32, fps_den: i32) -> f64 {
    let fps = (f64::from(fps_num) / f64::from(fps_den)) as i32;
    let area = f64::from(cx.wrapping_mul(cy)).powf(0.85);
    area * f64::from(fps).powf(1.1).sqrt()
}

/// `EstimateMinBitrate` : 5 800 kbps pour du 1080p60.
pub fn estimate_min_bitrate(cx: i32, cy: i32, fps_num: i32, fps_den: i32) -> f64 {
    let val = estimate_bitrate_val(1920, 1080, 60, 1) / 5800.0;
    estimate_bitrate_val(cx, cy, fps_num, fps_den) / val
}

/// `EstimateUpperBitrate` : 3 000 kbps pour du 720p30.
pub fn estimate_upper_bitrate(cx: i32, cy: i32, fps_num: i32, fps_den: i32) -> f64 {
    let val = estimate_bitrate_val(1280, 720, 30, 1) / 3000.0;
    estimate_bitrate_val(cx, cy, fps_num, fps_den) / val
}

/// `CalcBaseRes` : une base plus grande que 1920x1200 repart de l'aire du
/// 1080p (1920x1080 pour du 16:9).
pub fn calc_base_res(cx: i32, cy: i32) -> (i32, i32) {
    const MAX_BASE_AREA: i32 = 1920 * 1200;
    const CLIP_RES_AREA: i32 = 1920 * 1080;
    if cx.wrapping_mul(cy) > MAX_BASE_AREA {
        let xy_aspect = f64::from(cx) / f64::from(cy);
        let cy = (f64::from(CLIP_RES_AREA) / xy_aspect).sqrt() as i32;
        let cx = (f64::from(cy) * xy_aspect) as i32;
        return (cx, cy);
    }
    (cx, cy)
}

/// Largeur essayée pour une hauteur, au rapport de la base.
pub fn test_cx(base: (i32, i32), cy: i32) -> i32 {
    ((f64::from(base.0) / f64::from(base.1)) * f64::from(cy)) as i32
}

/// Un essai de `testRes` : hauteur, fréquence (0/0 : celle choisie à la page
/// Vidéo) et essai forcé (le dernier).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub cy: i32,
    pub fps_num: i32,
    pub fps_den: i32,
    pub force: bool,
}

/// Les essais, du plus grand au plus petit : 7 hauteurs à la fréquence
/// choisie, sinon 14 (60 puis 30 images par seconde).
pub fn steps(specific_fps: bool) -> Vec<Step> {
    const HEIGHTS: [i32; 7] = [2160, 1440, 1080, 720, 480, 360, 240];
    let mut out = Vec::new();
    for (i, cy) in HEIGHTS.into_iter().enumerate() {
        let last = i + 1 == HEIGHTS.len();
        if specific_fps {
            out.push(Step { cy, fps_num: 0, fps_den: 0, force: last });
        } else {
            out.push(Step { cy, fps_num: 60, fps_den: 1, force: false });
            out.push(Step { cy, fps_num: 30, fps_den: 1, force: last });
        }
    }
    out
}

/// Débit d'images maximal de l'essai logiciel (`TestSoftwareEncoding`),
/// selon les cœurs physiques et logiques.
pub fn software_max_rate(pcores: i32, lcores: i32) -> i32 {
    if lcores > 8 || pcores > 4 {
        1920 * 1200 * 60 + 1000
    } else if lcores > 4 && pcores == 4 {
        1920 * 1080 * 60 + 1000
    } else if pcores == 4 {
        1920 * 1080 * 30 + 1000
    } else {
        960 * 540 * 30 + 1000
    }
}

/// Débit d'images maximal de l'essai matériel (`FindIdealHardwareResolution`).
pub fn hardware_max_rate(pcores: i32) -> i32 {
    if pcores >= 4 { 1920 * 1200 * 60 + 1000 } else { 1280 * 720 * 30 + 1000 }
}

/// Ce que l'essai d'une étape doit savoir.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Base ramenée par [`calc_base_res`].
    pub base: (i32, i32),
    /// Fréquence choisie à la page Vidéo (`specificFPSNum/Den`), 0/0 sinon.
    pub specific: (i32, i32),
    pub recording: bool,
    pub ideal_bitrate: i32,
    pub max_rate: i32,
}

/// Début de `testRes` de l'essai logiciel : la résolution à encoder, ou
/// rien si l'étape est sautée (trop haute, trois résultats déjà, débit
/// insuffisant, trop d'images pour le processeur).
pub fn software_candidate(step: Step, l: &Limits, results: usize) -> Option<Res> {
    if step.cy > l.base.1 || results >= 3 {
        return None;
    }
    let (n, d) = if step.fps_num == 0 || step.fps_den == 0 { l.specific } else { (step.fps_num, step.fps_den) };
    let fps = f64::from(n) / f64::from(d);
    let cx = test_cx(l.base, step.cy);
    if !step.force && !l.recording {
        let est = estimate_min_bitrate(cx, step.cy, n, d) as i32;
        if est > l.ideal_bitrate {
            return None;
        }
    }
    let rate = f64::from(cx) * f64::from(step.cy) * fps;
    if !step.force && rate > f64::from(l.max_rate) {
        return None;
    }
    Some(Res { cx, cy: step.cy, fps_num: n, fps_den: d })
}

/// `testRes` de `FindIdealHardwareResolution` : le débit minimal estimé est
/// relevé de 14 % hors NVENC, et tout passe pour l'enregistrement.
pub fn hardware_candidate(step: Step, l: &Limits, nvenc: bool, results: usize) -> Option<Res> {
    if step.cy > l.base.1 || results >= 3 {
        return None;
    }
    let (n, d) = if step.fps_num == 0 || step.fps_den == 0 { l.specific } else { (step.fps_num, step.fps_den) };
    let fps = f64::from(n) / f64::from(d);
    let cx = test_cx(l.base, step.cy);
    let rate = f64::from(cx) * f64::from(step.cy) * fps;
    if !step.force && rate > f64::from(l.max_rate) {
        return None;
    }
    let mut min_bitrate = estimate_min_bitrate(cx, step.cy, n, d) as i32;
    if !nvenc {
        min_bitrate = min_bitrate * 114 / 100;
    }
    let force = step.force || l.recording;
    (force || l.ideal_bitrate >= min_bitrate).then_some(Res { cx, cy: step.cy, fps_num: n, fps_den: d })
}

/// `FindIdealHardwareResolution` entier.
pub fn hardware_resolution(l: &Limits, nvenc: bool, prefer_high_fps: bool) -> Option<Res> {
    let mut results = Vec::new();
    for step in steps(l.specific.0 != 0 && l.specific.1 != 0) {
        if let Some(r) = hardware_candidate(step, l, nvenc, results.len()) {
            results.push(r);
        }
    }
    pick(&mut results, l.specific.0, prefer_high_fps)
}

/// « Préférer 60 » : un premier résultat à 30 images suivi d'un 60 assez
/// grand (plus de 960x540) laisse la place au 60.
pub fn pick(results: &mut Vec<Res>, specific_fps_num: i32, prefer_high_fps: bool) -> Option<Res> {
    const MIN_AREA: i32 = 960 * 540 + 1000;
    if specific_fps_num == 0 && prefer_high_fps && results.len() > 1 {
        let (r1, r2) = (results[0], results[1]);
        if r1.fps_num == 30 && r2.fps_num == 60 && r2.cx * r2.cy >= MIN_AREA {
            results.remove(0);
        }
    }
    results.first().copied()
}

/// Plafond du débit après l'essai logiciel : estimation arrondie à 50, plus
/// 14 % pour un encodeur matériel.
pub fn upper_bitrate(r: Res, x264: bool) -> i32 {
    let f = estimate_upper_bitrate(r.cx, r.cy, r.fps_num, r.fps_den);
    let mut upper = ((f / 50.0).floor() * 50.0) as i32;
    if !x264 {
        upper *= 114;
        upper /= 100;
    }
    upper
}

/// `set_closest_res` : la résolution du service la plus proche (somme des
/// écarts de largeur et de hauteur), la première en cas d'égalité.
pub fn set_closest_res(cx: &mut i32, cy: &mut i32, list: &[(i32, i32)]) {
    let mut best = i32::MAX;
    let (sx, sy) = (*cx, *cy);
    for &(rx, ry) in list {
        let diff = (sx - rx).abs() + (sy - ry).abs();
        if diff < best {
            best = diff;
            *cx = rx;
            *cy = ry;
        }
    }
}

/// Service reconnu par l'assistant (`AutoConfig::Service`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Twitch,
    YouTube,
    AmazonIvs,
    Other,
}

/// Régions cochées pour le test de bande passante.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Regions {
    pub test: bool,
    pub us: bool,
    pub eu: bool,
    pub asia: bool,
    pub other: bool,
}

/// `CanTestServer` : seuls les serveurs de Twitch sont rangés par région,
/// d'après le début de leur nom.
pub fn can_test_server(name: &str, service: Service, r: &Regions) -> bool {
    if !r.test || (r.us && r.eu && r.asia && r.other) {
        return true;
    }
    if service != Service::Twitch {
        return true;
    }
    if name.starts_with("US West:") || name.starts_with("US East:") || name.starts_with("US Central:") {
        r.us
    } else if name.starts_with("EU:") {
        r.eu
    } else if name.starts_with("Asia:") {
        r.asia
    } else {
        r.other
    }
}

/// Serveur testé (`ServerInfo`) : débit et temps de connexion mesurés.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerInfo {
    pub name: String,
    pub address: String,
    pub bitrate: i32,
    pub ms: i32,
}

impl ServerInfo {
    pub fn new(name: &str, address: &str) -> Self {
        Self { name: name.to_owned(), address: address.to_owned(), bitrate: 0, ms: -1 }
    }
}

/// Serveurs à tester (`TestBandwidthThread`) : le premier seulement s'il y
/// en a moins de trois ou pour Restream et Nimo TV ; les trois plus proches
/// avec « Auto » de Twitch ou d'Amazon IVS (le premier serveur réel, celui
/// qu'« Auto » désigne, retiré) ; le premier couple de YouTube.
pub fn servers_to_test(
    mut servers: Vec<ServerInfo>,
    service: Service,
    service_name: &str,
    twitch_auto: bool,
    ivs_auto: bool,
) -> Vec<ServerInfo> {
    let resize = |s: &mut Vec<ServerInfo>, n: usize| s.resize(n, ServerInfo::new("", ""));
    if servers.len() < 3 || service_name.starts_with("Restream.io") || service_name == "Nimo TV" {
        resize(&mut servers, 1);
    } else if (service == Service::Twitch && twitch_auto) || (service == Service::AmazonIvs && ivs_auto) {
        servers.remove(1);
        resize(&mut servers, 3);
    } else if service == Service::YouTube {
        resize(&mut servers, 2);
    }
    servers
}

/// Serveurs de la configuration de la vidéo multipiste, mis en tête des
/// serveurs essayés (à la place d'« Auto » de Twitch, trois en tout).
pub fn with_config_servers(mut servers: Vec<ServerInfo>, config: &[String], twitch_auto: bool) -> Vec<ServerInfo> {
    if config.is_empty() {
        return servers;
    }
    if twitch_auto && !servers.is_empty() {
        servers.remove(0);
    }
    for a in config.iter().rev() {
        if let Some(i) = servers.iter().position(|s| s.address == *a) {
            servers.remove(i);
        }
        servers.insert(0, ServerInfo::new(a, a));
    }
    if twitch_auto {
        servers.resize(3, ServerInfo::new("", ""));
    }
    servers
}

/// Clé du test de bande passante : Twitch et Amazon IVS reçoivent
/// `?bandwidthtest`, Restream `?test=true` (blancs de fin retirés).
pub fn test_key(key: &str, service: Service, service_name: &str) -> String {
    let depad = || key.trim_end_matches([' ', '\t', '\n', '\r']).to_owned();
    if service == Service::Twitch || service == Service::AmazonIvs {
        depad() + "?bandwidthtest"
    } else if service_name == "Restream.io" || service_name == "Restream.io - RTMP" {
        depad() + "?test=true"
    } else {
        key.to_owned()
    }
}

/// Débit mesuré d'un serveur (`util_mul_div64`, kbps) puis retenu : 70 %
/// de la mesure si des images ont été jetées ou si elle reste sous les
/// trois quarts du débit essayé, sinon le débit essayé.
pub fn server_bitrate(total_bytes: i32, total_time_ns: u64, dropped: bool, starting_bitrate: i32) -> i32 {
    let t = total_time_ns.max(1);
    let bitrate = (u128::from(total_bytes as u64) * u128::from(8u64 * 1_000_000_000 / 1000) / u128::from(t)) as u64;
    if dropped || (bitrate as i32) < starting_bitrate * 75 / 100 {
        (bitrate as i32).wrapping_mul(70) / 100
    } else {
        starting_bitrate
    }
}

/// Meilleur serveur : le plus haut débit ; à moins de 400 kbps près, la
/// connexion la plus rapide.
pub fn best_server(servers: &[ServerInfo]) -> (String, String, i32) {
    let mut best_bitrate = 0;
    let mut best_ms = 0x7FFF_FFFF;
    let mut best = (String::new(), String::new());
    for s in servers {
        let close = (s.bitrate - best_bitrate).abs() < 400;
        if (!close && s.bitrate > best_bitrate) || (close && s.ms < best_ms) {
            best = (s.address.clone(), s.name.clone());
            best_bitrate = s.bitrate;
            best_ms = s.ms;
        }
    }
    (best.0, best.1, best_bitrate)
}

/// `QString::number(v, 'g', precision)` : notation scientifique quand
/// l'exposant est sous -4 ou atteint la précision (exposant à deux
/// chiffres au moins), zéros de fin retirés.
pub fn qt_number_g(v: f64, precision: usize) -> String {
    let p = precision.max(1);
    if v == 0.0 {
        return "0".into();
    }
    let sci = format!("{:.*e}", p - 1, v);
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let trim = |s: &str| -> String {
        if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_owned() } else { s.to_owned() }
    };
    if exp < -4 || exp >= p as i32 {
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{}e{}{:02}", trim(mant), sign, exp.abs())
    } else {
        let decimals = (p as i32 - 1 - exp).max(0) as usize;
        trim(&format!("{v:.decimals$}"))
    }
}

/// Fréquence affichée : deux décimales pour une fraction, sinon `'g'`.
pub fn fps_text(num: i32, den: i32, precision: usize) -> String {
    let fps = f64::from(num) / f64::from(den);
    if den > 1 { format!("{fps:.2}") } else { qt_number_g(fps, precision) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(base: (i32, i32), specific: (i32, i32), recording: bool, ideal: i32, max_rate: i32) -> Limits {
        Limits { base: calc_base_res(base.0, base.1), specific, recording, ideal_bitrate: ideal, max_rate }
    }

    #[test]
    fn base_ramenee_au_1080p() {
        assert_eq!(calc_base_res(3840, 2160), (1920, 1080));
        assert_eq!(calc_base_res(2560, 1440), (1920, 1080));
        assert_eq!(calc_base_res(1920, 1200), (1920, 1200));
        assert_eq!(calc_base_res(3440, 1440), (2224, 931));
    }

    #[test]
    fn echelle_des_essais() {
        let s = steps(false);
        assert_eq!(s.len(), 14);
        assert_eq!(s[0], Step { cy: 2160, fps_num: 60, fps_den: 1, force: false });
        assert_eq!(s[13], Step { cy: 240, fps_num: 30, fps_den: 1, force: true });
        let s = steps(true);
        assert_eq!(s.len(), 7);
        assert!(s[6].force && s[6].fps_num == 0);
    }

    #[test]
    fn essai_logiciel_saute_ce_qui_ne_passe_pas() {
        // 6 000 kbps, 1080p de base, gros processeur : 1080p60 demande
        // 5 800 kbps, passe ; 2160 et 1440 dépassent la base.
        let l = limits((1920, 1080), (0, 0), false, 6000, software_max_rate(8, 16));
        let s = steps(false);
        assert_eq!(software_candidate(s[0], &l, 0), None);
        assert_eq!(software_candidate(s[4], &l, 0), Some(Res { cx: 1920, cy: 1080, fps_num: 60, fps_den: 1 }));
        // À 2 500 kbps, le 1080p60 est sauté, le 720p60 aussi (3 300 kbps
        // environ), le 720p30 passe.
        let l = limits((1920, 1080), (0, 0), false, 2500, software_max_rate(8, 16));
        assert_eq!(software_candidate(s[4], &l, 0), None);
        assert_eq!(software_candidate(s[6], &l, 0), None);
        assert_eq!(software_candidate(s[7], &l, 0), Some(Res { cx: 1280, cy: 720, fps_num: 30, fps_den: 1 }));
        // Trois résultats : plus rien.
        assert_eq!(software_candidate(s[7], &l, 3), None);
        // Fréquence imposée : 0/0 devient celle de la page Vidéo.
        let l = limits((1280, 720), (30000, 1001), true, 0, software_max_rate(4, 4));
        assert_eq!(
            software_candidate(steps(true)[3], &l, 0),
            Some(Res { cx: 1280, cy: 720, fps_num: 30000, fps_den: 1001 })
        );
    }

    #[test]
    fn choix_du_resultat() {
        let r = |cx, cy, f| Res { cx, cy, fps_num: f, fps_den: 1 };
        let mut v = vec![r(1920, 1080, 30), r(1280, 720, 60)];
        assert_eq!(pick(&mut v, 0, true), Some(r(1280, 720, 60)));
        let mut v = vec![r(1280, 720, 30), r(852, 480, 60)];
        assert_eq!(pick(&mut v, 0, true), Some(r(1280, 720, 30)));
        let mut v = vec![r(1920, 1080, 30), r(1280, 720, 60)];
        assert_eq!(pick(&mut v, 0, false), Some(r(1920, 1080, 30)));
        assert_eq!(pick(&mut Vec::new(), 0, true), None);
    }

    #[test]
    fn resolution_materielle() {
        let l = limits((1920, 1080), (0, 0), false, 6000, hardware_max_rate(8));
        // NVENC : 1080p60 à 5 800 kbps passe.
        assert_eq!(hardware_resolution(&l, true, true), Some(Res { cx: 1920, cy: 1080, fps_num: 60, fps_den: 1 }));
        // Autre encodeur : +14 %, le 1080p60 ne passe plus ; 1080p30 suivi
        // de 720p60 : 720p60 retenu.
        assert_eq!(hardware_resolution(&l, false, true), Some(Res { cx: 1280, cy: 720, fps_num: 60, fps_den: 1 }));
        assert_eq!(hardware_resolution(&l, false, false), Some(Res { cx: 1920, cy: 1080, fps_num: 30, fps_den: 1 }));
    }

    #[test]
    fn plafond_et_resolution_du_service() {
        let r = Res { cx: 1280, cy: 720, fps_num: 30, fps_den: 1 };
        assert_eq!(upper_bitrate(r, true), 3000);
        assert_eq!(upper_bitrate(r, false), 3420);
        let (mut cx, mut cy) = (1280, 720);
        set_closest_res(&mut cx, &mut cy, &[(1920, 1080), (1280, 720), (852, 480)]);
        assert_eq!((cx, cy), (1280, 720));
        let (mut cx, mut cy) = (1100, 620);
        set_closest_res(&mut cx, &mut cy, &[(1920, 1080), (852, 480)]);
        assert_eq!((cx, cy), (852, 480));
    }

    #[test]
    fn serveurs_a_tester() {
        let s = |n: &str| ServerInfo::new(n, &n.to_lowercase());
        let list = vec![s("Auto"), s("US West: A"), s("EU: B"), s("Asia: C"), s("EU: D")];
        let t = servers_to_test(list.clone(), Service::Twitch, "Twitch", true, false);
        assert_eq!(t.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Auto", "EU: B", "Asia: C"]);
        let t = servers_to_test(list.clone(), Service::YouTube, "YouTube - RTMPS", false, false);
        assert_eq!(t.len(), 2);
        let t = servers_to_test(list.clone(), Service::Other, "Restream.io", false, false);
        assert_eq!(t.len(), 1);
        let t = servers_to_test(list[..2].to_vec(), Service::Other, "X", false, false);
        assert_eq!(t.len(), 1);
        // Aucun serveur : un serveur vide, comme `resize(1)`.
        let t = servers_to_test(Vec::new(), Service::Other, "X", false, false);
        assert_eq!(t, vec![ServerInfo::new("", "")]);
        let r = Regions { test: true, us: false, eu: true, asia: false, other: false };
        assert!(!can_test_server("US East: X", Service::Twitch, &r));
        assert!(can_test_server("EU: X", Service::Twitch, &r));
        assert!(!can_test_server("Auto (Recommandé)", Service::Twitch, &r));
        assert!(can_test_server("US East: X", Service::Other, &r));
    }

    #[test]
    fn debit_et_meilleur_serveur() {
        // 10 s à 2 500 kbps : 3 125 000 octets.
        assert_eq!(server_bitrate(3_125_000, 10_000_000_000, false, 2500), 2500);
        // Moitié du débit : 70 % de la mesure.
        assert_eq!(server_bitrate(1_562_500, 10_000_000_000, false, 2500), 875);
        assert_eq!(server_bitrate(3_125_000, 10_000_000_000, true, 2500), 1750);
        let mut a = ServerInfo::new("A", "a");
        let mut b = ServerInfo::new("B", "b");
        let mut c = ServerInfo::new("C", "c");
        (a.bitrate, a.ms) = (6000, 40);
        (b.bitrate, b.ms) = (5800, 20);
        (c.bitrate, c.ms) = (3000, 5);
        assert_eq!(best_server(&[a.clone(), b.clone(), c.clone()]), ("b".into(), "B".into(), 5800));
        // Un serveur en échec (0 kbps, -1 ms) est pris faute de mieux.
        assert_eq!(best_server(&[ServerInfo::new("X", "x")]), ("x".into(), "X".into(), 0));
        assert_eq!(test_key("abc \n", Service::Twitch, "Twitch"), "abc?bandwidthtest");
        assert_eq!(test_key("abc ", Service::Other, "Restream.io"), "abc?test=true");
        assert_eq!(test_key("abc ", Service::Other, "Kick"), "abc ");
    }

    #[test]
    fn nombres_comme_qt() {
        assert_eq!(qt_number_g(60.0, 2), "60");
        assert_eq!(qt_number_g(30.0, 2), "30");
        assert_eq!(qt_number_g(120.0, 2), "1.2e+02");
        assert_eq!(qt_number_g(144.0, 6), "144");
        assert_eq!(qt_number_g(29.97, 6), "29.97");
        assert_eq!(fps_text(30000, 1001, 2), "29.97");
        assert_eq!(fps_text(60, 1, 6), "60");
    }
}
