//! Parité des calculs de l'assistant de configuration automatique : les
//! fonctions d'`AutoConfigTestPage.cpp` (débits estimés, base ramenée,
//! résolution matérielle idéale, résolution la plus proche du service),
//! extraites du fichier et compilées par MSVC, contre
//! `obs-app/src/autoconfig_calc.rs`, sur toutes les entrées que l'assistant
//! peut produire et bien d'autres.

#![allow(unsafe_code)]

#[path = "../../obs-app/src/autoconfig_calc.rs"]
#[allow(dead_code)]
mod autoconfig_calc;

use autoconfig_calc as ac;
// Lie la bibliothèque C du banc (`obs_autoconfig`).
use obs_bench as _;

unsafe extern "C" {
    fn ac_c_min_bitrate(cx: i32, cy: i32, n: i32, d: i32) -> f64;
    fn ac_c_upper_bitrate(cx: i32, cy: i32, n: i32, d: i32) -> f64;
    fn ac_c_calc_base_res(cx: *mut i32, cy: *mut i32);
    fn ac_c_closest(cx: *mut i32, cy: *mut i32, list: *const i32, count: usize);
    #[allow(clippy::too_many_arguments)]
    fn ac_c_hardware(
        pcores: i32,
        bcx: i32,
        bcy: i32,
        nvenc: i32,
        recording: i32,
        ideal: i32,
        sn: i32,
        sd: i32,
        prefer: i32,
        out: *mut i32,
    );
}

// Résolutions de base : celles de la page Vidéo (écrans courants, 1080p,
// 720p) et des formats moins courants.
const BASES: [(i32, i32); 14] = [
    (1920, 1080),
    (1280, 720),
    (2560, 1440),
    (3840, 2160),
    (3440, 1440),
    (2560, 1080),
    (1920, 1200),
    (1680, 1050),
    (1366, 768),
    (1600, 900),
    (5120, 1440),
    (1080, 1920),
    (1024, 768),
    (7680, 4320),
];

const FPS: [(i32, i32); 8] = [(60, 1), (30, 1), (30000, 1001), (60000, 1001), (24, 1), (120, 1), (144, 1), (25, 1)];

#[test]
fn debits_estimes_au_bit_pres() {
    let mut n = 0;
    for cy in (100..=4400).step_by(20) {
        for &(bx, by) in &BASES {
            let cx = ac::test_cx((bx, by), cy);
            for &(fnum, fden) in &FPS {
                let c = unsafe { ac_c_min_bitrate(cx, cy, fnum, fden) };
                let r = ac::estimate_min_bitrate(cx, cy, fnum, fden);
                assert_eq!(c.to_bits(), r.to_bits(), "minimal {cx}x{cy} {fnum}/{fden}");
                let c = unsafe { ac_c_upper_bitrate(cx, cy, fnum, fden) };
                let r = ac::estimate_upper_bitrate(cx, cy, fnum, fden);
                assert_eq!(c.to_bits(), r.to_bits(), "maximal {cx}x{cy} {fnum}/{fden}");
                n += 1;
            }
        }
    }
    assert!(n > 20_000);
}

#[test]
fn base_ramenee_au_bit_pres() {
    for cx in (200..=8000).step_by(37) {
        for cy in (200..=4400).step_by(41) {
            let (mut a, mut b) = (cx, cy);
            unsafe { ac_c_calc_base_res(&mut a, &mut b) };
            assert_eq!((a, b), ac::calc_base_res(cx, cy), "{cx}x{cy}");
        }
    }
}

#[test]
fn resolution_materielle_au_bit_pres() {
    let mut cases = 0;
    for &(bx, by) in &BASES {
        let base = ac::calc_base_res(bx, by);
        if base.1 < 240 {
            continue;
        }
        for pcores in [2, 4, 8] {
            for nvenc in [false, true] {
                for recording in [false, true] {
                    for ideal in [500, 1500, 2500, 3500, 4500, 6000, 8000, 10000, 20000, 51000] {
                        for specific in [(0, 0), (30, 1), (60, 1), (30000, 1001), (120, 1)] {
                            for prefer in [false, true] {
                                let mut out = [0i32; 4];
                                unsafe {
                                    ac_c_hardware(
                                        pcores,
                                        bx,
                                        by,
                                        i32::from(nvenc),
                                        i32::from(recording),
                                        ideal,
                                        specific.0,
                                        specific.1,
                                        i32::from(prefer),
                                        out.as_mut_ptr(),
                                    )
                                };
                                let l = ac::Limits {
                                    base,
                                    specific,
                                    recording,
                                    ideal_bitrate: ideal,
                                    max_rate: ac::hardware_max_rate(pcores),
                                };
                                let r = ac::hardware_resolution(&l, nvenc, prefer).expect("un résultat");
                                assert_eq!(
                                    out,
                                    [r.cx, r.cy, r.fps_num, r.fps_den],
                                    "{bx}x{by} {pcores} cœurs nvenc={nvenc} enr={recording} {ideal} kbps {specific:?} 60={prefer}"
                                );
                                cases += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(cases > 5000);
}

#[test]
fn resolution_du_service_au_bit_pres() {
    // Listes imposées par des services (YouTube - HLS, Kick…) et des
    // résolutions de départ de toute sorte, égalités comprises.
    let lists: [&[(i32, i32)]; 4] = [
        &[(1920, 1080), (1280, 720), (852, 480), (480, 360)],
        &[(1280, 720), (1920, 1080)],
        &[(1000, 600), (600, 1000)],
        &[(3840, 2160), (2560, 1440), (1920, 1080), (1280, 720), (854, 480), (640, 360), (426, 240)],
    ];
    for list in lists {
        let flat: Vec<i32> = list.iter().flat_map(|&(a, b)| [a, b]).collect();
        for cx in (100..4000).step_by(53) {
            for cy in (100..2400).step_by(47) {
                let (mut a, mut b) = (cx, cy);
                unsafe { ac_c_closest(&mut a, &mut b, flat.as_ptr(), list.len()) };
                let (mut c, mut d) = (cx, cy);
                ac::set_closest_res(&mut c, &mut d, list);
                assert_eq!((a, b), (c, d), "{cx}x{cy} {list:?}");
            }
        }
    }
}
