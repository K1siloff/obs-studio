//! Sources dont le type vient d'un script Lua (`obs_register_source`) :
//! une instance par source de la collection, avec les rappels de
//! `obs-scripting-lua-source.c` aux moments de libobs (`create` puis
//! `load` au chargement de la collection, `update` à chaque changement de
//! réglages, `show` / `activate` / `deactivate` / `hide`, `video_tick` et
//! `video_render` à chaque image, `save` à l'enregistrement, `destroy`).
//!
//! Les réglages passés au script sont ceux de la source au-dessus des
//! valeurs par défaut du type (`get_defaults`) ; ce que le script y écrit
//! est gardé dans la collection, comme l'objet de réglages d'OBS.
//!
//! Les filtres d'un type de script (`OBS_SOURCE_TYPE_FILTER`) vivent de
//! même, actifs et affichés avec leur source ; leur `video_render` est
//! appelé avec la taille de leur cible à l'image précédente, et ce qu'il
//! dessine remplace la cible dans la chaîne de filtres
//! (`video_filters.rs`).

use crate::App;
use crate::scripting_lua::gfx::{self as sg, LEffect, SrcDef};
use crate::scripting_lua::{self as sl, LData, LProps, LSource, St};
use obs_data::Data;
use obs_platform::lua::mlua::{IntoLuaMulti, Lua, Value};
use obs_scene::Source;
use std::collections::HashMap;

const CUSTOM_DRAW: u32 = 1 << 3;
const SRGB: u32 = 1 << 15;

/// `struct obs_lua_data` : une source d'un type de script.
pub(crate) struct Inst {
    uid: u64,
    id: &'static str,
    /// Valeur rendue par `create` (`NULL` en C quand elle est `nil`).
    data: Option<Value>,
    /// Réglages posés de la source au dernier `create` ou `update`.
    user: String,
    active: bool,
    showing: bool,
    /// Source d'un filtre.
    parent: Option<String>,
}

/// Une source ou un filtre de la collection d'un type de script.
pub(crate) struct Obj {
    pub uuid: String,
    pub id: String,
    pub settings: Data,
    pub enabled: bool,
    /// Source d'un filtre.
    pub parent: Option<String>,
}

/// `lua_tointeger` converti en `uint32_t`.
fn lua_u32(v: Option<Value>) -> u32 {
    match v {
        Some(Value::Integer(n)) => n as u32,
        Some(Value::Number(n)) => n as i64 as u32,
        Some(Value::String(s)) => {
            s.to_str().ok().and_then(|s| s.trim().parse::<f64>().ok()).map_or(0, |n| n as i64 as u32)
        }
        _ => 0,
    }
}

/// Valeurs posées seulement (sans celles par défaut).
fn user_values(d: &Data) -> Data {
    Data::from_json(&d.to_json()).unwrap_or_default()
}

impl App {
    /// Type actif, son script et ses rappels.
    fn source_def(&self, id: &str) -> Option<(u64, Lua, SrcDef)> {
        let uid = sg::script_type(id)?.owner?;
        let lua = self.script_lua(uid)?;
        let def = lua.app_data_ref::<St>()?.sources.iter().rev().find(|d| d.id == id)?.clone();
        Some((uid, lua, def))
    }

    /// Un rappel du type (`call_func`), erreurs au journal du script.
    fn src_call(&mut self, lua: &Lua, def: &SrcDef, name: &str, args: impl IntoLuaMulti) -> Option<Value> {
        let f = def.f(name)?;
        self.in_scope(lua, |l| sl::call::<Value>(l, &f, args, name, def.name))
    }

    /// `obs_source_get_settings` : valeurs par défaut du type
    /// (`get_defaults`) sous celles de la source.
    fn source_settings(&mut self, lua: &Lua, def: &SrcDef, user: &Data) -> LData {
        let ld = LData::new(Data::new());
        self.src_call(lua, def, "get_defaults", ld.clone());
        ld.with(|d| d.apply(user));
        ld
    }

    /// `obs_get_source_defaults` d'un type de script.
    pub(crate) fn script_type_defaults(&mut self, id: &str) -> Option<Data> {
        let (_, lua, def) = self.source_def(id)?;
        Some(self.source_settings(&lua, &def, &Data::new()).get())
    }

    /// Sources et filtres de la collection dont le type vient d'un script.
    pub(crate) fn script_objects(&self) -> Vec<Obj> {
        let Ok(l) = &self.loaded else { return Vec::new() };
        let types = sg::script_types();
        let is = |id: &str| types.iter().any(|t| t.id == id);
        let mut out: Vec<Obj> = Vec::new();
        let all = l.sources.iter().chain(l.scenes.iter().map(|(s, _)| s)).chain(l.globals.iter().map(|(_, s)| s));
        let mut seen = std::collections::HashSet::new();
        for s in all {
            if !seen.insert(s.uuid.as_str()) {
                continue;
            }
            if is(&s.id) {
                out.push(Obj {
                    uuid: s.uuid.clone(),
                    id: s.id.clone(),
                    settings: s.settings.clone(),
                    enabled: s.enabled,
                    parent: None,
                });
            }
            for f in s.filters.iter().filter(|f| is(&f.id)) {
                out.push(Obj {
                    uuid: f.uuid.clone(),
                    id: f.id.clone(),
                    settings: f.settings.clone(),
                    enabled: f.enabled,
                    parent: Some(s.uuid.clone()),
                });
            }
        }
        out
    }

    /// Source ou filtre de la collection, et la source d'un filtre.
    fn script_object(&self, uuid: &str) -> Option<(Source, Option<String>)> {
        let l = self.loaded.as_ref().ok()?;
        let all = l.sources.iter().chain(l.scenes.iter().map(|(s, _)| s)).chain(l.globals.iter().map(|(_, s)| s));
        for s in all {
            if s.uuid == uuid {
                return Some((s.clone(), None));
            }
            if let Some(f) = s.filters.iter().find(|f| f.uuid == uuid) {
                return Some((f.clone(), Some(s.uuid.clone())));
            }
        }
        None
    }

    /// Filtre d'un type de script de la collection ?
    pub(crate) fn is_script_filter(&self, uuid: &str) -> bool {
        self.script_object(uuid).is_some_and(|(_, parent)| parent.is_some())
    }

    /// Ce que le script a écrit dans les réglages part dans la collection.
    fn source_write_back(&mut self, uuid: &str, parent: Option<&str>, before: &Data, settings: &LData) -> Data {
        let after = user_values(&settings.get());
        if after != *before
            && let Some(doc) = self.doc.as_mut()
            && match parent {
                Some(p) => doc.edit_filter_quiet(p, uuid, |s| *s = after.clone()),
                None => doc.edit_source_quiet(uuid, |s| s.settings = after.clone()),
            }
        {
            self.refresh();
        }
        after
    }

    /// Textures demandées par les scripts depuis la dernière image.
    pub(crate) fn script_gfx_flush(&mut self) {
        let mut work = Vec::new();
        for s in &self.scripts.list {
            if let Some(lua) = &s.lua
                && let Some(mut st) = lua.app_data_mut::<St>()
                && (!st.gfx.uploads.is_empty() || !st.gfx.frees.is_empty())
            {
                work.push((std::mem::take(&mut st.gfx.uploads), std::mem::take(&mut st.gfx.frees)));
            }
        }
        let Some(v) = self.video.as_mut() else { return };
        for (uploads, frees) in work {
            for id in frees {
                v.script_free(id);
            }
            for (id, w, h, rgba) in uploads {
                v.script_upload(id, w, h, &rgba);
            }
        }
    }

    /// `obs_source_create` d'une source d'un type de script ; `load` :
    /// source lue avec la collection (`obs_source_load2`).
    fn script_source_create(&mut self, o: &Obj, load: bool) {
        let Some((uid, lua, def)) = self.source_def(&o.id) else { return };
        let settings = self.source_settings(&lua, &def, &o.settings);
        let data =
            self.src_call(&lua, &def, "create", (settings.clone(), LSource(o.uuid.clone()))).filter(|v| !v.is_nil());
        if load && let Some(d) = &data {
            self.src_call(&lua, &def, "load", (d.clone(), settings.clone()));
        }
        let after = self.source_write_back(&o.uuid, o.parent.as_deref(), &o.settings, &settings);
        self.scripts.insts.insert(
            o.uuid.clone(),
            Inst {
                uid,
                id: def.id,
                data,
                user: after.to_json(),
                active: false,
                showing: false,
                parent: o.parent.clone(),
            },
        );
    }

    /// `obs_source_update` quand les réglages de la source ont changé.
    pub(crate) fn script_source_update_if_changed(&mut self, uuid: &str, user: &Data) {
        let Some(i) = self.scripts.insts.get(uuid) else { return };
        let json = user.to_json();
        if i.user == json {
            return;
        }
        let (id, data, parent) = (i.id, i.data.clone(), i.parent.clone());
        if let Some(i) = self.scripts.insts.get_mut(uuid) {
            i.user = json;
        }
        let (Some(data), Some((_, lua, def))) = (data, self.source_def(id)) else { return };
        let settings = self.source_settings(&lua, &def, user);
        self.src_call(&lua, &def, "update", (data, settings.clone()));
        let after = self.source_write_back(uuid, parent.as_deref(), user, &settings);
        if let Some(i) = self.scripts.insts.get_mut(uuid) {
            i.user = after.to_json();
        }
    }

    /// `obs_source_destroy`
    fn script_source_destroy(&mut self, uuid: &str) {
        let Some(i) = self.scripts.insts.remove(uuid) else { return };
        if matches!(&self.scripts.source_props, Some((u, _)) if u == uuid) {
            self.scripts.source_props = None;
        }
        let Some(data) = i.data else { return };
        if let Some((_, lua, def)) = self.source_def(i.id) {
            self.src_call(&lua, &def, "destroy", data);
        }
    }

    /// Rappel sans réglages (`activate`, `deactivate`, `show`, `hide`).
    fn script_source_void(&mut self, uuid: &str, name: &str) {
        let Some(i) = self.scripts.insts.get(uuid) else { return };
        let (Some(data), Some((_, lua, def))) = (i.data.clone(), self.source_def(i.id)) else { return };
        self.src_call(&lua, &def, name, data);
    }

    /// `obs_source_video_render` : taille (`get_width`, `get_height`) et
    /// dessins de `video_render` ; un filtre dessine avec la taille de sa
    /// cible.
    pub(crate) fn script_source_render(&mut self, uuid: &str) -> Option<((u32, u32), Vec<obs_video::Node>)> {
        let i = self.scripts.insts.get(uuid)?;
        let data = i.data.clone()?;
        let filter = i.parent.is_some();
        let (_, lua, def) = self.source_def(i.id)?;
        let w = lua_u32(self.src_call(&lua, &def, "get_width", data.clone()));
        let h = lua_u32(self.src_call(&lua, &def, "get_height", data.clone()));
        let input =
            filter.then(|| self.video.as_ref().and_then(|v| v.filter_inputs.get(uuid).copied()).unwrap_or((0, 0)));
        let Some(f) = def.f("video_render") else { return Some(((w, h), Vec::new())) };
        let custom = def.flags & CUSTOM_DRAW != 0;
        // Sans `OBS_SOURCE_CUSTOM_DRAW`, l'effet par défaut est déjà ouvert
        // (`obs_source_default_render`) et passé au script ; un filtre
        // reçoit `gs_get_effect()`, aucun à ce moment.
        let pre = (!custom && !filter).then_some(sg::EFFECT_DEFAULT);
        // Cible du filtre : le filtre d'avant dans la chaîne, sinon la source.
        let target = self.scripts.insts.get(uuid).and_then(|i| i.parent.clone()).and_then(|p| {
            let (ps, _) = self.script_object(&p)?;
            let k = ps.filters.iter().position(|f| f.uuid == uuid)?;
            Some(if k > 0 { ps.filters[k - 1].uuid.clone() } else { ps.uuid.clone() })
        });
        {
            let mut st = lua.app_data_mut::<St>()?;
            st.gfx.begin(def.flags & SRGB != 0, pre, (w, h), input);
            st.gfx.set_filter_target(target);
        }
        let effect = match pre {
            Some(e) => Value::UserData(lua.create_userdata(LEffect(e)).ok()?),
            None => Value::Nil,
        };
        self.in_scope(&lua, |l| sl::call::<()>(l, &f, (data, effect), "video_render", def.name));
        let (nodes, refs) = {
            let mut st = lua.app_data_mut::<St>()?;
            (st.gfx.end(), std::mem::take(&mut st.gfx.refs))
        };
        self.scripts.frame_refs.insert(uuid.to_owned(), refs);
        Some(((w, h), nodes))
    }

    /// Une image : instances créées, détruites et mises à jour selon la
    /// collection, activées et affichées comme leurs scènes, puis
    /// `video_tick` et `video_render`.
    pub(crate) fn script_sources_frame(&mut self, seconds: f32) {
        self.script_gfx_flush();
        let srcs = self.script_objects();
        if srcs.is_empty() && self.scripts.insts.is_empty() {
            self.scripts.loading_sources = false;
            if let Some(v) = self.video.as_mut() {
                if !v.script_frames.is_empty() {
                    v.script_frames.clear();
                }
                if !v.script_filter_frames.is_empty() {
                    v.script_filter_frames.clear();
                }
            }
            return;
        }
        // Sources supprimées, types désactivés ou repris par un autre script.
        let gone: Vec<String> = self
            .scripts
            .insts
            .iter()
            .filter(|(u, i)| {
                !srcs.iter().any(|o| o.uuid == **u && o.id == i.id)
                    || sg::script_type(i.id).and_then(|t| t.owner) != Some(i.uid)
            })
            .map(|(u, _)| u.clone())
            .collect();
        for u in gone {
            self.script_source_destroy(&u);
        }
        let loading = std::mem::take(&mut self.scripts.loading_sources);
        for o in &srcs {
            if self.scripts.insts.contains_key(&o.uuid) {
                self.script_source_update_if_changed(&o.uuid, &o.settings);
            } else {
                self.script_source_create(o, loading);
            }
        }
        // `show` puis `activate`, `deactivate` puis `hide` ; un filtre suit
        // sa source.
        let (active, showing) = self.active_sets();
        let mut uuids: Vec<String> = self.scripts.insts.keys().cloned().collect();
        uuids.sort();
        for u in &uuids {
            let Some(i) = self.scripts.insts.get(u) else { continue };
            let (was_sh, was_ac) = (i.showing, i.active);
            let of = i.parent.as_ref().unwrap_or(u);
            let (sh, ac) = (showing.contains(of), active.contains(of));
            if let Some(i) = self.scripts.insts.get_mut(u) {
                (i.showing, i.active) = (sh, ac);
            }
            if sh && !was_sh {
                self.script_source_void(u, "show");
            }
            if ac && !was_ac {
                self.script_source_void(u, "activate");
            }
            if !ac && was_ac {
                self.script_source_void(u, "deactivate");
            }
            if !sh && was_sh {
                self.script_source_void(u, "hide");
            }
        }
        for u in &uuids {
            let Some(i) = self.scripts.insts.get(u) else { continue };
            let (Some(data), Some((_, lua, def))) = (i.data.clone(), self.source_def(i.id)) else { continue };
            self.src_call(&lua, &def, "video_tick", (data, f64::from(seconds)));
        }
        let mut frames = HashMap::new();
        let mut filter_frames = HashMap::new();
        for u in &uuids {
            let Some(i) = self.scripts.insts.get(u) else { continue };
            if i.parent.is_none() {
                if let Some(f) = self.script_source_render(u) {
                    frames.insert(u.clone(), f);
                }
                continue;
            }
            // Filtre actif d'une source affichée.
            if !i.showing || !srcs.iter().any(|o| o.uuid == *u && o.enabled) {
                continue;
            }
            if let Some(f) = self.script_source_render(u) {
                filter_frames.insert(u.clone(), f);
            }
        }
        self.script_gfx_flush();
        let refs = std::mem::take(&mut self.scripts.frame_refs);
        if let Some(v) = self.video.as_mut() {
            v.script_frames = frames;
            v.script_filter_frames = filter_frames;
            v.script_refs = refs;
        }
    }

    /// `obs_source_save` des sources de scripts avant l'enregistrement.
    pub(crate) fn script_sources_save(&mut self) {
        let list = self.script_objects();
        for o in list {
            let Some(i) = self.scripts.insts.get(&o.uuid) else { continue };
            let (Some(data), Some((_, lua, def))) = (i.data.clone(), self.source_def(i.id)) else { continue };
            if def.f("save").is_none() {
                continue;
            }
            let (uuid, user) = (o.uuid, o.settings);
            let settings = self.source_settings(&lua, &def, &user);
            self.src_call(&lua, &def, "save", (data, settings.clone()));
            let after = self.source_write_back(&uuid, o.parent.as_deref(), &user, &settings);
            if let Some(i) = self.scripts.insts.get_mut(&uuid) {
                i.user = after.to_json();
            }
        }
    }

    /// `undef_lua_script_sources` au déchargement d'un script : ses
    /// sources sont détruites, ses types désactivés, ses textures rendues.
    pub(crate) fn script_sources_undef(&mut self, lua: &Lua, uid: u64) {
        let defs: Vec<SrcDef> = lua.app_data_ref::<St>().map(|s| s.sources.clone()).unwrap_or_default();
        let mine: Vec<String> =
            self.scripts.insts.iter().filter(|(_, i)| i.uid == uid).map(|(u, _)| u.clone()).collect();
        for u in mine {
            let Some(i) = self.scripts.insts.remove(&u) else { continue };
            if matches!(&self.scripts.source_props, Some((p, _)) if *p == u) {
                self.scripts.source_props = None;
            }
            if let (Some(data), Some(def)) = (i.data, defs.iter().rev().find(|d| d.id == i.id)) {
                self.src_call(lua, def, "destroy", data);
            }
        }
        sg::disable_types(uid);
        let textures: Vec<obs_video::TexId> = lua
            .app_data_mut::<St>()
            .map(|mut s| {
                let g = &mut s.gfx;
                g.uploads.clear();
                let mut v: Vec<obs_video::TexId> = std::mem::take(&mut g.frees);
                v.extend(g.textures.drain());
                v
            })
            .unwrap_or_default();
        if let Some(v) = self.video.as_mut() {
            for id in textures {
                v.script_free(id);
            }
        }
    }

    /// Propriétés d'une source d'un type de script pour sa fenêtre :
    /// `get_properties` une fois à l'ouverture (et après un rappel qui
    /// demande de les refaire), réglages effectifs à chaque image.
    pub(crate) fn script_source_props(&mut self, uuid: &str) -> Option<(obs_properties::Properties, Data)> {
        let (src, _) = self.script_object(uuid)?;
        let (uid, lua, def) = self.source_def(&src.id)?;
        let settings = self.source_settings(&lua, &def, &src.settings);
        if !matches!(&self.scripts.source_props, Some((u, _)) if u == uuid) {
            let data = self.scripts.insts.get(uuid).and_then(|i| i.data.clone());
            let props = match data {
                Some(d) => match self.src_call(&lua, &def, "get_properties", d) {
                    Some(Value::UserData(u)) => u.borrow::<LProps>().map(|p| p.clone()).ok(),
                    _ => None,
                },
                None => None,
            }
            .unwrap_or_else(LProps::new);
            // `obs_properties_apply_settings` : rappels « modifié » du script.
            self.script_props_apply(uid, &props, &settings);
            self.scripts.source_props = Some((uuid.to_owned(), props));
        }
        let (_, props) = self.scripts.source_props.as_ref()?;
        let p = props.root.borrow().clone();
        Some((p, settings.get()))
    }

    /// Changements de la fenêtre des propriétés d'une source de script :
    /// bouton (`button_prop_clicked`), ou valeur déjà écrite puis
    /// `obs_source_update` et rappel « modifié » ; un rappel qui rend vrai
    /// fait refaire la liste.
    pub(crate) fn script_source_edited(&mut self, uuid: &str, keys: &[(String, bool)]) {
        let Some((_, props)) = self.scripts.source_props.clone().filter(|(u, _)| u == uuid) else { return };
        let Some((src, parent)) = self.script_object(uuid) else { return };
        let Some((uid, lua, def)) = self.source_def(&src.id) else { return };
        let mut refresh = false;
        for (key, click) in keys {
            if *click {
                refresh |= self.script_button(uid, &props, key);
                continue;
            }
            self.script_source_update_if_changed(uuid, &src.settings);
            let settings = self.source_settings(&lua, &def, &src.settings);
            refresh |= self.script_modified_with(uid, &props, key, settings.clone());
            self.source_write_back(uuid, parent.as_deref(), &src.settings, &settings);
        }
        if refresh {
            self.scripts.source_props = None;
        }
    }
}
