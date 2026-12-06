//! Rendu de la transition Move (`move_video_render`, `render2_item`) :
//! les éléments sont appariés une fois, au départ de la transition
//! (`move_transition::plan`), puis chacun est dessiné à sa place du
//! moment, directement ou par une texture (rognage, filtre de mise à
//! l'échelle, mode de fusion), ou par sa propre transition.

use super::{Content, ProgSrc, STINGER, Video, transformed};
use crate::model::Loaded;
use crate::move_transition as mt;
use obs_data::Data;
use obs_scene::{Affine2, Source};
use obs_video::{Layer, Node};
use std::collections::{HashMap, HashSet};

/// Transition Move en cours : ses éléments, gardés d'une image à l'autre
/// comme dans le plugin (le rognage du cadre de l'image précédente sert
/// à la suivante).
pub(super) struct MovePlan {
    plan: mt::Plan,
    pub(super) seen: u64,
    /// Éléments dont le stinger a démarré.
    stingers: HashSet<usize>,
}

/// Une face de la transition.
#[derive(Clone)]
pub(super) enum MoveSrc {
    /// Ce que montre le programme : une scène ou sa copie privée.
    Prog(ProgSrc),
    /// Une source (une scène s'y voit par ses éléments).
    Source(Box<Source>),
}

/// Transition propre à un élément (`item->transition`).
struct Sub {
    id: String,
    settings: Data,
    a: Option<Source>,
    b: Option<Source>,
    scale: i64,
    flips: (bool, bool),
}

impl Video {
    /// Éléments d'une face, et les sources de sa copie privée.
    fn move_view(
        &mut self,
        l: &Loaded,
        s: &MoveSrc,
        depth: usize,
    ) -> Option<(mt::View, Option<HashMap<String, Source>>)> {
        match s {
            MoveSrc::Prog(p) => {
                let (src, scene) = l.scenes.iter().find(|(s, _)| s.uuid == p.uuid)?;
                let over = p.dup.as_ref().and_then(|d| d.sources.clone());
                let scene = p.dup.as_ref().map_or(scene, |d| &d.scene);
                let cx = mt::Ctx { l, over: over.as_ref() };
                let items = cx.items_in(src, scene);
                let c = scene.canvas(l.base);
                Some((mt::View { source: src.clone(), items: Some(items), size: (c.width, c.height) }, over))
            }
            MoveSrc::Source(src) => {
                if let Some((s, scene)) = l.scenes.iter().find(|(s, _)| s.uuid == src.uuid) {
                    let cx = mt::Ctx { l, over: None };
                    let c = scene.canvas(l.base);
                    let items = cx.items_in(s, scene);
                    return Some((
                        mt::View { source: (**src).clone(), items: Some(items), size: (c.width, c.height) },
                        None,
                    ));
                }
                let (size, _) = self.content(l, src, depth)?;
                Some((mt::View { source: (**src).clone(), items: None, size }, None))
            }
        }
    }

    /// Une face entière, placée dans la transition
    /// (`obs_transition_video_render_direct`).
    fn move_side_nodes(
        &mut self,
        l: &Loaded,
        s: &MoveSrc,
        size: (u32, u32),
        scale_type: i64,
        depth: usize,
    ) -> Option<Vec<Node>> {
        let (src_size, nodes) = match s {
            MoveSrc::Prog(p) => {
                let (_, scene) = l.scenes.iter().find(|(s, _)| s.uuid == p.uuid)?;
                let c = p.dup.as_ref().map_or(scene, |d| &d.scene).canvas(l.base);
                ((c.width, c.height), self.prog_nodes(l, &Some(p.clone()))?)
            }
            MoveSrc::Source(src) => self.content(l, src, depth)?,
        };
        let m = mt::transition_matrix(size, src_size, scale_type)?;
        Some(transformed(nodes, &m))
    }

    /// `move_video_render` : `key` désigne cette transition lancée (son
    /// appariement est gardé sous cette clé tant qu'elle est rendue),
    /// `size` sa taille, `scale_type` la place de A et B quand elle ne
    /// joue pas (`t` hors de [0, 1[).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn move_nodes(
        &mut self,
        l: &Loaded,
        depth: usize,
        settings: &Data,
        key: &str,
        t: f32,
        size: (u32, u32),
        scale_type: i64,
        a: Option<MoveSrc>,
        b: Option<MoveSrc>,
        flips: (bool, bool),
    ) -> Vec<Node> {
        if !(0.0..1.0).contains(&t) || depth >= 16 {
            let side = if t <= 0.5 { a } else { b };
            return side.and_then(|s| self.move_side_nodes(l, &s, size, scale_type, depth)).unwrap_or_default();
        }
        let st = mt::Settings::read(settings);
        if !self.move_plans.contains_key(key) {
            let va = a.as_ref().and_then(|s| self.move_view(l, s, depth));
            let vb = b.as_ref().and_then(|s| self.move_view(l, s, depth));
            let over = va.as_ref().and_then(|v| v.1.as_ref()).or_else(|| vb.as_ref().and_then(|v| v.1.as_ref()));
            let cx = mt::Ctx { l, over };
            let plan = mt::plan(&cx, &st, va.as_ref().map(|v| &v.0), vb.as_ref().map(|v| &v.0), flips);
            self.move_events.extend(mt::filter_events(&plan, va.as_ref().map(|v| &v.0), vb.as_ref().map(|v| &v.0)));
            self.move_plans.insert(key.to_owned(), MovePlan { plan, seen: self.frame, stingers: HashSet::new() });
        }
        let Some(mut mp) = self.move_plans.remove(key) else { return Vec::new() };
        mp.seen = self.frame;
        let order = if (t as f64) * 100.0 < st.switch_percentage as f64 {
            mp.plan.order_a.clone()
        } else {
            mp.plan.order_b.clone()
        };
        let mut out = Vec::new();
        for i in order {
            out.extend(self.move_item_nodes(l, depth, settings, key, i, &mut mp, t, size));
        }
        self.move_plans.insert(key.to_owned(), mp);
        out
    }

    /// Transition propre à l'élément `item` (début de `render2_item`).
    fn move_sub(l: &Loaded, settings: &Data, item: &mt::MoveItem) -> Option<Sub> {
        let def = |name: &Option<String>| name.as_deref().and_then(|n| crate::scene_transition::definition(l, n));
        match (&item.a, &item.b) {
            (Some(a), Some(b)) => {
                let (id, settings, flips) = if item.move_scene {
                    // Le Move lui-même, pour les éléments des deux scènes.
                    (mt::ID.to_owned(), settings.clone(), (item.flip_h, item.flip_v))
                } else {
                    let (id, s) = def(&item.transition_name)?;
                    (id, s, (false, false))
                };
                Some(Sub {
                    id,
                    settings,
                    a: Some(a.source.clone()),
                    b: Some(b.source.clone()),
                    scale: item.transition_scale,
                    flips,
                })
            }
            (a, b) if item.move_scene => {
                let src = a.as_ref().or(b.as_ref())?.source.clone();
                let (id, settings) = def(&item.transition_name)?;
                Some(Sub {
                    id,
                    settings,
                    a: Some(src.clone()),
                    b: Some(src),
                    scale: item.transition_scale,
                    flips: (false, false),
                })
            }
            (Some(a), None) => {
                let (id, settings) = def(&item.transition_name)?;
                Some(Sub {
                    id,
                    settings,
                    a: Some(a.source.clone()),
                    b: None,
                    scale: mt::SCALE_ASPECT,
                    flips: (false, false),
                })
            }
            (None, Some(b)) => {
                let (id, settings) = def(&item.transition_name)?;
                Some(Sub {
                    id,
                    settings,
                    a: None,
                    b: Some(b.source.clone()),
                    scale: mt::SCALE_ASPECT,
                    flips: (false, false),
                })
            }
            (None, None) => None,
        }
    }

    /// `render2_item`
    #[allow(clippy::too_many_arguments)]
    fn move_item_nodes(
        &mut self,
        l: &Loaded,
        depth: usize,
        settings: &Data,
        key: &str,
        i: usize,
        mp: &mut MovePlan,
        t: f32,
        size: (u32, u32),
    ) -> Vec<Node> {
        let item = &mp.plan.items[i];
        let (sa, sb) = (item.a.as_ref().map(|a| a.source.clone()), item.b.as_ref().map(|b| b.source.clone()));
        let sub = Self::move_sub(l, settings, item);
        let ca: Option<Content> = sa.and_then(|s| self.content(l, &s, depth));
        let cb: Option<Content> = sb.and_then(|s| self.content(l, &s, depth));
        let Some(f) = mt::frame(
            &mut mp.plan.items[i],
            t,
            size,
            ca.as_ref().map(|c| c.0),
            cb.as_ref().map(|c| c.0),
            sub.is_some(),
        ) else {
            return Vec::new();
        };
        let nodes = match sub {
            Some(sub) => self.move_sub_nodes(l, depth, key, i, mp, sub, f.ot, f.size),
            None => match if f.use_b { cb } else { ca } {
                Some((_, n)) => n,
                None => return Vec::new(),
            },
        };
        match f.texture {
            Some(((w, h), (ox, oy))) => {
                if w == 0 || h == 0 {
                    return Vec::new();
                }
                let shift = Affine2 { tx: -ox, ty: -oy, ..Affine2::IDENTITY };
                vec![Node::Layer(Box::new(Layer {
                    xf: f.xf,
                    width: w,
                    height: h,
                    children: transformed(nodes, &shift),
                    scale: f.scale_filter,
                    output_scale: f.output_scale,
                    blend: f.blend,
                    srgb: f.srgb,
                }))]
            }
            None => transformed(nodes, &f.xf),
        }
    }

    /// Dessin de la transition d'un élément, à sa taille, au temps `ot`
    /// (`obs_transition_set_manual_time`).
    #[allow(clippy::too_many_arguments)]
    fn move_sub_nodes(
        &mut self,
        l: &Loaded,
        depth: usize,
        key: &str,
        i: usize,
        mp: &mut MovePlan,
        sub: Sub,
        ot: f32,
        size: (u32, u32),
    ) -> Vec<Node> {
        if sub.id == mt::ID {
            let k = format!("{key}/{i}");
            return self.move_nodes(
                l,
                depth + 1,
                &sub.settings,
                &k,
                ot,
                size,
                sub.scale,
                sub.a.map(|s| MoveSrc::Source(Box::new(s))),
                sub.b.map(|s| MoveSrc::Source(Box::new(s))),
                sub.flips,
            );
        }
        let a = sub.a.and_then(|s| self.move_side_nodes(l, &MoveSrc::Source(Box::new(s)), size, sub.scale, depth));
        let b = sub.b.and_then(|s| self.move_side_nodes(l, &MoveSrc::Source(Box::new(s)), size, sub.scale, depth));
        let sk = (sub.id == STINGER).then(|| {
            let k = format!("m\u{0}{key}/{i}");
            if mp.stingers.insert(i) {
                self.stinger_begin(&k, "Move", &sub.settings, false);
            } else {
                self.ensure_stinger(&k, "Move", &sub.settings, false);
            }
            k
        });
        self.transition_nodes(l, depth + 1, &sub.id, &sub.settings, sk.as_deref(), ot, size, a, b)
    }
}
