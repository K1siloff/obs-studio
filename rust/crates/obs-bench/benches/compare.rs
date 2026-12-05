//! Rust contre C (libobs + jansson 2.14.1) sur les mêmes données.
//!
//! `cargo bench -p obs-bench` puis `cargo run -p obs-bench --bin bench-report`
//! pour produire `BENCHMARKS.md` et le graphique.

use criterion::{BenchmarkId, Criterion, Throughput, black_box, criterion_group, criterion_main};
use obs_bench::{c, fixtures};
use std::path::Path;
use std::time::Duration;

const C_NAME: &str = "C (libobs)";
const RUST_NAME: &str = "Rust";

fn json_parse(cr: &mut Criterion) {
    let cases = [
        ("collection", fixtures::scene_collection(48, 10, 14).to_json_pretty()),
        ("petit réglage", fixtures::small_settings().to_json()),
    ];
    for (label, text) in &cases {
        let mut g = cr.benchmark_group(format!("json_parse/{label}"));
        g.throughput(Throughput::Bytes(text.len() as u64));
        let ctext = c::cstring(text);
        g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
            b.iter(|| c::Data::from_json(black_box(&ctext)).unwrap())
        });
        g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
            b.iter(|| obs_data::Data::from_json(black_box(text)).unwrap())
        });
        g.finish();
    }
}

fn json_write(cr: &mut Criterion) {
    let rust = fixtures::scene_collection(48, 10, 14);
    let text = rust.to_json_pretty();
    let mut cdata = c::Data::from_json(&c::cstring(&text)).unwrap();
    for (label, pretty) in [("indenté", true), ("compact", false)] {
        let mut g = cr.benchmark_group(format!("json_write/{label}"));
        g.throughput(Throughput::Bytes(text.len() as u64));
        g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| b.iter(|| cdata.json(pretty).len()));
        g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
            b.iter(|| if pretty { rust.to_json_pretty().len() } else { rust.to_json().len() })
        });
        g.finish();
    }
}

fn settings_set_get(cr: &mut Criterion) {
    let ints: Vec<String> = (0..64).map(|i| format!("entier_{i}")).collect();
    let strs: Vec<String> = (0..16).map(|i| format!("texte_{i}")).collect();
    let reals: Vec<String> = (0..16).map(|i| format!("reel_{i}")).collect();
    let c_ints: Vec<_> = ints.iter().map(|s| c::cstring(s)).collect();
    let c_strs: Vec<_> = strs.iter().map(|s| c::cstring(s)).collect();
    let c_reals: Vec<_> = reals.iter().map(|s| c::cstring(s)).collect();
    let value = c::cstring("valeur de réglage");

    let mut g = cr.benchmark_group("settings/créer, écrire, lire 96 clés");
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
        b.iter(|| {
            let mut d = c::Data::new();
            for (i, k) in c_ints.iter().enumerate() {
                d.set_default_int(k, 0);
                d.set_int(k, i as i64);
            }
            for k in &c_strs {
                d.set_string(k, &value);
            }
            for (i, k) in c_reals.iter().enumerate() {
                d.set_double(k, i as f64 * 0.5);
            }
            let mut sum = 0i64;
            for k in &c_ints {
                sum += d.get_int(k);
            }
            for k in &c_strs {
                sum += d.get_string_len(k) as i64;
            }
            for k in &c_reals {
                sum += d.get_double(k) as i64;
            }
            black_box(sum)
        })
    });
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| {
            let mut d = obs_data::Data::new();
            for (i, k) in ints.iter().enumerate() {
                d.set_default_int(k, 0);
                d.set_int(k, i as i64);
            }
            for k in &strs {
                d.set_string(k, "valeur de réglage");
            }
            for (i, k) in reals.iter().enumerate() {
                d.set_double(k, i as f64 * 0.5);
            }
            let mut sum = 0i64;
            for k in &ints {
                sum += d.get_int(k);
            }
            for k in &strs {
                sum += d.get_string(k).len() as i64;
            }
            for k in &reals {
                sum += d.get_double(k) as i64;
            }
            black_box(sum)
        })
    });
    g.finish();
}

fn settings_apply(cr: &mut Criterion) {
    let rust = fixtures::scene_collection(48, 10, 14);
    let cdata = c::Data::from_json(&c::cstring(&rust.to_json())).unwrap();
    let mut g = cr.benchmark_group("settings/copie profonde (obs_data_apply)");
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
        b.iter(|| {
            let mut t = c::Data::new();
            t.apply(&cdata);
            t
        })
    });
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| {
            let mut t = obs_data::Data::new();
            t.apply(&rust);
            t
        })
    });
    g.finish();
}

fn ini(cr: &mut Criterion) {
    let text = fixtures::basic_ini();
    let ctext = c::cstring(&text);

    let mut g = cr.benchmark_group("ini/lecture de basic.ini");
    g.throughput(Throughput::Bytes(text.len() as u64));
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| b.iter(|| c::Config::parse(black_box(&ctext)).unwrap()));
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| obs_config::Config::parse(black_box(&text)))
    });
    g.finish();

    let cconf = c::Config::parse(&ctext).unwrap();
    let rconf = obs_config::Config::parse(&text);
    let ckeys: Vec<_> = fixtures::INI_LOOKUPS.iter().map(|(s, k)| (c::cstring(s), c::cstring(k))).collect();
    let mut g = cr.benchmark_group("ini/12 lectures de clés");
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
        b.iter(|| {
            let mut n = 0i64;
            for (s, k) in &ckeys {
                n += cconf.get_int(s, k) + cconf.get_string(s, k).map_or(0, str::len) as i64;
                n += i64::from(cconf.get_bool(s, k));
            }
            black_box(n)
        })
    });
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| {
            let mut n = 0i64;
            for (s, k) in &fixtures::INI_LOOKUPS {
                n += rconf.get_int(s, k) + rconf.get_string(s, k).map_or(0, str::len) as i64;
                n += i64::from(rconf.get_bool(s, k));
            }
            black_box(n)
        })
    });
    g.finish();
}

fn callbacks(cr: &mut Criterion) {
    use obs_callback::{Calldata, Object, ProcHandler, SignalHandler};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    // Analyse de toutes les déclarations réelles d'OBS.
    let decls = fixtures::real_declarations();
    let cdecls: Vec<_> = decls.iter().map(|d| c::cstring(d)).collect();
    let mut g = cr.benchmark_group(format!("signaux/analyser {} déclarations", decls.len()));
    g.throughput(Throughput::Elements(decls.len() as u64));
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
        b.iter(|| cdecls.iter().filter(|d| c::decl_parse(black_box(d))).count())
    });
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| decls.iter().filter(|d| obs_callback::parse_decl(black_box(d)).is_ok()).count())
    });
    g.finish();

    // Paramètres d'un signal « volume » : écrits puis relus par un abonné.
    let source: Object = Arc::new(0u32);
    let mut g = cr.benchmark_group("signaux/calldata volume");
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
        b.iter(|| c::calldata_volume(black_box(0x1000), black_box(0.5)))
    });
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| {
            let mut cd = Calldata::new();
            cd.set_ptr("source", Some(black_box(&source).clone()));
            cd.set_float("volume", black_box(0.5));
            cd.float("volume") + if cd.get_ptr("source").flatten().is_some() { 1.0 } else { 0.0 }
        })
    });
    g.finish();

    // Signal « rename » : pointeur et deux chaînes.
    let (new, prev) = ("Caméra principale (1080p)", "Capture vidéo 2");
    let (cnew, cprev) = (c::cstring(new), c::cstring(prev));
    let mut g = cr.benchmark_group("signaux/calldata rename");
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
        b.iter(|| c::calldata_rename(black_box(0x1000), black_box(&cnew), black_box(&cprev)))
    });
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| {
            let mut cd = Calldata::new();
            cd.set_ptr("source", Some(black_box(&source).clone()));
            cd.set_string("new_name", Some(black_box(new)));
            cd.set_string("prev_name", Some(black_box(prev)));
            cd.string("new_name").map_or(0, str::len)
                + cd.string("prev_name").map_or(0, str::len)
                + usize::from(cd.get_ptr("source").flatten().is_some())
        })
    });
    g.finish();

    // Émission de « volume » sur une source (40 signaux déclarés, 4 abonnés
    // qui lisent les paramètres).
    const SUBSCRIBERS: usize = 4;
    let csignals: Vec<_> = fixtures::SOURCE_SIGNALS.iter().map(|d| c::cstring(d)).collect();
    let chandler = c::Signals::new(&csignals, &c::cstring("volume"), SUBSCRIBERS);
    let rhandler = SignalHandler::new();
    rhandler.add_all(fixtures::SOURCE_SIGNALS);
    let sink = Arc::new(AtomicU64::new(0));
    for _ in 0..SUBSCRIBERS {
        let sink = sink.clone();
        rhandler.connect("volume", move |cd| {
            let source = cd.get_ptr("source").flatten();
            let v = f64::from_bits(sink.load(Ordering::Relaxed))
                + cd.float("volume")
                + if source.is_some() { 1.0 } else { 0.0 };
            sink.store(v.to_bits(), Ordering::Relaxed);
        });
    }
    let mut g = cr.benchmark_group(format!("signaux/émettre (40 signaux, {SUBSCRIBERS} abonnés)"));
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
        b.iter(|| chandler.emit_volume(black_box(0x1000), black_box(0.5)))
    });
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| {
            let mut cd = Calldata::new();
            cd.set_ptr("source", Some(black_box(&source).clone()));
            cd.set_float("volume", black_box(0.5));
            rhandler.signal(black_box("volume"), &mut cd);
        })
    });
    g.finish();
    black_box((c::sink(), sink.load(Ordering::Relaxed)));

    // Appel d'une procédure par son nom parmi 12.
    let proc_decls: Vec<String> = (0..12).map(|i| format!("int proc_{i}(int a, int b)")).collect();
    let cprocs = c::Procs::new(&proc_decls.iter().map(|d| c::cstring(d)).collect::<Vec<_>>());
    let rprocs = ProcHandler::new();
    for d in &proc_decls {
        rprocs
            .add(d, |cd| {
                let r = cd.int("a") + cd.int("b");
                cd.set_int("return", r);
            })
            .unwrap();
    }
    let cname = c::cstring("proc_11");
    let mut g = cr.benchmark_group("signaux/appel de procédure (12 déclarées)");
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
        b.iter(|| cprocs.call(black_box(&cname), black_box(2), black_box(40)))
    });
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| {
            let mut cd = Calldata::new();
            cd.set_int("a", black_box(2));
            cd.set_int("b", black_box(40));
            rprocs.call(black_box("proc_11"), &mut cd);
            cd.int("return")
        })
    });
    g.finish();
}

fn properties(cr: &mut Criterion) {
    use obs_bench::props_fixture;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    let count = Arc::new(AtomicU64::new(0));
    let mut g = cr.benchmark_group("propriétés/créer 30 propriétés");
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| b.iter(c::PropsFixture::build));
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| b.iter(|| props_fixture::build(black_box(&count))));
    g.finish();

    let cprops = c::PropsFixture::build();
    let rprops = props_fixture::build(&count);
    let mut g = cr.benchmark_group("propriétés/30 recherches par nom");
    g.throughput(Throughput::Elements(props_fixture::NAMES.len() as u64));
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| b.iter(|| black_box(&cprops).lookup_all()));
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| props_fixture::lookup_all(black_box(&rprops)))
    });
    g.finish();

    let mut cprops = cprops;
    let mut rprops = rprops;
    let mut csettings = c::Data::new();
    let mut rsettings = obs_data::Data::new();
    let mut g = cr.benchmark_group("propriétés/apply_settings (5 rappels)");
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| b.iter(|| cprops.apply_settings(&mut csettings)));
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| b.iter(|| rprops.apply_settings(&mut rsettings)));
    g.finish();
}

/// Raccourcis : n raccourcis avec une combinaison chacun (comme
/// `hk_c_bench_populate`), rappels vides, signaux branchés.
fn rust_hotkeys(n: usize) -> std::sync::Arc<obs_hotkey::Hotkeys> {
    use obs_hotkey::{Hotkeys, Key, KeyCombination};
    use std::sync::Arc;
    let sh = Arc::new(obs_callback::SignalHandler::new());
    sh.add_all(obs_hotkey::HOTKEY_SIGNALS);
    // Un abonné par signal, comme le shim C.
    for name in ["hotkey_register", "hotkey_unregister", "hotkey_bindings_changed"] {
        sh.connect(name, |_| {});
    }
    let hk = Arc::new(Hotkeys::new(Some(sh)));
    for i in 0..n {
        let id = hk.register_frontend("bench", "bench", |_, _, _| {});
        hk.load_bindings(id, &[KeyCombination::new(((i % 4) << 1) as u32, Key(Key::A.0 + (i % 26) as u32))]);
    }
    hk
}

fn hotkeys(cr: &mut Criterion) {
    use obs_hotkey::{Key, KeyCombination};
    const N: usize = 200;

    let ch = c::CHotkeys::new();
    ch.tracing(false);
    ch.bench_populate(N);
    ch.set_key(Key::A.0, true);
    let rh = rust_hotkeys(N);
    let down = |k: Key| k == Key::A;

    let mut g = cr.benchmark_group(format!("raccourcis/passage du fil ({N} raccourcis)"));
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| b.iter(|| ch.query()));
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| b.iter(|| rh.query(down)));
    g.finish();

    let mut g = cr.benchmark_group(format!("raccourcis/injecter une touche ({N} raccourcis)"));
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| b.iter(|| ch.inject(0, black_box(Key::B.0), true)));
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| rh.inject_event(KeyCombination::new(0, black_box(Key::B)), true))
    });
    g.finish();

    let mut g = cr.benchmark_group("raccourcis/enregistrer puis retirer 100 raccourcis");
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| b.iter(|| ch.bench_register_unregister(100)));
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| {
            // Comme le C : les identifiants se suivent.
            let first = rh.register_frontend("tmp", "tmp", |_, _, _| {});
            for _ in 1..100 {
                rh.register_frontend("tmp", "tmp", |_, _, _| {});
            }
            for id in first..first + 100 {
                rh.unregister(id);
            }
        })
    });
    g.finish();
}

fn modules(cr: &mut Criterion) {
    use obs_module::{ModulePath, ModuleType, find_modules_in_path};
    use std::ffi::CString;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let locale = root.join("frontend/data/locale/fr-FR.ini");
    let locale_c = CString::new(locale.to_str().unwrap()).unwrap();
    let mut g = cr.benchmark_group("modules/lire les traductions de l'interface (fr-FR, 103 Kio)");
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| b.iter(|| assert!(c::text_lookup_load(&locale_c))));
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| obs_util::text_lookup::TextLookup::from_file(&locale).unwrap())
    });
    g.finish();

    // 40 modules avec leurs données, et 10 fichiers qui n'en sont pas.
    let tmp = std::env::temp_dir().join(format!("obs-bench-modules-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    for i in 0..40 {
        let name = format!("module-{i:02}");
        std::fs::create_dir_all(tmp.join("data").join(&name)).unwrap();
        std::fs::create_dir_all(tmp.join("bin")).unwrap();
        std::fs::write(tmp.join("bin").join(format!("{name}.dll")), b"x").unwrap();
    }
    for i in 0..10 {
        std::fs::write(tmp.join("bin").join(format!("autre-{i}.txt")), b"x").unwrap();
    }
    let slash = tmp.to_string_lossy().replace('\\', "/");
    let omp = ModulePath {
        bin: format!("{slash}/bin"),
        data: format!("{slash}/data/%module%"),
        kind: ModuleType::LegacyPlugin,
    };
    let (bin_c, data_c) = (CString::new(omp.bin.clone()).unwrap(), CString::new(omp.data.clone()).unwrap());
    let mut g = cr.benchmark_group("modules/chercher 40 modules sur le disque");
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
        b.iter(|| assert_eq!(c::count_modules(&bin_c, &data_c, 3), 40))
    });
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| assert_eq!(find_modules_in_path(&omp).len(), 40))
    });
    g.finish();

    #[cfg(windows)]
    {
        let mut names: Vec<String> = (0..499).map(|i| format!("obs_export_{i:03}")).collect();
        names.push("obs_module_load".into());
        let dll = tmp.join("plugin.dll");
        std::fs::write(&dll, fixtures::pe_with_exports(&names)).unwrap();
        let dll_s = dll.to_string_lossy().replace('\\', "/");
        let dll_c = CString::new(dll_s.clone()).unwrap();
        let mut g = cr.benchmark_group("modules/reconnaître un plugin (500 exports)");
        g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| b.iter(|| assert!(c::plugin_info_c(&dll_c))));
        g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
            b.iter(|| assert!(obs_module::is_obs_plugin(&dll_s)))
        });
        g.finish();
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Un tic du fil audio : 8 sources stéréo donnent chacune 1024 échantillons,
/// mixés vers une sortie bornée (piste 1) et une non bornée (piste 2).
fn audio(cr: &mut Criterion) {
    use obs_audio::{Audio, AudioInfo, ManualClock, format::audio_frames_to_ns};
    use std::sync::{Arc, Mutex};
    type Capture = Arc<Mutex<(u32, Vec<Vec<f32>>)>>;
    const SOURCES: usize = 8;
    let step = audio_frames_to_ns(48_000, 1024);
    let t0 = 10_000_000_000u64;
    let planes: Vec<Vec<f32>> =
        (0..2).map(|c| (0..1024).map(|i| ((i * (c + 3)) as f32 * 0.003).sin() * 0.4).collect()).collect();
    let refs: Vec<&[f32]> = planes.iter().map(|p| p.as_slice()).collect();
    let mut g = cr.benchmark_group(format!("audio/mixer un tic ({SOURCES} sources, 2 sorties)"));
    g.throughput(Throughput::Elements(1024));
    {
        let mut ca = c::CAudio::new(48_000, 2, 45, false, 2);
        assert!(ca.connect(0, false) && ca.connect(1, true));
        let ids: Vec<i32> = (0..SOURCES).map(|i| ca.create_source(&format!("Source {i}"))).collect();
        for (i, id) in ids.iter().enumerate() {
            ca.set_channel(1 + i as u32, Some(*id));
        }
        let mut t = t0;
        g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
            b.iter(|| {
                ca.set_time(t);
                for id in &ids {
                    ca.output(*id, &refs, 1024, t);
                }
                ca.tick(t + step, t);
                t += step;
            })
        });
        // Vérifié seulement si le banc a tourné (il peut être filtré par nom).
        if t > t0 {
            assert_eq!(ca.capture(0, false).0, 1);
        }
    }
    {
        let clock = Arc::new(ManualClock::default());
        let audio = Audio::new(AudioInfo::default(), clock.clone());
        let mut calls: Vec<Capture> = Vec::new();
        for (mix, clip) in [(0, false), (1, true)] {
            let buf: Capture = Arc::new(Mutex::new((0, vec![vec![0.0; 1024]; 2])));
            let b2 = buf.clone();
            audio
                .connect(
                    mix,
                    clip,
                    Box::new(move |_, data, _| {
                        let mut b = b2.lock().unwrap();
                        b.0 += 1;
                        for (dst, src) in b.1.iter_mut().zip(data) {
                            dst.copy_from_slice(src);
                        }
                    }),
                )
                .unwrap();
            calls.push(buf);
        }
        let srcs: Vec<_> = (0..SOURCES).map(|i| audio.create_source(&format!("Source {i}"))).collect();
        for (i, s) in srcs.iter().enumerate() {
            audio.set_output_channel(1 + i, Some(s));
        }
        let mut t = t0;
        g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
            b.iter(|| {
                clock.set(t);
                for s in &srcs {
                    s.output_audio(&refs, 1024, t);
                }
                audio.tick(t + step, t);
                t += step;
            })
        });
        if t > t0 {
            assert!(calls[0].lock().unwrap().0 > 0);
        }
    }
    g.finish();
}

/// Filtres audio d'obs-filters : un bloc de 1024 échantillons stéréo à
/// 48 kHz, avec leurs réglages par défaut (le bloc est recopié à chaque tour
/// des deux côtés, puisque le filtre le modifie).
fn filters(cr: &mut Criterion) {
    use obs_audio::filters::{self as rf, AudioInfo};
    let src: Vec<Vec<f32>> = (0..2)
        .map(|c| {
            (0..1024)
                .map(|i| ((i * (c + 3)) as f32 * 0.003).sin() * 0.4 * if i % 300 < 150 { 1.0 } else { 0.01 })
                .collect()
        })
        .collect();
    for (id, name) in [
        ("noise_gate_filter", "noise gate"),
        ("compressor_filter", "compresseur"),
        ("limiter_filter", "limiteur"),
        ("expander_filter", "expandeur"),
        ("upward_compressor_filter", "compresseur ascendant"),
        ("basic_eq_filter", "égaliseur trois bandes"),
    ] {
        let mut g = cr.benchmark_group(format!("audio/filtre {name} (1024 échantillons, stéréo)"));
        g.throughput(Throughput::Elements(1024));
        let mut cf = c::CFilter::new(id, "{}", 48_000, 2).expect("filtre C");
        let mut work = src.clone();
        g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
            b.iter(|| {
                for (w, s) in work.iter_mut().zip(&src) {
                    w.copy_from_slice(s);
                }
                cf.filter(&mut work, 1024);
                black_box(&work);
            })
        });
        let mut settings = obs_data::Data::new();
        let mut rf_ =
            rf::create(id, &mut settings, AudioInfo { sample_rate: 48_000, channels: 2 }).expect("filtre Rust");
        let mut work = src.clone();
        g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
            b.iter(|| {
                for (w, s) in work.iter_mut().zip(&src) {
                    w.copy_from_slice(s);
                }
                let mut refs: Vec<&mut [f32]> = work.iter_mut().map(|p| p.as_mut_slice()).collect();
                rf_.filter_audio(&mut refs, 1024);
                black_box(&work);
            })
        });
        g.finish();
    }

    // Suppression du bruit : RNNoise par tranches de 10 ms, paquets horodatés.
    let mut g = cr.benchmark_group("audio/filtre suppression du bruit RNNoise (1024 échantillons, stéréo)");
    g.throughput(Throughput::Elements(1024));
    let id = "noise_suppress_filter_v2";
    let step = 1024 * 1_000_000_000 / 48_000;
    let mut cf = c::CFilter::new(id, "{}", 48_000, 2).expect("filtre C");
    let mut work = src.clone();
    let mut ts = 1u64;
    g.bench_function(BenchmarkId::from_parameter(C_NAME), |b| {
        b.iter(|| {
            for (w, s) in work.iter_mut().zip(&src) {
                w.copy_from_slice(s);
            }
            ts += step;
            black_box(cf.filter_packet(&mut work, 1024, ts));
        })
    });
    let mut settings = obs_data::Data::new();
    let mut rf_ = rf::create(id, &mut settings, AudioInfo { sample_rate: 48_000, channels: 2 }).expect("filtre Rust");
    let mut ts = 1u64;
    g.bench_function(BenchmarkId::from_parameter(RUST_NAME), |b| {
        b.iter(|| {
            ts += step;
            let mut p = rf::AudioPacket { planes: src.clone(), frames: 1024, timestamp: ts };
            black_box(rf_.filter_packet(&mut p));
            black_box(&p);
        })
    });
    g.finish();
}

fn config() -> Criterion {
    c::init();
    Criterion::default().measurement_time(Duration::from_secs(4)).warm_up_time(Duration::from_secs(1))
}

criterion_group! {
    name = benches;
    config = config();
    targets = json_parse, json_write, settings_set_get, settings_apply, ini, callbacks, properties, hotkeys, modules, audio, filters
}
criterion_main!(benches);
