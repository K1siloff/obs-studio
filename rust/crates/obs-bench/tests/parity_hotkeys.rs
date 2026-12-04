//! Parité des raccourcis avec `libobs/obs-hotkey.c` : des scénarios
//! aléatoires d'opérations sont joués sur les deux moteurs ; après chaque
//! opération, la trace des rappels et des signaux, l'état complet
//! (raccourcis, combinaisons, paires) et ce qui est enregistré doivent être
//! identiques.
//!
//! `PARITY_HOTKEYS` : nombre de scénarios (300 par défaut).

use obs_bench::c::{CHotkeyCtx, CHotkeys};
use obs_callback::SignalHandler;
use obs_data::{Data, DataArray};
use obs_hotkey::{
    ContextId, HOTKEY_SIGNALS, HotkeyId, HotkeyInfo, Hotkeys, KEY_COUNT, Key, KeyCombination, PairFn, RegistererType,
};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.next() % 100 < pct
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

const NAMES: [&str; 6] = ["a", "b", "libobs.mute", "libobs.unmute", "show.1", "hide.1"];
const DESCS: [&str; 3] = ["", "Description", "Afficher « %1 »"];

fn key_pool() -> Vec<u32> {
    vec![Key::NONE.0, Key::A.0, Key::B.0, Key::SHIFT.0, Key::CONTROL.0, Key::ALT.0, Key::META.0, Key::MOUSE1.0]
}

fn random_mods(r: &mut Rng) -> u32 {
    let mut m = 0;
    for bit in [1u32, 1 << 1, 1 << 2, 1 << 3, 1 << 7] {
        if r.chance(if bit == 1 { 5 } else { 25 }) {
            m |= bit;
        }
    }
    m
}

fn random_binding_json(r: &mut Rng) -> String {
    let mut parts = Vec::new();
    for name in ["shift", "control", "alt", "command"] {
        match r.below(8) {
            0 | 1 => parts.push(format!("\"{name}\":true")),
            2 => parts.push(format!("\"{name}\":false")),
            3 if r.chance(20) => parts.push(format!("\"{name}\":1")),
            _ => {}
        }
    }
    match r.below(10) {
        0 => {}
        1 => parts.push("\"key\":\"inconnue\"".into()),
        _ => {
            let k = *r.pick(&key_pool());
            parts.push(format!("\"key\":\"{}\"", Key(k).name()));
        }
    }
    format!("{{{}}}", parts.join(","))
}

fn random_array_json(r: &mut Rng) -> String {
    let n = r.below(4);
    let items: Vec<String> = (0..n).map(|_| random_binding_json(r)).collect();
    format!("[{}]", items.join(","))
}

fn random_ctx_json(r: &mut Rng) -> String {
    let mut parts = Vec::new();
    for name in NAMES {
        if r.chance(50) {
            parts.push(format!("\"{name}\":{}", random_array_json(r)));
        }
    }
    format!("{{{}}}", parts.join(","))
}

fn array_from(json: &str) -> DataArray {
    Data::from_json(&format!("{{\"a\":{json}}}")).unwrap().get_array("a").cloned().unwrap_or_default()
}

fn wrap(a: &DataArray) -> String {
    let mut d = Data::new();
    d.set_array("a", a.clone());
    d.to_json()
}

/// Le moteur Rust, avec les mêmes rappels de trace que le shim C.
struct RustSide {
    hk: Arc<Hotkeys>,
    trace: Arc<Mutex<String>>,
    counter: Arc<Mutex<u32>>,
    keys: Arc<Mutex<HashSet<u32>>>,
}

impl RustSide {
    fn new() -> Self {
        let trace = Arc::new(Mutex::new(String::new()));
        let sh = Arc::new(SignalHandler::new());
        sh.add_all(HOTKEY_SIGNALS);
        let t = trace.clone();
        sh.connect_global(move |name, cd| {
            let info = cd.get_object::<HotkeyInfo>("key").expect("paramètre key");
            let _ = writeln!(t.lock().unwrap(), "sig {name} {} {}", info.id, info.name);
        });
        Self {
            hk: Arc::new(Hotkeys::new(Some(sh))),
            trace,
            counter: Arc::new(Mutex::new(0)),
            keys: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    fn func(&self) -> obs_hotkey::HotkeyFn {
        let t = self.trace.clone();
        Arc::new(move |id: HotkeyId, _: &HotkeyInfo, p: bool| {
            let _ = writeln!(t.lock().unwrap(), "call {id} {}", p as i32);
        })
    }

    fn pair_funcs(&self) -> [PairFn; 2] {
        let make = |which: i32| -> PairFn {
            let t = self.trace.clone();
            let c = self.counter.clone();
            Arc::new(move |pair, _: &HotkeyInfo, p| {
                let mut n = c.lock().unwrap();
                let ret = !(*n).is_multiple_of(3);
                *n += 1;
                let _ = writeln!(t.lock().unwrap(), "pair {pair} {which} {} {}", p as i32, ret as i32);
                ret
            })
        };
        [make(0), make(1)]
    }

    fn take_trace(&self) -> String {
        std::mem::take(&mut *self.trace.lock().unwrap())
    }

    fn dump(&self) -> String {
        let mut out = String::new();
        for h in self.hk.hotkeys() {
            let _ = writeln!(
                out,
                "hk {} {}|{} {} {} {}",
                h.id,
                h.name,
                h.description,
                h.registerer_type.to_int(),
                h.pair_partner_id,
                self.hk.pressed_count(h.id).unwrap()
            );
        }
        for b in self.hk.bindings() {
            let _ = writeln!(
                out,
                "b {} {} {} {} {}",
                b.hotkey_id, b.key.modifiers, b.key.key.0, b.pressed as i32, b.modifiers_match as i32
            );
        }
        for p in self.hk.pairs() {
            let _ =
                writeln!(out, "p {} {} {} {} {}", p.pair_id, p.id[0], p.id[1], p.pressed0 as i32, p.pressed1 as i32);
        }
        out
    }

    fn query(&self) {
        let keys = self.keys.lock().unwrap().clone();
        self.hk.query(|k| keys.contains(&k.0));
    }
}

struct World {
    c: CHotkeys,
    r: RustSide,
    ctxs: Vec<(ContextId, CHotkeyCtx)>,
    max_id: usize,
    max_pair: usize,
}

impl World {
    /// Relâche toutes les touches (les deux moteurs), pour pouvoir retirer
    /// un raccourci sans toucher au défaut du C (rappel sur mémoire libérée).
    fn release_all(&mut self, log: &mut Vec<String>) {
        if !self.r.hk.bindings().iter().any(|b| b.pressed) {
            return;
        }
        log.push("relâcher tout".into());
        for k in self.r.keys.lock().unwrap().drain() {
            self.c.set_key(k, false);
        }
        // En mode non strict, une combinaison sans modificateur reste
        // considérée comme correspondante : le passage la relâche quand même.
        self.c.query();
        self.r.query();
    }

    fn step(&mut self, rng: &mut Rng, log: &mut Vec<String>) -> Option<(String, String)> {
        let id = rng.below(self.max_id + 2);
        let pair = rng.below(self.max_pair + 2);
        match rng.below(24) {
            0 | 1 => {
                let (n, d) = (*rng.pick(&NAMES), *rng.pick(&DESCS));
                log.push(format!("register {n:?}"));
                let a = self.c.register(n, d);
                let b = self.r.hk.register(None, RegistererType::Frontend, None, n, d, self.r.func());
                assert_eq!(a, b, "identifiant");
                self.max_id = self.max_id.max(a + 1);
            }
            2 => {
                let (n0, n1) = (*rng.pick(&NAMES), *rng.pick(&NAMES));
                log.push(format!("register_pair {n0:?} {n1:?}"));
                let a = self.c.register_pair([n0, n1], ["d0", "d1"]);
                let b = self.r.hk.register_pair_frontend([n0, n1], ["d0", "d1"], self.r.pair_funcs());
                assert_eq!(a, b, "identifiant de paire");
                self.max_pair = self.max_pair.max(a + 1);
                self.max_id += 2;
            }
            3 => {
                let json = random_ctx_json(rng);
                log.push(format!("ctx_create {json}"));
                let c = self.c.ctx_create(&json);
                let r = self.r.hk.create_context(Data::from_json(&json).unwrap());
                self.ctxs.push((r, c));
            }
            4 | 5 if !self.ctxs.is_empty() => {
                let i = rng.below(self.ctxs.len());
                let n = *rng.pick(&NAMES);
                if rng.chance(70) {
                    log.push(format!("ctx_register {i} {n:?}"));
                    let a = self.c.ctx_register(&self.ctxs[i].1, n, "d");
                    let b =
                        self.r.hk.register(Some(self.ctxs[i].0), RegistererType::Source, None, n, "d", self.r.func());
                    assert_eq!(a, b);
                    self.max_id = self.max_id.max(a + 1);
                } else {
                    let n1 = *rng.pick(&NAMES);
                    log.push(format!("ctx_register_pair {i} {n:?} {n1:?}"));
                    let a = self.c.ctx_register_pair(&self.ctxs[i].1, [n, n1], ["d0", "d1"]);
                    let b = self.r.hk.register_pair(
                        Some(self.ctxs[i].0),
                        RegistererType::Source,
                        None,
                        [n, n1],
                        ["d0", "d1"],
                        self.r.pair_funcs(),
                    );
                    assert_eq!(a, b);
                    self.max_pair = self.max_pair.max(a + 1);
                    self.max_id += 2;
                }
            }
            6 if !self.ctxs.is_empty() => {
                let i = rng.below(self.ctxs.len());
                log.push(format!("ctx_save {i}"));
                let a = self.c.ctx_save(&self.ctxs[i].1);
                let b = self.r.hk.save_context_data(self.ctxs[i].0).to_json();
                return Some((a, b));
            }
            7 if !self.ctxs.is_empty() => {
                let i = rng.below(self.ctxs.len());
                let json = random_ctx_json(rng);
                log.push(format!("ctx_load {i} {json}"));
                self.c.ctx_load(&self.ctxs[i].1, &json);
                self.r.hk.load_context(self.ctxs[i].0, &Data::from_json(&json).unwrap());
            }
            8 if !self.ctxs.is_empty() => {
                self.release_all(log);
                let i = rng.below(self.ctxs.len());
                log.push(format!("ctx_release {i}"));
                let (r, c) = self.ctxs.remove(i);
                self.c.ctx_release(c);
                self.r.hk.release_context(r);
            }
            9 => {
                self.release_all(log);
                log.push(format!("unregister {id}"));
                self.c.unregister(id);
                self.r.hk.unregister(id);
            }
            10 => {
                self.release_all(log);
                log.push(format!("pair_unregister {pair}"));
                self.c.pair_unregister(pair);
                self.r.hk.unregister_pair(pair);
            }
            11 => {
                let n = *rng.pick(&NAMES);
                log.push(format!("set_name {id} {n:?}"));
                self.c.set_name(id, n);
                self.r.hk.set_name(id, n);
            }
            12 => {
                let d = *rng.pick(&DESCS);
                log.push(format!("set_description {id} {d:?}"));
                self.c.set_description(id, d);
                self.r.hk.set_description(id, d);
            }
            13 => {
                let (n0, n1) = (*rng.pick(&NAMES), *rng.pick(&NAMES));
                log.push(format!("pair_set_names {pair} {n0:?} {n1:?}"));
                self.c.pair_set_names(pair, [n0, n1]);
                self.r.hk.pair_set_names(pair, [n0, n1]);
            }
            14 | 15 => {
                let json = random_array_json(rng);
                log.push(format!("load {id} {json}"));
                self.c.load(id, Some(&format!("{{\"a\":{json}}}")));
                self.r.hk.load(id, &array_from(&json));
            }
            16 => {
                let a = rng.chance(70).then(|| random_array_json(rng));
                let b = rng.chance(70).then(|| random_array_json(rng));
                log.push(format!("pair_load {pair} {a:?} {b:?}"));
                let wrap_c = |j: &Option<String>| j.as_ref().map(|j| format!("{{\"a\":{j}}}"));
                self.c.pair_load(pair, wrap_c(&a).as_deref(), wrap_c(&b).as_deref());
                let (ra, rb) = (a.as_deref().map(array_from), b.as_deref().map(array_from));
                self.r.hk.pair_load(pair, ra.as_ref(), rb.as_ref());
            }
            17 => {
                log.push(format!("save {id}"));
                let a = self.c.save(id).unwrap_or_default();
                let b = self.r.hk.save(id).map(|a| wrap(&a)).unwrap_or_default();
                return Some((a, b));
            }
            18 => {
                log.push(format!("pair_save {pair}"));
                let a = self.c.pair_save(pair);
                let (x, y) = self.r.hk.pair_save(pair);
                let b =
                    format!("{}\n{}", x.map(|a| wrap(&a)).unwrap_or_default(), y.map(|a| wrap(&a)).unwrap_or_default());
                return Some((a, b));
            }
            19 => {
                let n = rng.below(4);
                let pool = key_pool();
                let combos: Vec<(u32, u32)> = (0..n)
                    .map(|_| (random_mods(rng), if rng.chance(5) { KEY_COUNT + 7 } else { *rng.pick(&pool) }))
                    .collect();
                log.push(format!("load_bindings {id} {combos:?}"));
                self.c.load_bindings(id, &combos);
                let rc: Vec<KeyCombination> = combos.iter().map(|(m, k)| KeyCombination::new(*m, Key(*k))).collect();
                self.r.hk.load_bindings(id, &rc);
            }
            20 => {
                let (m, k, p) = (random_mods(rng), *rng.pick(&key_pool()), rng.chance(70));
                log.push(format!("inject {m} {k} {p}"));
                self.c.inject(m, k, p);
                self.r.hk.inject_event(KeyCombination::new(m, Key(k)), p);
            }
            21 | 22 => {
                let n = 1 + rng.below(3);
                for _ in 0..n {
                    let (k, down) = (*rng.pick(&key_pool()), rng.chance(55));
                    self.c.set_key(k, down);
                    let mut keys = self.r.keys.lock().unwrap();
                    if down {
                        keys.insert(k);
                    } else {
                        keys.remove(&k);
                    }
                }
                log.push(format!("query {:?}", self.r.keys.lock().unwrap()));
                self.c.query();
                self.r.query();
            }
            _ => match rng.below(6) {
                0 => {
                    let e = rng.chance(60);
                    log.push(format!("background_press {e}"));
                    self.c.background_press(e);
                    self.r.hk.enable_background_press(e);
                }
                1 => {
                    let s = rng.chance(60);
                    log.push(format!("strict {s}"));
                    self.c.strict(s);
                    self.r.hk.set_strict_modifiers(s);
                }
                2 => {
                    let e = rng.chance(30);
                    log.push(format!("reroute {e}"));
                    self.c.reroute(e);
                    self.r.hk.enable_callback_rerouting(e);
                }
                3 => {
                    let set = rng.chance(70);
                    log.push(format!("router {set}"));
                    self.c.router(set);
                    let t = self.r.trace.clone();
                    let router: Option<obs_hotkey::RouterFn> = set.then(|| {
                        Arc::new(move |id: HotkeyId, p: bool| {
                            let _ = writeln!(t.lock().unwrap(), "route {id} {}", p as i32);
                        }) as obs_hotkey::RouterFn
                    });
                    self.r.hk.set_callback_routing_func(router);
                }
                _ => {
                    let p = rng.chance(50);
                    log.push(format!("trigger_routed {id} {p}"));
                    self.c.trigger_routed(id, p);
                    self.r.hk.trigger_routed_callback(id, p);
                }
            },
        }
        None
    }
}

#[test]
fn noms_des_touches_identiques() {
    let c = CHotkeys::new();
    assert_eq!(c.key_count(), KEY_COUNT, "OBS_KEY_LAST_VALUE");
    for k in 0..KEY_COUNT + 3 {
        let name = c.key_name(k);
        assert_eq!(Key(k).name(), name, "obs_key_to_name({k})");
        assert_eq!(Key::from_name(&name).0, c.key_from_name(&name), "obs_key_from_name({name})");
    }
    for n in ["", "OBS_KEY_a", "obs_key_a", "OBS_KEY_A ", "inconnue"] {
        assert_eq!(Key::from_name(n).0, c.key_from_name(n), "{n:?}");
    }
}

/// La table des codes virtuels Windows est celle de `get_virtual_key`.
#[cfg(windows)]
#[test]
fn codes_virtuels_identiques() {
    for k in 0..KEY_COUNT {
        let expected = if Key(k) == Key::META { 0x5B } else { obs_bench::c::virtual_key(k) };
        assert_eq!(Key(k).to_virtual_key(), expected, "{:?}", Key(k));
    }
    assert_eq!(Key::from_virtual_key(0x41), Key::A);
}

#[test]
fn scenarios_aleatoires_identiques() {
    let scripts: u64 = std::env::var("PARITY_HOTKEYS").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let (mut ops, mut calls, mut saves) = (0usize, 0usize, 0usize);
    for seed in 0..scripts {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ (seed + 1).wrapping_mul(0x2545_F491_4F6C_DD1D));
        let mut w = World { c: CHotkeys::new(), r: RustSide::new(), ctxs: Vec::new(), max_id: 0, max_pair: 0 };
        let mut log = Vec::new();
        for _ in 0..200 {
            let out = w.step(&mut rng, &mut log);
            ops += 1;
            let (ct, rt) = (w.c.take_trace(), w.r.take_trace());
            calls += rt.lines().filter(|l| l.starts_with("call") || l.starts_with("pair")).count();
            let ctx = || log.iter().rev().take(12).rev().cloned().collect::<Vec<_>>().join("\n  ");
            assert_eq!(rt, ct, "trace différente (scénario {seed})\n  {}", ctx());
            assert_eq!(w.r.dump(), w.c.dump(), "état différent (scénario {seed})\n  {}", ctx());
            if let Some((a, b)) = out {
                saves += 1;
                assert_eq!(b, a, "enregistrement différent (scénario {seed})\n  {}", ctx());
            }
        }
        w.release_all(&mut log);
        let _ = (w.c.take_trace(), w.r.take_trace());
        for (r, c) in w.ctxs.drain(..) {
            w.c.ctx_release(c);
            w.r.hk.release_context(r);
        }
    }
    eprintln!(
        "raccourcis : {scripts} scénarios, {ops} opérations, {calls} rappels, {saves} enregistrements identiques"
    );
}
