//! Rust contre C (libobs + jansson 2.14.1) sur les mêmes données.
//!
//! `cargo bench -p obs-bench` puis `cargo run -p obs-bench --bin bench-report`
//! pour produire `BENCHMARKS.md` et le graphique.

use criterion::{BenchmarkId, Criterion, Throughput, black_box, criterion_group, criterion_main};
use obs_bench::{c, fixtures};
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

fn config() -> Criterion {
    c::init();
    Criterion::default().measurement_time(Duration::from_secs(4)).warm_up_time(Duration::from_secs(1))
}

criterion_group! {
    name = benches;
    config = config();
    targets = json_parse, json_write, settings_set_get, settings_apply, ini
}
criterion_main!(benches);
