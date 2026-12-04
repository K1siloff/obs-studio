//! Parité de `obs-properties` avec `libobs/obs-properties.c` : un même
//! script aléatoire d'opérations est joué sur les deux, et les arbres sont
//! comparés après chaque opération (vidage canonique fait en C avec les
//! accesseurs `obs_property_*`, et en Rust avec l'API de la crate).

use obs_bench::c::{self, props as cp};
use obs_properties::*;
use obs_util::math::FramesPerSecond;
use std::ffi::{CString, c_char};
use std::fmt::Write;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};

static GROUPS_ATTACHED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
        v[self.below(v.len() as u64) as usize]
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }
    fn opt_text(&mut self) -> Option<String> {
        match self.below(5) {
            0 => None,
            1 => Some(String::new()),
            _ => Some(format!("texte {} « é »", self.below(1000))),
        }
    }
    fn f64(&mut self) -> f64 {
        (self.below(2_000_000) as f64 - 1_000_000.0) / 7.0
    }
}

const PROPS: [&str; 14] = ["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p9", "p10", "p11", "p12", "p13"];
const GROUPS: [&str; 4] = ["g0", "g1", "g2", "g3"];
const NAMES: [&str; 18] =
    ["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p9", "p10", "p11", "p12", "p13", "g0", "g1", "g2", "g3"];

/// Chaîne C optionnelle (le pointeur reste valide tant que `CString` vit).
struct CStrOpt(Option<CString>);

impl CStrOpt {
    fn new(s: &Option<String>) -> Self {
        Self(s.as_deref().map(c::cstring))
    }
    fn ptr(&self) -> *const c_char {
        self.0.as_ref().map_or(null(), |c| c.as_ptr())
    }
}

// ------------------------------------------------------------- vidage Rust

fn s(v: Option<&str>) -> &str {
    v.unwrap_or("~")
}

fn bits(v: f64) -> String {
    format!("{:016x}", v.to_bits())
}

fn dump(props: &Properties, depth: usize, out: &mut String) {
    for p in props.iter() {
        let ind = "  ".repeat(depth);
        let _ = write!(
            out,
            "{ind}{}|t={}|d={}|ld={}|v={}|e={}",
            p.name(),
            p.property_type().to_int(),
            s(p.description()),
            s(p.long_description()),
            u8::from(p.visible()),
            u8::from(p.enabled())
        );
        match p.kind() {
            PropertyKind::Int(d) => {
                let _ = write!(
                    out,
                    "|{}|{}|{}|{}|sfx={}",
                    d.min,
                    d.max,
                    d.step,
                    d.number_type.to_int(),
                    s(d.suffix.as_deref())
                );
            }
            PropertyKind::Float(d) => {
                let _ = write!(
                    out,
                    "|min={}|max={}|step={}|{}|sfx={}",
                    bits(d.min),
                    bits(d.max),
                    bits(d.step),
                    d.number_type.to_int(),
                    s(d.suffix.as_deref())
                );
            }
            PropertyKind::Text(d) => {
                let _ = write!(
                    out,
                    "|{}|{}|{}|{}",
                    d.text_type.to_int(),
                    u8::from(d.monospace),
                    d.info_type.to_int(),
                    u8::from(d.info_word_wrap)
                );
            }
            PropertyKind::Path(d) => {
                let _ = write!(
                    out,
                    "|{}|f={}|dp={}",
                    d.path_type.to_int(),
                    s(d.filter.as_deref()),
                    s(d.default_path.as_deref())
                );
            }
            PropertyKind::List(d) => {
                let _ = write!(out, "|{}|{}", d.combo_type.to_int(), d.format.to_int());
                for item in &d.items {
                    let _ = write!(
                        out,
                        "\n{}- {}|n={}",
                        "  ".repeat(depth + 1),
                        u8::from(item.disabled),
                        s(item.name.as_deref())
                    );
                    let _ = match &item.value {
                        ListValue::Int(v) => write!(out, "|i={v}"),
                        ListValue::Float(v) => write!(out, "|f={}", bits(*v)),
                        ListValue::Bool(v) => write!(out, "|b={}", u8::from(*v)),
                        ListValue::String(v) => write!(out, "|s={}", s(v.as_deref())),
                    };
                }
            }
            PropertyKind::Button(d) => {
                let _ = write!(out, "|{}|url={}", d.button_type.to_int(), s(d.url.as_deref()));
            }
            PropertyKind::EditableList(d) => {
                let _ = write!(
                    out,
                    "|{}|f={}|dp={}",
                    d.list_type.to_int(),
                    s(d.filter.as_deref()),
                    s(d.default_path.as_deref())
                );
            }
            PropertyKind::FrameRate(d) => {
                for o in &d.options {
                    let _ = write!(out, "|on={}|od={}", s(o.name.as_deref()), s(o.description.as_deref()));
                }
                for (a, b) in &d.ranges {
                    let _ = write!(out, "|r={}/{}-{}/{}", a.numerator, a.denominator, b.numerator, b.denominator);
                }
            }
            PropertyKind::Group(d) => {
                let _ = write!(out, "|{}", d.group_type.to_int());
            }
            _ => {}
        }
        out.push('\n');
        if let Some(g) = p.group_content() {
            dump(g, depth + 1, out);
        }
    }
}

fn rust_dump(p: &Properties) -> String {
    let mut out = String::new();
    dump(p, 0, &mut out);
    out
}

fn c_dump(p: *mut cp::Props) -> String {
    unsafe { cp::take(cp::bench_c_props_dump(p)) }
}

// ---------------------------------------------------------------- script

/// Où ajouter : la liste du haut, le groupe en construction, ou un
/// groupe déjà attaché.
enum Target {
    Root,
    Pending,
    Attached(&'static str),
}

struct World {
    c: *mut cp::Props,
    r: Properties,
    pending_c: *mut cp::Props,
    pending_r: Properties,
    log: Arc<Mutex<String>>,
}

impl Drop for World {
    fn drop(&mut self) {
        unsafe {
            cp::obs_properties_destroy(self.c);
            cp::obs_properties_destroy(self.pending_c);
        }
    }
}

impl World {
    fn c_target(&self, t: &Target) -> *mut cp::Props {
        match t {
            Target::Root => self.c,
            Target::Pending => self.pending_c,
            Target::Attached(g) => unsafe {
                let p = cp::obs_properties_get(self.c, c::cstring(g).as_ptr());
                if p.is_null() { null_mut() } else { cp::obs_property_group_content(p) }
            },
        }
    }

    /// Ajoute des deux côtés ; vérifie que l'un réussit quand l'autre réussit.
    fn add(
        &mut self,
        t: &Target,
        c_add: impl FnOnce(*mut cp::Props) -> *mut cp::Prop,
        r_add: impl FnOnce(&mut dyn PropertyContainer) -> bool,
        what: &str,
    ) {
        let cprops = self.c_target(t);
        let c_ok = !cprops.is_null() && !c_add(cprops).is_null();
        let r_ok = match t {
            Target::Root => r_add(&mut self.r),
            Target::Pending => r_add(&mut self.pending_r),
            Target::Attached(g) => match self.r.group_mut(g) {
                Some(mut gm) => r_add(&mut gm),
                None => false,
            },
        };
        assert_eq!(r_ok, c_ok, "{what}");
    }

    fn step(&mut self, rng: &mut Rng) -> String {
        // Quelques collisions avec les noms de groupes, pour tester l'unicité.
        let name = if rng.chance(8) { rng.pick(&GROUPS) } else { rng.pick(&PROPS) };
        let cname = c::cstring(name);
        let desc = format!("desc {}", rng.below(50));
        let cdesc = c::cstring(&desc);
        let target = match rng.below(10) {
            0..=5 => Target::Root,
            6..=7 => Target::Pending,
            _ => Target::Attached(rng.pick(&GROUPS)),
        };

        let op = rng.below(34);
        let what = format!("op {op} sur {name}");
        match op {
            // ---- ajouts
            0 => self.add(
                &target,
                |p| unsafe { cp::obs_properties_add_bool(p, cname.as_ptr(), cdesc.as_ptr()) },
                |r| r.add_bool(name, &desc).is_some(),
                &what,
            ),
            1 | 2 => {
                let (a, b, st) = (rng.below(100) as i32 - 50, rng.below(1000) as i32, rng.below(10) as i32);
                let slider = op == 2;
                self.add(
                    &target,
                    |p| unsafe {
                        if slider {
                            cp::obs_properties_add_int_slider(p, cname.as_ptr(), cdesc.as_ptr(), a, b, st)
                        } else {
                            cp::obs_properties_add_int(p, cname.as_ptr(), cdesc.as_ptr(), a, b, st)
                        }
                    },
                    |r| {
                        if slider { r.add_int_slider(name, &desc, a, b, st) } else { r.add_int(name, &desc, a, b, st) }
                            .is_some()
                    },
                    &what,
                )
            }
            3 | 4 => {
                let (a, b, st) = (rng.f64(), rng.f64(), rng.f64());
                let slider = op == 4;
                self.add(
                    &target,
                    |p| unsafe {
                        if slider {
                            cp::obs_properties_add_float_slider(p, cname.as_ptr(), cdesc.as_ptr(), a, b, st)
                        } else {
                            cp::obs_properties_add_float(p, cname.as_ptr(), cdesc.as_ptr(), a, b, st)
                        }
                    },
                    |r| {
                        if slider {
                            r.add_float_slider(name, &desc, a, b, st)
                        } else {
                            r.add_float(name, &desc, a, b, st)
                        }
                        .is_some()
                    },
                    &what,
                )
            }
            5 => {
                let ty = rng.below(4) as i32;
                self.add(
                    &target,
                    |p| unsafe { cp::obs_properties_add_text(p, cname.as_ptr(), cdesc.as_ptr(), ty) },
                    |r| r.add_text(name, &desc, TextType::from_int(ty).unwrap()).is_some(),
                    &what,
                )
            }
            6 => {
                let ty = rng.below(3) as i32;
                let (f, d) = (rng.opt_text(), rng.opt_text());
                let (cf, cd) = (CStrOpt::new(&f), CStrOpt::new(&d));
                self.add(
                    &target,
                    |p| unsafe {
                        cp::obs_properties_add_path(p, cname.as_ptr(), cdesc.as_ptr(), ty, cf.ptr(), cd.ptr())
                    },
                    |r| r.add_path(name, &desc, PathType::from_int(ty).unwrap(), f.as_deref(), d.as_deref()).is_some(),
                    &what,
                )
            }
            7 => {
                let (ty, fmt) = (rng.below(4) as i32, rng.below(5) as i32);
                self.add(
                    &target,
                    |p| unsafe { cp::obs_properties_add_list(p, cname.as_ptr(), cdesc.as_ptr(), ty, fmt) },
                    |r| {
                        r.add_list(name, &desc, ComboType::from_int(ty).unwrap(), ComboFormat::from_int(fmt).unwrap())
                            .is_some()
                    },
                    &what,
                )
            }
            8 => self.add(
                &target,
                |p| unsafe { cp::obs_properties_add_color(p, cname.as_ptr(), cdesc.as_ptr()) },
                |r| r.add_color(name, &desc).is_some(),
                &what,
            ),
            9 => self.add(
                &target,
                |p| unsafe { cp::obs_properties_add_color_alpha(p, cname.as_ptr(), cdesc.as_ptr()) },
                |r| r.add_color_alpha(name, &desc).is_some(),
                &what,
            ),
            10 => self.add(
                &target,
                |p| unsafe { cp::obs_properties_add_font(p, cname.as_ptr(), cdesc.as_ptr()) },
                |r| r.add_font(name, &desc).is_some(),
                &what,
            ),
            11 => self.add(
                &target,
                |p| unsafe { cp::obs_properties_add_button2(p, cname.as_ptr(), cdesc.as_ptr(), None, null_mut()) },
                |r| {
                    let d = ButtonData { button_type: ButtonType::Default, url: None, clicked: None };
                    r.add(Property::new(name, Some(&desc), PropertyKind::Button(d))).is_some()
                },
                &what,
            ),
            12 => {
                let ty = rng.below(3) as i32;
                let (f, d) = (rng.opt_text(), rng.opt_text());
                let (cf, cd) = (CStrOpt::new(&f), CStrOpt::new(&d));
                self.add(
                    &target,
                    |p| unsafe {
                        cp::obs_properties_add_editable_list(p, cname.as_ptr(), cdesc.as_ptr(), ty, cf.ptr(), cd.ptr())
                    },
                    |r| {
                        r.add_editable_list(
                            name,
                            &desc,
                            EditableListType::from_int(ty).unwrap(),
                            f.as_deref(),
                            d.as_deref(),
                        )
                        .is_some()
                    },
                    &what,
                )
            }
            13 => self.add(
                &target,
                |p| unsafe { cp::obs_properties_add_frame_rate(p, cname.as_ptr(), cdesc.as_ptr()) },
                |r| r.add_frame_rate(name, &desc).is_some(),
                &what,
            ),
            // ---- groupe en construction attaché à la cible
            14 | 32 | 33 if !matches!(target, Target::Pending) => {
                let gname = rng.pick(&GROUPS);
                let cg = c::cstring(gname);
                let ty = 1 + rng.below(2) as i32;
                let cpending = std::mem::replace(&mut self.pending_c, unsafe { cp::obs_properties_create() });
                let rpending = std::mem::take(&mut self.pending_r);
                let cprops = self.c_target(&target);
                let c_ok = !cprops.is_null()
                    && !unsafe { cp::obs_properties_add_group(cprops, cg.as_ptr(), cdesc.as_ptr(), ty, cpending) }
                        .is_null();
                if !c_ok {
                    // Refusé : le C ne prend pas possession du contenu.
                    unsafe { cp::obs_properties_destroy(cpending) };
                }
                let gt = GroupType::from_int(ty).unwrap();
                let r_ok = match target {
                    Target::Root => self.r.add_group(gname, &desc, gt, rpending).is_some(),
                    Target::Attached(g) => match self.r.group_mut(g) {
                        Some(mut gm) => gm.add_group(gname, &desc, gt, rpending).is_some(),
                        None => false,
                    },
                    Target::Pending => unreachable!(),
                };
                assert_eq!(r_ok, c_ok, "{what} (groupe {gname})");
                GROUPS_ATTACHED.fetch_add(usize::from(r_ok), std::sync::atomic::Ordering::Relaxed);
            }
            15 | 31 if rng.chance(60) => {
                unsafe { cp::obs_properties_remove_by_name(self.c, cname.as_ptr()) };
                self.r.remove(name);
            }
            // ---- modifications d'une propriété trouvée par son nom
            _ => {
                let log = self.log.clone();
                let cp_ = unsafe { cp::obs_properties_get(self.c, cname.as_ptr()) };
                let rp = self.r.get_mut(name);
                assert_eq!(cp_.is_null(), rp.is_none(), "get({name})");
                let Some(rp) = rp else { return what };
                Self::modify(&log, op, cp_, rp, rng);
            }
        }
        what
    }

    fn modify(log: &Arc<Mutex<String>>, op: u64, p: *mut cp::Prop, r: &mut Property, rng: &mut Rng) {
        unsafe {
            match op {
                16 => {
                    let v = rng.chance(50);
                    cp::obs_property_set_visible(p, v);
                    r.set_visible(v);
                    let e = rng.chance(50);
                    cp::obs_property_set_enabled(p, e);
                    r.set_enabled(e);
                }
                17 => {
                    let (d, ld) = (rng.opt_text(), rng.opt_text());
                    let (cd, cld) = (CStrOpt::new(&d), CStrOpt::new(&ld));
                    cp::obs_property_set_description(p, cd.ptr());
                    cp::obs_property_set_long_description(p, cld.ptr());
                    r.set_description(d.as_deref());
                    r.set_long_description(ld.as_deref());
                }
                18 => {
                    let (a, b, st) = (rng.below(500) as i32, rng.below(500) as i32, rng.below(5) as i32);
                    cp::obs_property_int_set_limits(p, a, b, st);
                    r.int_set_limits(a, b, st);
                    let (fa, fb, fs) = (rng.f64(), rng.f64(), rng.f64());
                    cp::obs_property_float_set_limits(p, fa, fb, fs);
                    r.float_set_limits(fa, fb, fs);
                }
                19 => {
                    let sfx = rng.opt_text();
                    let csfx = CStrOpt::new(&sfx);
                    cp::obs_property_int_set_suffix(p, csfx.ptr());
                    cp::obs_property_float_set_suffix(p, csfx.ptr());
                    r.int_set_suffix(sfx.as_deref());
                    r.float_set_suffix(sfx.as_deref());
                }
                20 => {
                    let (m, t, w) = (rng.chance(50), rng.below(3) as i32, rng.chance(50));
                    cp::obs_property_text_set_monospace(p, m);
                    cp::obs_property_text_set_info_type(p, t);
                    cp::obs_property_text_set_info_word_wrap(p, w);
                    r.text_set_monospace(m)
                        .text_set_info_type(TextInfoType::from_int(t).unwrap())
                        .text_set_info_word_wrap(w);
                }
                21 => {
                    let t = rng.below(2) as i32;
                    let url = rng.opt_text();
                    let curl = CStrOpt::new(&url);
                    cp::obs_property_button_set_type(p, t);
                    cp::obs_property_button_set_url(p, curl.ptr());
                    r.button_set_type(ButtonType::from_int(t).unwrap()).button_set_url(url.as_deref());
                }
                22..=25 => {
                    // Ajout d'un élément de liste d'un format au hasard.
                    let n = rng.opt_text();
                    let cn = CStrOpt::new(&n);
                    let (ci, ri) = match rng.below(4) {
                        0 => {
                            let v = rng.next() as i64 - (1 << 31);
                            (cp::obs_property_list_add_int(p, cn.ptr(), v), r.list_add(n.as_deref(), ListValue::Int(v)))
                        }
                        1 => {
                            let v = rng.f64();
                            (
                                cp::obs_property_list_add_float(p, cn.ptr(), v),
                                r.list_add(n.as_deref(), ListValue::Float(v)),
                            )
                        }
                        2 => {
                            let v = rng.chance(50);
                            (
                                cp::obs_property_list_add_bool(p, cn.ptr(), v),
                                r.list_add(n.as_deref(), ListValue::Bool(v)),
                            )
                        }
                        _ => {
                            let v = rng.opt_text();
                            let cv = CStrOpt::new(&v);
                            (
                                cp::obs_property_list_add_string(p, cn.ptr(), cv.ptr()),
                                r.list_add(n.as_deref(), ListValue::String(v.map(Into::into))),
                            )
                        }
                    };
                    assert_eq!(ri.unwrap_or(0), ci, "position de l'élément ajouté");
                }
                26 => {
                    // Insertion à une position valide (au-delà, le C déborde).
                    let count = cp::obs_property_list_item_count(p);
                    let idx = rng.below(count as u64 + 1) as usize;
                    let n = rng.opt_text();
                    let cn = CStrOpt::new(&n);
                    match cp::obs_property_list_format(p) {
                        1 => {
                            let v = rng.next() as i64;
                            cp::obs_property_list_insert_int(p, idx, cn.ptr(), v);
                            r.list_insert(idx, n.as_deref(), ListValue::Int(v));
                        }
                        2 => {
                            let v = rng.f64();
                            cp::obs_property_list_insert_float(p, idx, cn.ptr(), v);
                            r.list_insert(idx, n.as_deref(), ListValue::Float(v));
                        }
                        3 => {
                            let v = rng.opt_text();
                            let cv = CStrOpt::new(&v);
                            cp::obs_property_list_insert_string(p, idx, cn.ptr(), cv.ptr());
                            r.list_insert(idx, n.as_deref(), ListValue::String(v.map(Into::into)));
                        }
                        4 => {
                            let v = rng.chance(50);
                            cp::obs_property_list_insert_bool(p, idx, cn.ptr(), v);
                            r.list_insert(idx, n.as_deref(), ListValue::Bool(v));
                        }
                        _ => {}
                    }
                }
                27 => {
                    let idx = rng.below(6) as usize;
                    match rng.below(3) {
                        0 => {
                            cp::obs_property_list_item_remove(p, idx);
                            r.list_item_remove(idx);
                        }
                        1 => {
                            let d = rng.chance(70);
                            cp::obs_property_list_item_disable(p, idx, d);
                            r.list_item_disable(idx, d);
                        }
                        _ if rng.chance(30) => {
                            cp::obs_property_list_clear(p);
                            r.list_clear();
                        }
                        _ => {}
                    }
                }
                28 | 29 => {
                    let (n, d) = (rng.opt_text(), rng.opt_text());
                    let (cn, cd) = (CStrOpt::new(&n), CStrOpt::new(&d));
                    let fps = |rng: &mut Rng| (rng.below(240) as u32, 1 + rng.below(1001) as u32);
                    let (a, b) = (fps(rng), fps(rng));
                    let (ca, cb) =
                        (cp::Fps { numerator: a.0, denominator: a.1 }, cp::Fps { numerator: b.0, denominator: b.1 });
                    let (ra, rb) = (FramesPerSecond::new(a.0, a.1), FramesPerSecond::new(b.0, b.1));
                    if op == 28 {
                        let ci = cp::obs_property_frame_rate_option_add(p, cn.ptr(), cd.ptr());
                        assert_eq!(r.frame_rate_option_add(n.as_deref(), d.as_deref()).unwrap_or(usize::MAX), ci);
                        let ci = cp::obs_property_frame_rate_fps_range_add(p, ca, cb);
                        assert_eq!(r.frame_rate_fps_range_add(ra, rb).unwrap_or(usize::MAX), ci);
                    } else if r.frame_rate().is_some() {
                        let oi = rng.below(cp::obs_property_frame_rate_options_count(p) as u64 + 1) as usize;
                        cp::obs_property_frame_rate_option_insert(p, oi, cn.ptr(), cd.ptr());
                        r.frame_rate_option_insert(oi, n.as_deref(), d.as_deref());
                        let ri = rng.below(cp::obs_property_frame_rate_fps_ranges_count(p) as u64 + 1) as usize;
                        cp::obs_property_frame_rate_fps_range_insert(p, ri, ca, cb);
                        r.frame_rate_fps_range_insert(ri, ra, rb);
                    }
                }
                30 => match rng.below(4) {
                    0 => {
                        cp::obs_property_frame_rate_clear(p);
                        r.frame_rate_clear();
                    }
                    1 => {
                        cp::obs_property_frame_rate_options_clear(p);
                        r.frame_rate_options_clear();
                    }
                    2 => {
                        cp::obs_property_frame_rate_fps_ranges_clear(p);
                        r.frame_rate_fps_ranges_clear();
                    }
                    _ => {}
                },
                _ => {
                    // Rappel « modifié » qui note le nom de la propriété.
                    cp::bench_c_props_log_modified(p);
                    let log = log.clone();
                    r.set_modified_callback(move |_, name, _| {
                        let _ = write!(log.lock().unwrap(), "{name},");
                        true
                    });
                }
            }
        }
    }
}

#[test]
fn proprietes_identiques_au_c() {
    c::init();
    let scripts: u64 = std::env::var("PARITY_PROPS").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let (mut ops, mut callbacks) = (0, 0);
    for seed in 0..scripts {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5);
        let mut w = World {
            c: unsafe { cp::obs_properties_create() },
            r: Properties::new(),
            pending_c: unsafe { cp::obs_properties_create() },
            pending_r: Properties::new(),
            log: Arc::default(),
        };
        let mut history = Vec::new();
        for _ in 0..80 {
            history.push(w.step(&mut rng));
            ops += 1;
            let (rd, cd) = (rust_dump(&w.r), c_dump(w.c));
            assert!(rd == cd, "script {seed}, après {:?}\n--- rust\n{rd}--- c\n{cd}", history.last());
            let (rd, cd) = (rust_dump(&w.pending_r), c_dump(w.pending_c));
            assert!(rd == cd, "script {seed} (groupe en construction)\n--- rust\n{rd}--- c\n{cd}");
        }

        // Recherche par nom : même propriété trouvée (ordre de parcours).
        for name in NAMES {
            let cn = c::cstring(name);
            let cp_ = unsafe { cp::obs_properties_get(w.c, cn.as_ptr()) };
            let c_found = (!cp_.is_null()).then(|| unsafe {
                let d = cp::obs_property_description(cp_);
                let d =
                    if d.is_null() { "~".into() } else { std::ffi::CStr::from_ptr(d).to_string_lossy().into_owned() };
                (cp::obs_property_get_type(cp_), d)
            });
            let r_found = w.r.get(name).map(|p| (p.property_type().to_int(), s(p.description()).to_owned()));
            assert_eq!(r_found, c_found, "script {seed}, get({name})");
        }

        if std::env::var_os("PARITY_SHOW").is_some() && seed < 3 {
            eprintln!(
                "--- script {seed}
{}",
                rust_dump(&w.r)
            );
        }

        // Ordre des rappels de apply_settings.
        w.log.lock().unwrap().clear();
        w.r.apply_settings(&mut obs_data::Data::new());
        let c_log = unsafe { cp::take(cp::bench_c_props_apply_log(w.c)) };
        assert_eq!(*w.log.lock().unwrap(), c_log, "script {seed}, ordre des rappels");
        callbacks += c_log.matches(',').count();
    }
    eprintln!(
        "{scripts} scripts, {ops} opérations comparées au C après chacune, {callbacks} rappels dans le même ordre"
    );
    let groups = GROUPS_ATTACHED.load(std::sync::atomic::Ordering::Relaxed);
    eprintln!("{groups} groupes attachés");
    assert!(callbacks > scripts as usize && groups > scripts as usize, "trop peu de cas exercés");
}

#[test]
fn proprietes_des_bancs_d_essai_identiques() {
    use std::sync::atomic::{AtomicU64, Ordering};
    c::init();
    let count = Arc::new(AtomicU64::new(0));
    let mut r = obs_bench::props_fixture::build(&count);
    let mut cf = c::PropsFixture::build();
    let rd = rust_dump(&r);
    assert_eq!(rd, cf.dump());
    assert!(rd.lines().count() > 80, "{rd}");
    assert_eq!(obs_bench::props_fixture::lookup_all(&r), cf.lookup_all());

    let before = c::PropsFixture::modified_count();
    cf.apply_settings(&mut c::Data::new());
    r.apply_settings(&mut obs_data::Data::new());
    assert_eq!(c::PropsFixture::modified_count() - before, 5);
    assert_eq!(count.load(Ordering::Relaxed), 5);
}
