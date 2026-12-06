//! Grouper et dissocier dans la collection (`GroupSelectedItems`,
//! `UngroupSelectedGroups` d'OBS), et les copies « dégroupées » qu'OBS
//! réécrit avant chaque groupe à chaque enregistrement.

use super::Doc;
use obs_data::{Data, Vec2};
use obs_scene::SceneItem;
use obs_scene::group;
use obs_scene::item::ItemKind;

impl Doc {
    /// Range les éléments `ids` de `scene` dans un nouveau groupe
    /// (« Groupe », « Groupe 2 »… comme `GetNewGroupName`) ; rend son nom
    /// et l'UUID de sa source. `size` : taille de la source d'un élément.
    pub fn group_items(
        &mut self,
        scene: &str,
        ids: &[i64],
        size: &dyn Fn(&SceneItem) -> (u32, u32),
    ) -> Option<(String, String)> {
        let (src, parent) = self.read_scene(scene)?;
        if src.is_group() {
            return None;
        }
        let main = self.base();
        let canvas = parent.canvas(main);
        // Le groupe vit sur le canevas de sa scène (`obs_scene_insert_group`).
        let base = parent.canvas_size.unwrap_or(main);
        let name = self.unique_name("Groupe");
        let mut d = self.new_source_data(&name, "group", "group");
        if let Some(c) = &src.canvas_uuid {
            d.set_string("canvas_uuid", c);
        }
        let uuid = d.get_string("uuid").to_owned();

        // `obs_scene_add_internal` : nouvel élément en haut à gauche.
        let mut after = parent.clone();
        after.id_counter += 1;
        let mut item_data = Data::new();
        item_data.set_string("name", &name);
        item_data.set_string("source_uuid", &uuid);
        let kind = ItemKind { is_group: true, is_scene: false, in_group: false };
        let mut gi = SceneItem::from_data(&item_data, canvas, kind);
        gi.id = after.id_counter;
        gi.visible = true;
        let (w, h) = canvas.size_f32();
        gi.scale_ref = Vec2::new(w, h);
        let content = group::insert_group(&mut after, canvas, base, ids, gi, size)?;

        let mut settings = Data::new();
        content.save_into(&mut settings, base);
        d.set_obj("settings", settings);
        self.new_step();
        self.begin("Grouper les éléments sélectionnés");
        self.push_source(d, "groups");
        self.edit_scene_with(None, scene, |s, _| *s = after);
        self.sync_group_backups();
        Some((name, uuid))
    }

    /// Dissocie le groupe `id` de `scene` : ses éléments reprennent sa
    /// place, leurs raccourcis Afficher/Masquer suivent leur nouveau
    /// numéro, et la source du groupe disparaît.
    pub fn ungroup(&mut self, scene: &str, id: i64) -> bool {
        let Some((src, parent)) = self.read_scene(scene) else { return false };
        let Some(gi) = parent.items.iter().find(|i| i.id == id && i.is_group) else { return false };
        let guuid = gi.source_uuid.clone();
        let Some((_, _, gname)) = self.kinds().get(&guuid).cloned() else { return false };
        let Some((gsrc, content)) = self.read_scene(&gname) else { return false };
        let main = self.base();
        let mut after = parent.clone();
        let moved = group::ungroup(&mut after, parent.canvas(main), content.canvas(main), id, &content);
        self.new_step();
        self.begin("Dissocier");
        self.edit_scene_with(None, scene, |s, _| *s = after);
        // `duplicate_item_data` recopie les raccourcis sous le nouveau numéro.
        let hotkeys = &gsrc.hotkeys;
        let copies: Vec<(String, obs_data::DataArray)> = moved
            .iter()
            .flat_map(|(old, new)| {
                ["show", "hide"].into_iter().filter_map(move |k| {
                    let from = format!("libobs.{k}_scene_item.{old}");
                    hotkeys.get_array(&from).map(|a| (format!("libobs.{k}_scene_item.{new}"), a.clone()))
                })
            })
            .collect();
        if !copies.is_empty()
            && let Some(d) = self.source_data_mut(&src.uuid)
        {
            let mut hk = d.get_obj("hotkeys").cloned().unwrap_or_default();
            for (k, a) in copies {
                hk.set_array(&k, a);
            }
            d.set_obj("hotkeys", hk);
        }
        self.prune(&[guuid]);
        true
    }

    /// `scene_save_item` : avant chaque groupe, les copies de ses éléments
    /// à leur place dans la scène, pour les anciennes versions d'OBS.
    /// Recalculées à chaque enregistrement, comme OBS ; rien n'est écrit si
    /// elles n'ont pas changé.
    pub(super) fn sync_group_backups(&mut self) {
        let base = self.base();
        let scenes = self.coll.scenes_at(base);
        for (src, scene) in &scenes {
            if src.is_group() || !scene.items.iter().any(|i| i.is_group) {
                continue;
            }
            let mut after = scene.clone();
            for item in after.items.iter_mut().filter(|i| i.is_group) {
                if let Some((_, g)) = scenes.iter().find(|(s, _)| s.uuid == item.source_uuid) {
                    item.group_backups = group::group_backups(item, scene.canvas(base), g, g.canvas(base));
                }
            }
            if after == *scene {
                continue;
            }
            if let Some(d) = self.scene_data_mut(&src.name) {
                let mut settings = d.get_obj("settings").cloned().unwrap_or_default();
                after.save_into(&mut settings, base);
                d.set_obj("settings", settings);
            }
        }
    }
}
