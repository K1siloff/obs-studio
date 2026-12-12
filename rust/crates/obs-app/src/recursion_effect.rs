//! Filtre « Recursion Effect » d'Exeldro (obs-recursion-effect 0.1.0,
//! `recursion-effect.c`) : à chaque image vidéo, l'image rendue il y a
//! « Délai » millisecondes est redessinée (décalée, mise à l'échelle,
//! tournée, atténuée par `render.effect` du module) sous la cible, ou
//! par-dessus en mode inversé : la cible laisse une traînée d'elle-même.
//! Les images rendues tournent dans une file de `délai / intervalle`
//! textures, comme le module ; « Reset Trigger » la vide quand la source
//! est montrée, cachée, activée, désactivée ou quand le filtre est
//! désactivé. Le rendu est dans `video_filters.rs`.

use crate::effect_3d::{IDENTITY, Stack, ortho, to_view_proj};
use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, Properties, PropertyContainer, TextType};
use obs_video::{Blend, EffectNode, FxTex, Node, TexId};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

pub const ID: &str = "recursion_effect_filter";
/// `RecursionEffect`
pub const NAME: &str = "Recursion Effect";

const PLUGIN_INFO: &str = "<a href=\"https://obsproject.com/forum/resources/recursion-effect.1008/\">Recursion Effect</a> (0.1.0) by <a href=\"https://www.exeldro.com\">Exeldro</a>";

pub const RESET_NONE: i64 = 0;
pub const RESET_SHOW: i64 = 1;
pub const RESET_HIDE: i64 = 2;
pub const RESET_ACTIVATE: i64 = 3;
pub const RESET_DEACTIVATE: i64 = 4;
pub const RESET_ENABLE: i64 = 5;

/// `RAD` de libobs : la constante est un `float`.
const RAD: f32 = 0.017_453_292;

/// Clé des pipelines de `render.effect`.
const KEY: u64 = 1 << 50;

/// `recursion_effect_defaults`
pub fn defaults(s: &mut Data) {
    s.set_default_double("scale_x", 1.0);
    s.set_default_double("scale_y", 1.0);
    s.set_default_double("alpha", 1.0);
}

/// `recursion_effect_properties` (libellés de `en-US.ini` mis en français).
pub fn properties() -> Properties {
    let mut p = Properties::new();
    if let Some(x) = p.add_int("delay_ms", "Délai", 1, 1000, 1) {
        x.int_set_suffix(Some("ms"));
    }
    p.add_float_slider("offset_x", "Décalage X", -1000.0, 1000.0, 1.0);
    p.add_float_slider("offset_y", "Décalage Y", -1000.0, 1000.0, 1.0);
    p.add_float_slider("scale_x", "Échelle X", 0.01, 10.0, 0.01);
    p.add_float_slider("scale_y", "Échelle Y", 0.01, 10.0, 0.01);
    p.add_float_slider("rotation", "Rotation", -360.0, 360.0, 1.0);
    p.add_float_slider("alpha", "Alpha", 0.001, 1.0, 0.001);
    p.add_bool("inversed", "Inversé");
    if let Some(l) = p.add_list("reset_trigger", "Remise à zéro", ComboType::List, ComboFormat::Int) {
        l.list_add_int("Aucune : pas de remise à zéro automatique", RESET_NONE);
        l.list_add_int("Montré : quand le filtre est affiché, où que ce soit", RESET_SHOW);
        l.list_add_int("Caché : quand le filtre n'est plus affiché nulle part", RESET_HIDE);
        l.list_add_int("Activé : quand le filtre passe dans le mixage final", RESET_ACTIVATE);
        l.list_add_int("Désactivé : quand le filtre quitte le mixage final", RESET_DEACTIVATE);
        l.list_add_int("Activation : quand l'œil devant le filtre est désactivé", RESET_ENABLE);
    }
    p.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    p
}

/// Réglages lus comme `recursion_effect_update`.
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub delay_ns: u64,
    pub offset: [f32; 2],
    pub scale: [f32; 2],
    pub rotation: f32,
    pub alpha: f32,
    pub inversed: bool,
    pub reset_trigger: i64,
}

impl Params {
    pub fn read(settings: &Data) -> Self {
        let mut s = settings.clone();
        defaults(&mut s);
        let d = s.get_int("delay_ms");
        let f = |k: &str| s.get_double(k) as f32;
        Self {
            delay_ns: (if d > 0 { d as u64 } else { 1 }).wrapping_mul(1_000_000),
            offset: [f("offset_x"), f("offset_y")],
            scale: [f("scale_x"), f("scale_y")],
            rotation: f("rotation"),
            alpha: f("alpha"),
            inversed: s.get_bool("inversed"),
            reset_trigger: s.get_int("reset_trigger"),
        }
    }
}

/// File d'images du filtre (`frames`, `render`) et cadence.
#[derive(Debug, Default)]
pub struct State {
    pub size: (u32, u32),
    pub interval_ns: u64,
    pub delay_ns: u64,
    /// Textures de la file, de la plus ancienne à la plus récente ; faux :
    /// jamais rendue (`gs_texrender_get_texture` nul).
    pub frames: VecDeque<(TexId, bool)>,
    /// `render` : texture où l'image suivante est rendue.
    pub render: Option<TexId>,
    /// Échéance de la prochaine image vidéo.
    pub next: Option<Instant>,
}

impl State {
    pub fn textures(&self) -> Vec<TexId> {
        self.frames.iter().map(|f| f.0).chain(self.render).collect()
    }
}

/// `update_interval` : nombre d'images de la file (au moins une).
pub fn frame_count(delay_ns: u64, interval_ns: u64) -> usize {
    ((delay_ns / interval_ns.max(1)) as usize).max(1)
}

/// `render.effect` du module, compilé une fois.
fn effect() -> Option<Arc<obs_video::effect::Effect>> {
    thread_local! {
        static FX: Option<Arc<obs_video::effect::Effect>> = {
            let text = include_str!("../data/recursion-effect/render.effect");
            match obs_video::effect::create(text, "render.effect", &|_| None) {
                Ok(e) => Some(Arc::new(e)),
                Err(e) => {
                    log::error!("recursion render.effect : {e}");
                    None
                }
            }
        };
    }
    FX.with(Clone::clone)
}

/// `gs_draw_sprite(tex, 0, cx, cy)` par la technique « Draw » de `effect`
/// sous la pile `st`, dans une cible `cx × cy`.
fn sprite(
    effect: Arc<obs_video::effect::Effect>,
    key: u64,
    image: FxTex,
    values: Vec<(String, Vec<u8>)>,
    size: (u32, u32),
    st: &Stack,
    blend: Blend,
) -> Option<Node> {
    let technique = effect.techniques.iter().position(|t| t.name == "Draw")?;
    let proj = ortho(0.0, size.0 as f32, 0.0, size.1 as f32, -100.0, 100.0);
    Some(Node::Effect(Box::new(EffectNode {
        effect,
        key,
        technique,
        pass: 0,
        values,
        textures: vec![("image".to_owned(), image, false)],
        xf: obs_scene::Affine2::IDENTITY,
        width: size.0 as f32,
        height: size.1 as f32,
        flip: 0,
        blend,
        srgb: false,
        view_proj: Some(to_view_proj(&st.0, &proj)),
    })))
}

/// Dessins de `recursion_effect_video_render` dans `render` (vidée) : la
/// cible (`obs_source_video_render`) et l'image d'il y a « Délai »
/// (`previous`, si elle a été rendue) décalée, mise à l'échelle, tournée,
/// multipliée par l'alpha ; la cible d'abord en mode inversé.
pub fn render(p: &Params, size: (u32, u32), previous: Option<TexId>, target: Vec<Node>) -> Vec<Node> {
    // SRCALPHA / INVSRCALPHA inversé, ONE / INVSRCALPHA sinon.
    let blend = if p.inversed {
        Blend::Funcs { enabled: true, src_c: 4, dst_c: 5, src_a: 4, dst_a: 5, op: 0 }
    } else {
        Blend::Funcs { enabled: true, src_c: 1, dst_c: 5, src_a: 1, dst_a: 5, op: 0 }
    };
    let target = crate::scripting_lua::gfx::base_effect(0).and_then(|fx| {
        let input = FxTex::Nodes { width: size.0, height: size.1, nodes: target };
        sprite(fx, crate::scripting_lua::gfx::fx_key(0), input, Vec::new(), size, &Stack(IDENTITY), blend)
    });
    let prev = previous.zip(effect()).and_then(|(tex, fx)| {
        let mut st = Stack(IDENTITY);
        st.translate(p.offset[0], p.offset[1], 0.0);
        st.scale(p.scale[0], p.scale[1], 1.0);
        st.rotate(0.0, 0.0, 1.0, p.rotation * RAD);
        let values = vec![("multiplier".to_owned(), p.alpha.to_le_bytes().to_vec())];
        sprite(fx, KEY, FxTex::Tex(tex), values, size, &st, blend)
    });
    if p.inversed { target.into_iter().chain(prev).collect() } else { prev.into_iter().chain(target).collect() }
}

impl crate::App {
    /// `recursion_effect_show`, `_hide`, `_activate`, `_deactivate` et la
    /// remise à zéro de `recursion_effect_tick` (filtre désactivé) : la
    /// file vidée selon « Reset Trigger » ; les files des filtres retirés
    /// libérées.
    pub(crate) fn recursion_tick(&mut self) {
        let Ok(l) = &self.loaded else { return };
        let list: Vec<(String, String, bool, i64)> = l
            .sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .flat_map(|s| {
                s.filters.iter().filter(|f| f.id == ID).map(|f| {
                    let mut d = f.settings.clone();
                    defaults(&mut d);
                    (s.uuid.clone(), f.uuid.clone(), f.enabled, d.get_int("reset_trigger"))
                })
            })
            .collect();
        if list.is_empty() && self.recursions.is_none() {
            return;
        }
        let (active, showing) = self.active_sets();
        let (active, showing): (std::collections::HashSet<String>, std::collections::HashSet<String>) =
            (active.into_iter().collect(), showing.into_iter().collect());
        let (pa, ps) = self.recursions.take().unwrap_or_else(|| (active.clone(), showing.clone()));
        let mut reset = Vec::new();
        for (parent, filter, enabled, trigger) in &list {
            let (a, b) = (active.contains(parent), pa.contains(parent));
            let (s, t) = (showing.contains(parent), ps.contains(parent));
            let fire = match *trigger {
                RESET_SHOW => s && !t,
                RESET_HIDE => !s && t,
                RESET_ACTIVATE => a && !b,
                RESET_DEACTIVATE => !a && b,
                RESET_ENABLE => !enabled,
                _ => false,
            };
            if fire {
                reset.push(filter.clone());
            }
        }
        self.recursions = Some((active, showing));
        let keep: std::collections::HashSet<String> = list.into_iter().map(|(_, f, _, _)| f).collect();
        if let Some(v) = self.video.as_mut() {
            v.recursion_sync(&keep, &reset);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Réglages, file, dessins dans l'ordre du module.
    #[test]
    fn reglages_et_dessins() {
        let p = Params::read(&Data::from_json("{}").unwrap());
        assert_eq!((p.delay_ns, p.scale, p.alpha, p.inversed), (1_000_000, [1.0, 1.0], 1.0, false));
        let p2 = Params::read(&Data::from_json(r#"{"delay_ms": 100, "offset_x": 20.0, "alpha": 0.5}"#).unwrap());
        assert_eq!((p2.delay_ns, p2.offset, p2.alpha), (100_000_000, [20.0, 0.0], 0.5));
        // 60 i/s : 100 ms = 6 images ; 1 ms : une seule.
        assert_eq!(frame_count(p2.delay_ns, 16_666_666), 6);
        assert_eq!(frame_count(p.delay_ns, 16_666_666), 1);
        // Sans image précédente : la cible seule ; puis l'image d'abord
        // (ONE / INVSRCALPHA), et la cible d'abord en mode inversé.
        assert_eq!(render(&p, (100, 100), None, Vec::new()).len(), 1);
        let nodes = render(&p2, (100, 100), Some(7), Vec::new());
        let Node::Effect(e) = &nodes[0] else { panic!() };
        assert!(matches!(e.textures[0].1, FxTex::Tex(7)) && e.key == KEY);
        assert_eq!(e.values[0].1, 0.5f32.to_le_bytes().to_vec());
        assert!(matches!(e.blend, Blend::Funcs { src_c: 1, dst_c: 5, .. }));
        let inv = Params { inversed: true, ..p2.clone() };
        let nodes = render(&inv, (100, 100), Some(7), Vec::new());
        let Node::Effect(e) = &nodes[1] else { panic!() };
        assert!(matches!(e.textures[0].1, FxTex::Tex(7)));
        assert!(matches!(e.blend, Blend::Funcs { src_c: 4, dst_c: 5, .. }));
        let props = properties();
        for k in ["delay_ms", "offset_x", "offset_y", "scale_x", "scale_y", "rotation", "alpha", "inversed"] {
            assert!(props.get(k).is_some(), "{k}");
        }
        assert!(props.get("reset_trigger").is_some());
    }
}
