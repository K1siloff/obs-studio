//! « Move Source Swap » de Move (`move-source-swap-filter.c`) : deux
//! éléments de la scène du filtre échangent leur place (position,
//! rotation, et, s'il faut étirer, échelle et cadre), leur rognage, et au
//! choix leur visibilité, leur ordre, leur sourdine (au début, à
//! mi-mouvement ou à la fin) et leur volume (en fondu). Le filtre laisse
//! passer l'image.

use super::*;

pub const SWAP_ID: &str = "move_source_swap_filter";
pub const SWAP_NAME: &str = "Move Source Swap";

pub const SWAP_NONE: u8 = 0;
pub const SWAP_START: u8 = 1;
pub const SWAP_END: u8 = 2;
pub const SWAP_MIDPOINT: u8 = 3;

/// `move_source_swap_defaults`
pub fn swap_defaults(s: &mut Data) {
    base_defaults(s);
    s.set_default_bool("custom_duration", true);
    s.set_default_int("easing_match", EASE_IN_OUT);
    s.set_default_int("easing_function_match", EASING_CUBIC);
    s.set_default_double("curve_match", 0.0);
}

/// `struct move_source_swap_info`
#[derive(Clone, Debug, Default)]
pub struct MoveSwap {
    /// Noms gardés seulement si la source existe (`source_changed`).
    pub source_name1: Option<String>,
    pub source_name2: Option<String>,
    /// Éléments trouvés dans la scène du filtre (identifiants).
    pub item1: Option<i64>,
    pub item2: Option<i64>,
    swap_order: u8,
    swap_visibility: u8,
    swap_mute: u8,
    swap_volume: bool,
    stretch: bool,
    curve: f32,
    pos1: Vec2,
    pos2: Vec2,
    rot1: f32,
    rot2: f32,
    scale1: Vec2,
    scale2: Vec2,
    bounds1: Vec2,
    bounds2: Vec2,
    crop1: Crop,
    crop2: Crop,
    volume1: f32,
    volume2: f32,
    width1: u32,
    width2: u32,
    height1: u32,
    height2: u32,
    canvas_width: u32,
    canvas_height: u32,
    midpoint: bool,
}

/// Les deux éléments et leurs sources, tels que la scène les montre.
struct Pair {
    canvas: Canvas,
    it1: SceneItem,
    src1: Source,
    pos1: usize,
    it2: SceneItem,
    src2: Source,
    pos2: usize,
}

/// `obs_sceneitem_set_crop` : rognage jamais négatif.
fn crop_of(v: f32) -> u32 {
    (v as i32).max(0) as u32
}

impl MoveFilters {
    fn sw(&mut self, i: usize) -> Option<&mut MoveSwap> {
        match &mut self.list[i].kind {
            Kind::Swap(s) => Some(s),
            _ => None,
        }
    }

    /// Les noms gardés des deux sources.
    pub(super) fn swap_names(&self, i: usize) -> [Option<String>; 2] {
        match &self.list[i].kind {
            Kind::Swap(s) => [s.source_name1.clone(), s.source_name2.clone()],
            _ => [None, None],
        }
    }

    /// `find_sceneitem` : les éléments de la scène, du bas vers le haut ;
    /// le premier qui porte le nom 1 (s'il manque), sinon le nom 2.
    fn swap_find(&mut self, w: &dyn World, i: usize) {
        let parent = self.list[i].parent.clone();
        let Some((_, items)) = w.scene(&parent) else { return };
        let Some(sw) = self.sw(i) else { return };
        for (it, src) in &items {
            if sw.item1.is_none() && sw.source_name1.as_deref() == Some(src.name.as_str()) {
                sw.item1 = Some(it.id);
            } else if sw.item2.is_none() && sw.source_name2.as_deref() == Some(src.name.as_str()) {
                sw.item2 = Some(it.id);
            } else {
                continue;
            }
            if sw.item1.is_some() && sw.item2.is_some() {
                break;
            }
        }
    }

    /// Les deux éléments, oubliés s'ils ont quitté la scène (`item_remove`).
    fn swap_pair(&mut self, w: &dyn World, i: usize) -> Option<Pair> {
        let parent = self.list[i].parent.clone();
        let scene = w.scene(&parent);
        let sw = self.sw(i)?;
        let find = |id: Option<i64>| {
            let (_, items) = scene.as_ref()?;
            let k = items.iter().position(|(it, _)| Some(it.id) == id)?;
            Some((items[k].0.clone(), items[k].1.clone(), k))
        };
        let a = find(sw.item1);
        let b = find(sw.item2);
        if a.is_none() {
            sw.item1 = None;
        }
        if b.is_none() {
            sw.item2 = None;
        }
        let ((it1, src1, pos1), (it2, src2, pos2)) = (a?, b?);
        Some(Pair { canvas: scene?.0, it1, src1, pos1, it2, src2, pos2 })
    }

    /// `move_source_swap_source_changed` : le nom n'est gardé que si la
    /// source existe ; l'élément est cherché de nouveau.
    fn swap_source_changed(&mut self, w: &dyn World, i: usize, second: bool, name: &str) {
        let exists = w.source_named(name).is_some();
        let Some(sw) = self.sw(i) else { return };
        let (slot, item) =
            if second { (&mut sw.source_name2, &mut sw.item2) } else { (&mut sw.source_name1, &mut sw.item1) };
        *slot = exists.then(|| name.to_owned());
        *item = None;
        if exists {
            self.swap_find(w, i);
        }
    }

    /// `move_source_swap_update`
    pub(super) fn swap_update(&mut self, w: &mut dyn World, i: usize) {
        let s = self.eff(i);
        for (second, key) in [(false, "source1"), (true, "source2")] {
            let name = s.get_string(key);
            let [n1, n2] = self.swap_names(i);
            let cur = if second { n2 } else { n1 };
            if cur.as_deref() != Some(name) {
                self.swap_source_changed(w, i, second, name);
            }
        }
        self.base_update(w, i, &s);
        let Some(sw) = self.sw(i) else { return };
        sw.swap_visibility = s.get_int("change_visibility") as u8;
        sw.curve = s.get_double("curve_match") as f32;
        sw.swap_order = s.get_int("change_order") as u8;
        sw.swap_mute = s.get_int("mute_action") as u8;
        sw.swap_volume = s.get_bool("audio_fade");
        sw.stretch = s.get_bool("stretch");
        if self.list[i].base.start_trigger == TRIGGER_LOAD {
            self.swap_start(w, i);
        }
    }

    /// Échange d'ordre, de visibilité et de sourdine prévu à ce moment.
    fn swap_at(&mut self, w: &mut dyn World, i: usize, when: u8) {
        let parent = self.list[i].parent.clone();
        let Some(p) = self.swap_pair(w, i) else { return };
        let Some(sw) = self.sw(i) else { return };
        let (order, vis, mute) = (sw.swap_order, sw.swap_visibility, sw.swap_mute);
        if order == when {
            let (o1, o2) = (p.pos1 as i64, p.pos2 as i64);
            if o1 < o2 {
                w.set_order(&parent, p.it2.id, Order::Position(o1));
                w.set_order(&parent, p.it1.id, Order::Position(o2));
            } else {
                w.set_order(&parent, p.it1.id, Order::Position(o2));
                w.set_order(&parent, p.it2.id, Order::Position(o1));
            }
        }
        if vis == when {
            let (v1, v2) = (p.it1.visible, p.it2.visible);
            if v1 != v2 {
                w.set_visible(&parent, p.it1.id, v2);
                w.set_visible(&parent, p.it2.id, v1);
            }
        }
        if mute == when {
            let muted = |u: &str| w.source(u).is_some_and(|s| s.muted);
            let (m1, m2) = (muted(&p.src1.uuid), muted(&p.src2.uuid));
            if m1 != m2 {
                w.set_muted(&p.src1.uuid, m2);
                w.set_muted(&p.src2.uuid, m1);
            }
        }
    }

    /// `move_source_swap_ended`
    fn swap_ended(&mut self, w: &mut dyn World, i: usize) {
        self.ended(w, i);
        self.swap_at(w, i, SWAP_END);
    }

    /// `move_source_swap_start`
    pub(super) fn swap_start(&mut self, w: &mut dyn World, i: usize) {
        let _ = self.swap_pair(w, i);
        let Some(sw) = self.sw(i) else { return };
        let missing =
            |item: Option<i64>, name: &Option<String>| item.is_none() && name.as_deref().is_some_and(|n| !n.is_empty());
        if missing(sw.item1, &sw.source_name1) || missing(sw.item2, &sw.source_name2) {
            self.swap_find(w, i);
        }
        if self.swap_pair(w, i).is_none() {
            self.list[i].base.moving = false;
            self.swap_ended(w, i);
            return;
        }
        if !self.start_internal(w, i) {
            return;
        }
        self.swap_at(w, i, SWAP_START);
        // Valeurs relues après les échanges.
        let Some(p) = self.swap_pair(w, i) else { return };
        let size = |u: &str| {
            let (w0, h0) = w.source_size(u);
            (w0.max(1), h0.max(1))
        };
        let (s1, s2) = (size(&p.src1.uuid), size(&p.src2.uuid));
        let vol = |u: &str| w.source(u).map_or(1.0, |s| s.volume);
        let (vol1, vol2) = (vol(&p.src1.uuid), vol(&p.src2.uuid));
        let Some(sw) = self.sw(i) else { return };
        sw.canvas_width = p.canvas.width;
        sw.canvas_height = p.canvas.height;
        (sw.pos1, sw.rot1, sw.scale1, sw.bounds1, sw.crop1) = item_values(&p.it1, p.canvas);
        (sw.pos2, sw.rot2, sw.scale2, sw.bounds2, sw.crop2) = item_values(&p.it2, p.canvas);
        (sw.volume1, sw.volume2) = (vol1, vol2);
        (sw.width1, sw.height1) = s1;
        (sw.width2, sw.height2) = s2;
        sw.midpoint = false;
    }

    /// `move_source_swap_tick`
    pub(super) fn swap_tick(&mut self, w: &mut dyn World, i: usize, seconds: f32) {
        let Some(t) = self.base_tick(w, i, seconds) else { return };
        if self.swap_pair(w, i).is_none() {
            self.list[i].base.moving = false;
            self.swap_ended(w, i);
            return;
        }
        let Some(sw) = self.sw(i) else { return };
        if !sw.midpoint && t >= 0.5 {
            sw.midpoint = true;
            self.swap_at(w, i, SWAP_MIDPOINT);
        }
        let parent = self.list[i].parent.clone();
        let Some(p) = self.swap_pair(w, i) else { return };
        let Some(sw) = self.sw(i) else { return };
        let sw = sw.clone();
        let ot = t.clamp(0.0, 1.0);
        if sw.swap_volume && sw.volume1 != sw.volume2 {
            w.set_volume(&p.src1.uuid, (1.0 - ot) * sw.volume1 + ot * sw.volume2);
            w.set_volume(&p.src2.uuid, (1.0 - ot) * sw.volume2 + ot * sw.volume1);
        }
        let (pos1, pos2) = if sw.curve != 0.0 {
            let diff_x = (sw.pos1.x - sw.pos2.x).abs();
            let diff_y = (sw.pos1.y - sw.pos2.y).abs();
            let mut c = Vec2::new(0.5 * sw.pos1.x + 0.5 * sw.pos2.x, 0.5 * sw.pos1.y + 0.5 * sw.pos2.y);
            if c.x >= sw.canvas_width as f32 / 2.0 {
                c.x += diff_y * sw.curve;
            } else {
                c.x -= diff_y * sw.curve;
            }
            if c.y >= sw.canvas_height as f32 / 2.0 {
                c.y += diff_x * sw.curve;
            } else {
                c.y -= diff_x * sw.curve;
            }
            let bz = |a: Vec2, b: Vec2| {
                Vec2::new(
                    crate::move_transition::bezier([a.x, c.x, b.x], t),
                    crate::move_transition::bezier([a.y, c.y, b.y], t),
                )
            };
            (bz(sw.pos1, sw.pos2), bz(sw.pos2, sw.pos1))
        } else {
            (
                Vec2::new((1.0 - t) * sw.pos1.x + t * sw.pos2.x, (1.0 - t) * sw.pos1.y + t * sw.pos2.y),
                Vec2::new((1.0 - t) * sw.pos2.x + t * sw.pos1.x, (1.0 - t) * sw.pos2.y + t * sw.pos1.y),
            )
        };
        let rot1 = (1.0 - t) * sw.rot1 + t * sw.rot2;
        let rot2 = (1.0 - t) * sw.rot2 + t * sw.rot1;
        let (w1, w2, h1, h2) = (sw.width1 as f32, sw.width2 as f32, sw.height1 as f32, sw.height2 as f32);
        let scale1 = Vec2::new(
            ((1.0 - t) * sw.scale1.x * w1 + t * sw.scale2.x * w2) / w1,
            ((1.0 - t) * sw.scale1.y * h1 + t * sw.scale2.y * h2) / h1,
        );
        let scale2 = Vec2::new(
            ((1.0 - t) * sw.scale2.x * w2 + t * sw.scale1.x * w1) / w2,
            ((1.0 - t) * sw.scale2.y * h2 + t * sw.scale1.y * h1) / h2,
        );
        // Le module calcule le cadre du premier sans jamais le poser.
        let bounds2 =
            Vec2::new((1.0 - t) * sw.bounds2.x + t * sw.bounds1.x, (1.0 - t) * sw.bounds2.y + t * sw.bounds1.y);
        let lerp = |a: u32, b: u32| crop_of((1.0 - ot) * a as f32 + ot * b as f32);
        let crop1 = Crop {
            left: lerp(sw.crop1.left, sw.crop2.left),
            top: lerp(sw.crop1.top, sw.crop2.top),
            right: lerp(sw.crop1.right, sw.crop2.right),
            bottom: lerp(sw.crop1.bottom, sw.crop2.bottom),
        };
        let crop2 = Crop {
            left: lerp(sw.crop2.left, sw.crop1.left),
            top: lerp(sw.crop2.top, sw.crop1.top),
            right: lerp(sw.crop2.right, sw.crop1.right),
            bottom: lerp(sw.crop2.bottom, sw.crop1.bottom),
        };
        let canvas = p.canvas;
        let stretch = sw.stretch;
        w.edit_item(&parent, p.it1.id, &mut |it| {
            it.pos = obs_scene::item::pos_from_absolute(pos1, canvas);
            it.rot = rot1;
            if stretch {
                it.scale = relative_scale(it, canvas, scale1);
            }
            it.crop = crop1;
        });
        w.edit_item(&parent, p.it2.id, &mut |it| {
            it.pos = obs_scene::item::pos_from_absolute(pos2, canvas);
            it.rot = rot2;
            if stretch {
                it.scale = relative_scale(it, canvas, scale2);
                it.bounds = obs_scene::item::size_from_absolute(bounds2, canvas);
            }
            it.crop = crop2;
        });
        if !self.list[i].base.moving {
            self.swap_ended(w, i);
        }
    }

    /// `move_source_swap_get_source` : un filtre des deux sources.
    pub(super) fn swap_alternative(&mut self, w: &dyn World, i: usize, name: &str) -> Option<(String, String)> {
        let parent = self.list[i].parent.clone();
        let (_, items) = w.scene(&parent)?;
        let (item1, item2) = match &self.list[i].kind {
            Kind::Swap(s) => (s.item1, s.item2),
            _ => return None,
        };
        for id in [item1, item2].into_iter().flatten() {
            let Some((_, src)) = items.iter().find(|(it, _)| it.id == id) else { continue };
            if let Some((u, _, fid)) = w.filters(&src.uuid).into_iter().find(|(_, n, _)| n == name) {
                return Some((u, fid));
            }
        }
        None
    }
}

/// `source_rename` : « source1 » et « source2 » suivent le nouveau nom.
pub fn swap_rename_in_settings(s: &mut Data, old: &str, new: &str) -> bool {
    let mut changed = false;
    for k in ["source1", "source2"] {
        let v = s.get_string(k);
        if !v.is_empty() && v == old {
            s.set_string(k, new);
            changed = true;
        }
    }
    changed
}

// ------------------------------------------------------- propriétés

/// Ce que montrent les propriétés de « Move Source Swap ».
#[derive(Clone, Debug, Default)]
pub struct SwapCtx {
    /// La source du filtre est une scène ou un groupe.
    pub scene: bool,
    /// Sources des éléments de la scène (`prop_list_add_sceneitem`).
    pub items: Vec<String>,
    /// Filtres de Move de la scène.
    pub parent_moves: Vec<String>,
    /// Pour chaque source de la scène : ses filtres de Move, son son.
    pub sources: Vec<(String, Vec<String>, bool)>,
    /// Noms gardés par le filtre à l'ouverture (`source_name1`,
    /// `source_name2`) ; vide : aucun.
    pub names: [String; 2],
    /// Toutes les sources qui ont du son (`OBS_SOURCE_AUDIO`).
    pub audio_sources: Vec<String>,
}

impl SwapCtx {
    fn of(&self, name: &str) -> Option<&(String, Vec<String>, bool)> {
        self.sources.iter().find(|(n, ..)| n == name)
    }

    fn moves(&self, names: &[&str]) -> Vec<String> {
        let mut v = self.parent_moves.clone();
        for n in names {
            if let Some((_, m, _)) = self.of(n) {
                v.extend(m.iter().cloned());
            }
        }
        v
    }

    /// Les deux éléments de la scène ont du son.
    fn audio(&self, a: &str, b: &str) -> bool {
        self.of(a).is_some_and(|x| x.2) && self.of(b).is_some_and(|x| x.2)
    }

    /// Les deux sources de ces noms ont du son (`obs_get_source_by_name`).
    fn audio_named(&self, a: &str, b: &str) -> bool {
        [a, b].iter().all(|n| self.audio_sources.iter().any(|x| x == n))
    }
}

fn set_moves(props: &mut Properties, key: &str, reverse: bool, moves: &[String]) {
    if let Some(p) = props.get_mut(key) {
        p.list_clear();
        p.list_add_string("Aucun", "");
        if reverse {
            p.list_add_string("Inverser", NEXT_MOVE_REVERSE);
        }
        for n in moves {
            p.list_add_string(n, n);
        }
    }
}

/// `move_source_swap_changed` : une des deux sources a changé depuis
/// l'ouverture ; listes des mouvements et bloc du son refaits.
fn swap_changed(props: &mut Properties, s: &Data, ctx: &SwapCtx) -> bool {
    let (n1, n2) = (s.get_string("source1"), s.get_string("source2"));
    // Comparé seulement à un nom gardé.
    let first = !ctx.names[0].is_empty() && n1 != ctx.names[0];
    let second = !ctx.names[1].is_empty() && n2 != ctx.names[1];
    if !first && !second {
        return false;
    }
    // Le module ne retient que le changement de la première, sinon de la
    // seconde.
    let (a, b) = if first { (n1, ctx.names[1].as_str()) } else { (ctx.names[0].as_str(), n2) };
    set_moves(props, "simultaneous_move", false, &ctx.moves(&[a]));
    set_moves(props, "next_move", true, &ctx.moves(&[a, b]));
    let audio = ctx.audio_named(n1, n2);
    if let Some(p) = props.get_mut("audio_action") {
        p.set_visible(audio);
    }
    true
}

/// `move_source_swap_properties`
pub fn swap_properties(ctx: Option<Arc<SwapCtx>>) -> Properties {
    let ctx = ctx.unwrap_or_default();
    let mut ppts = Properties::new();
    if !ctx.scene {
        if let Some(p) =
            ppts.add_text("warning", "Ce filtre ne marche que sur les scènes et les groupes", TextType::Info)
        {
            p.text_set_info_type(TextInfoType::Warning);
        }
        ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
        return ppts;
    }
    let mut g = Properties::new();
    for key in ["source1", "source2"] {
        if let Some(p) = g.add_list(key, "Source", ComboType::List, ComboFormat::String) {
            for n in &ctx.items {
                p.list_add_string(n, n);
            }
            let c = ctx.clone();
            p.set_modified_callback(move |props, _, s| swap_changed(props, s, &c));
        }
    }
    if let Some(p) = g.add_int("start_delay", "Délai de départ", 0, 10_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    let mut d = Properties::new();
    if let Some(p) = d.add_int("duration", "", 0, 10_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    g.add_group("custom_duration", "Durée personnalisée", GroupType::Checkable, d);
    if let Some(p) = g.add_int("end_delay", "Délai de fin", 0, 10_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    if let Some(p) = g.add_list("easing_match", "Accélération", ComboType::List, ComboFormat::Int) {
        add_easings(p);
    }
    if let Some(p) = g.add_list("easing_function_match", "Fonction d'accélération", ComboType::List, ComboFormat::Int)
    {
        add_easing_functions(p);
    }
    ppts.add_group("general", "Général", GroupType::Normal, g);

    let mut g = Properties::new();
    g.add_bool("stretch", "Étirer");
    g.add_float_slider("curve_match", "Courbe", -2.0, 2.0, 0.01);
    ppts.add_group("transform", "Transformation", GroupType::Normal, g);

    let swaps = |p: &mut obs_properties::Property| {
        for (n, v) in [
            ("Pas d'échange", SWAP_NONE),
            ("Échanger au début", SWAP_START),
            ("Échanger à la fin", SWAP_END),
            ("Échanger à mi-mouvement", SWAP_MIDPOINT),
        ] {
            p.list_add_int(n, i64::from(v));
        }
    };
    let mut g = Properties::new();
    if let Some(p) = g.add_list("change_visibility", "Visibilité", ComboType::List, ComboFormat::Int) {
        swaps(p);
    }
    if let Some(p) = g.add_list("change_order", "Ordre", ComboType::List, ComboFormat::Int) {
        swaps(p);
    }
    ppts.add_group("visibility_order", "Visibilité et ordre", GroupType::Normal, g);

    let (n1, n2) = (ctx.names[0].as_str(), ctx.names[1].as_str());
    let mut g = Properties::new();
    if let Some(p) = g.add_list("mute_action", "Sourdine", ComboType::List, ComboFormat::Int) {
        swaps(p);
    }
    g.add_bool("audio_fade", "Fondu du volume");
    if let Some(p) = ppts.add_group("audio_action", "Son", GroupType::Normal, g) {
        p.set_visible(ctx.audio(n1, n2));
    }

    let mut g = Properties::new();
    g.add_bool("enabled_match_moving", "Filtre activé seulement pendant le mouvement");
    if let Some(p) = g.add_list("start_trigger", "Déclencheur de départ", ComboType::List, ComboFormat::Int) {
        add_triggers(p, false, true);
        p.set_modified_callback(|props, _, s| {
            udp_visibility(props, s, "start_trigger", "start_trigger_udp_port", "start_trigger_udp_packet")
        });
    }
    ppts.add_int("start_trigger_udp_port", "Port UDP", 1, 65535, 1);
    ppts.add_text("start_trigger_udp_packet", "Paquet UDP", TextType::Default);
    if let Some(p) = g.add_list("stop_trigger", "Déclencheur d'arrêt", ComboType::List, ComboFormat::Int) {
        add_triggers(p, true, true);
        p.set_modified_callback(|props, _, s| {
            udp_visibility(props, s, "stop_trigger", "stop_trigger_udp_port", "stop_trigger_udp_packet")
        });
    }
    ppts.add_int("stop_trigger_udp_port", "Port UDP", 1, 65535, 1);
    ppts.add_text("stop_trigger_udp_packet", "Paquet UDP", TextType::Default);
    g.add_list("simultaneous_move", "Mouvement simultané", ComboType::List, ComboFormat::String);
    set_moves(&mut g, "simultaneous_move", false, &ctx.moves(&[n1, n2]));
    g.add_list("next_move", "Mouvement suivant", ComboType::List, ComboFormat::String);
    set_moves(&mut g, "next_move", true, &ctx.moves(&[n1, n2]));
    if let Some(p) = g.add_list("next_move_on", "Mouvement suivant lancé", ComboType::List, ComboFormat::Int) {
        p.list_add_int("À la fin du mouvement", NEXT_MOVE_ON_END);
        p.list_add_int("Par le raccourci", NEXT_MOVE_ON_HOTKEY);
    }
    g.add_button("move_source_start", "Démarrer", |_, _| true);
    ppts.add_group("actions", "Actions", GroupType::Normal, g);
    ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    ppts
}

/// Listes des propriétés d'un « Move Source Swap » posé sur `parent`.
pub fn swap_ctx(l: &crate::model::Loaded, parent: &str, settings: &Data) -> SwapCtx {
    const AUDIO: u32 = 1 << 1;
    let moves = |s: &Source| -> Vec<String> {
        s.filters.iter().filter(|f| is_move_filter(&f.id)).map(|f| f.name.clone()).collect()
    };
    let scene = l.scenes.iter().find(|(s, _)| s.uuid == parent);
    let srcs: Vec<&Source> =
        scene.map(|(_, sc)| sc.items.iter().filter_map(|it| l.source(&it.source_uuid)).collect()).unwrap_or_default();
    // Un nom gardé seulement si la source existe.
    let kept = |k: &str| {
        let n = settings.get_string(k);
        if l.sources.iter().any(|s| s.name == n) { n.to_owned() } else { String::new() }
    };
    SwapCtx {
        scene: scene.is_some(),
        items: srcs.iter().map(|s| s.name.clone()).collect(),
        parent_moves: l.source(parent).map(moves).unwrap_or_default(),
        sources: srcs
            .iter()
            .map(|s| {
                let flags = crate::ws_requests::output_flags(&s.versioned_id);
                (s.name.clone(), moves(s), flags & AUDIO != 0)
            })
            .collect(),
        names: [kept("source1"), kept("source2")],
        audio_sources: l
            .sources
            .iter()
            .filter(|s| crate::ws_requests::output_flags(&s.versioned_id) & AUDIO != 0)
            .map(|s| s.name.clone())
            .collect(),
    }
}

#[cfg(test)]
mod tests;
