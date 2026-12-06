//! Canevas de plus (OBS 31+ : `canvases` de la collection, `canvas_uuid`
//! des scènes) : le canevas vertical, ses scènes, leur ordre et la scène
//! qu'il sort.

use super::Doc;
use obs_data::{Data, DataArray};
use obs_scene::{Canvas, CanvasInfo, Scene, VERTICAL_SIZE, canvas_flags};

impl Doc {
    pub fn canvases(&self) -> Vec<CanvasInfo> {
        self.coll.canvases()
    }

    fn set_canvases(&mut self, list: &[CanvasInfo]) {
        if list.is_empty() {
            self.coll.data.erase("canvases");
            return;
        }
        let a: DataArray = list.iter().map(CanvasInfo::to_data).collect();
        self.coll.data.set_array("canvases", a);
    }

    /// Modifie un canevas (sans étape d'annulation : l'appelant l'a ouverte
    /// ou n'en veut pas).
    pub(super) fn edit_canvas(&mut self, uuid: &str, f: impl FnOnce(&mut CanvasInfo)) {
        let mut list = self.canvases();
        let Some(c) = list.iter_mut().find(|c| c.uuid == uuid) else { return };
        let before = c.clone();
        f(c);
        if *c != before {
            self.set_canvases(&list);
            self.touch();
        }
    }

    /// Canevas de plus d'une scène (`None` : le principal).
    pub(crate) fn canvas_of_scene(&self, name: &str) -> Option<String> {
        let canvases = self.canvases();
        self.coll
            .data
            .get_array("sources")
            .into_iter()
            .flatten()
            .find(|d| d.get_string("name") == name && d.get_string("id") == "scene")
            .map(|d| d.get_string("canvas_uuid").to_owned())
            .filter(|u| canvases.iter().any(|c| c.uuid == *u))
    }

    /// Scènes d'un canevas de plus, dans l'ordre de sa liste.
    fn canvas_scenes(&self, uuid: &str) -> Vec<String> {
        let mine: Vec<String> = self
            .coll
            .data
            .get_array("sources")
            .into_iter()
            .flatten()
            .filter(|d| d.get_string("id") == "scene" && d.get_string("canvas_uuid") == uuid)
            .map(|d| d.get_string("name").to_owned())
            .collect();
        let order = self.canvases().into_iter().find(|c| c.uuid == uuid).map(|c| c.order).unwrap_or_default();
        let mut out: Vec<String> = order.into_iter().filter(|n| mine.contains(n)).collect();
        let rest: Vec<String> = mine.into_iter().filter(|n| !out.contains(n)).collect();
        out.extend(rest);
        out
    }

    pub fn list_of_canvas(&self, uuid: &str) -> Vec<String> {
        self.canvas_scenes(uuid)
    }

    /// Nombre de scènes de la liste d'une scène (la dernière ne se
    /// supprime pas).
    pub fn list_len(&self, scene: &str) -> usize {
        self.list_of(scene).1.len()
    }

    /// La liste où se trouve une scène : son canevas et ses scènes.
    pub(super) fn list_of(&self, scene: &str) -> (Option<String>, Vec<String>) {
        match self.canvas_of_scene(scene) {
            Some(c) => {
                let list = self.canvas_scenes(&c);
                (Some(c), list)
            }
            None => (None, self.order()),
        }
    }

    pub(super) fn set_list(&mut self, canvas: Option<&str>, list: &[String]) {
        match canvas {
            Some(c) => self.edit_canvas(c, |info| info.order = list.to_vec()),
            None => self.set_order(list),
        }
    }

    pub(super) fn rename_in_canvases(&mut self, old: &str, new: &str) {
        let mut list = self.canvases();
        let mut changed = false;
        for c in &mut list {
            for n in c.order.iter_mut().chain(std::iter::once(&mut c.current_scene)) {
                if n == old {
                    *n = new.to_owned();
                    changed = true;
                }
            }
        }
        if changed {
            self.set_canvases(&list);
        }
    }

    /// Nouvelle scène vide sur un canevas de plus, sans étape d'annulation.
    fn push_canvas_scene(&mut self, canvas: &str, name: &str) {
        let size = self.canvases().into_iter().find(|c| c.uuid == canvas).map_or(VERTICAL_SIZE, |c| c.size);
        let mut d = self.new_source_data(name, "scene", "scene");
        d.set_string("canvas_uuid", canvas);
        let mut settings = Data::new();
        Scene::default().save_into(&mut settings, size);
        d.set_obj("settings", settings);
        self.push_source(d, "sources");
    }

    /// Crée le canevas vertical et sa première scène ; rend son UUID et le
    /// nom de la scène.
    pub fn add_vertical_canvas(&mut self) -> (String, String) {
        let uuid = uuid::Uuid::new_v4().to_string();
        let scene = self.unique_name("Scène verticale");
        self.begin("Créer le canevas vertical");
        let mut list = self.canvases();
        list.push(CanvasInfo {
            name: "Vertical".into(),
            uuid: uuid.clone(),
            private: false,
            flags: canvas_flags::PROGRAM,
            size: VERTICAL_SIZE,
            current_scene: scene.clone(),
            order: vec![scene.clone()],
        });
        self.set_canvases(&list);
        self.push_canvas_scene(&uuid, &scene);
        (uuid, scene)
    }

    /// Ajoute une scène vide au canevas, après `after` (ou à la fin).
    pub fn add_canvas_scene(&mut self, canvas: &str, base: &str, after: Option<&str>) -> Option<String> {
        if !self.canvases().iter().any(|c| c.uuid == canvas) {
            return None;
        }
        let name = self.unique_name(base);
        self.begin("Ajouter une scène");
        let mut order = self.canvas_scenes(canvas);
        self.push_canvas_scene(canvas, &name);
        let at = after.and_then(|a| order.iter().position(|n| n == a)).map_or(order.len(), |i| i + 1);
        order.insert(at, name.clone());
        self.set_list(Some(canvas), &order);
        Some(name)
    }

    /// Scène que sort le canevas (pas d'annulation, comme un changement de
    /// scène).
    pub fn set_canvas_scene(&mut self, canvas: &str, scene: &str) {
        self.edit_canvas(canvas, |c| c.current_scene = scene.to_owned());
    }

    /// Taille du canevas : les éléments gardent leur place relative (les
    /// positions sont enregistrées par rapport au canevas).
    pub fn set_canvas_size(&mut self, canvas: &str, size: Canvas) -> bool {
        let same = self.canvases().iter().find(|c| c.uuid == canvas).is_none_or(|c| c.size == size);
        if same || size.width == 0 || size.height == 0 {
            return false;
        }
        self.begin("Taille du canevas vertical");
        self.edit_canvas(canvas, |c| c.size = size);
        true
    }

    /// Supprime le canevas, ses scènes et ses groupes ; les sources qui
    /// n'étaient utilisées que par eux disparaissent.
    pub fn remove_canvas(&mut self, canvas: &str) -> bool {
        let mut list = self.canvases();
        let Some(at) = list.iter().position(|c| c.uuid == canvas) else { return false };
        self.begin("Supprimer le canevas vertical");
        list.remove(at);
        self.set_canvases(&list);
        let mut used = Vec::new();
        let mut gone = Vec::new();
        for key in ["sources", "groups"] {
            let Some(a) = self.coll.data.get_array(key) else { continue };
            for d in a.iter().filter(|d| d.get_string("canvas_uuid") == canvas) {
                gone.push(d.get_string("uuid").to_owned());
            }
        }
        let main = self.base();
        for (src, scene) in self.coll.scenes_at(main) {
            if gone.contains(&src.uuid) {
                used.extend(scene.items.iter().map(|i| i.source_uuid.clone()));
            }
        }
        for key in ["sources", "groups"] {
            if let Some(a) = self.coll.data.get_array_mut(key) {
                a.retain(|d| !gone.iter().any(|g| g == d.get_string("uuid")));
            }
        }
        for g in &gone {
            self.remove_items_of(g);
        }
        used.retain(|u| !gone.contains(u));
        self.prune(&used);
        true
    }
}
