//! Enregistrement sélectif, comme dans Streamlabs Desktop : un élément de
//! scène peut ne paraître que dans le stream, ou que dans l'enregistrement
//! (et le tampon de relecture). L'aperçu montre tout.
//!
//! Le choix est rangé dans les réglages privés de l'élément
//! (`private_settings`), qu'OBS garde sans les lire.

use crate::edit::Cmd;
use crate::item_render::RenderOp;
use eframe::egui;
use egui_phosphor::regular as icon;
use obs_scene::SceneItem;

/// Clé des réglages privés de l'élément.
pub const KEY: &str = "obs_rs_output";

/// Où l'élément paraît.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Only {
    Both,
    Stream,
    Recording,
}

/// Une sortie qui rend le programme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Stream,
    /// Enregistrement et tampon de relecture.
    Recording,
}

pub fn of(item: &SceneItem) -> Only {
    match item.private_settings.get_string(KEY) {
        "stream" => Only::Stream,
        "recording" => Only::Recording,
        _ => Only::Both,
    }
}

pub fn set(item: &mut SceneItem, v: Only) {
    match v {
        Only::Both => item.private_settings.erase(KEY),
        Only::Stream => item.private_settings.set_string(KEY, "stream"),
        Only::Recording => item.private_settings.set_string(KEY, "recording"),
    }
}

/// L'élément paraît-il dans cette sortie ?
pub fn shown_in(item: &SceneItem, out: Output) -> bool {
    matches!((of(item), out), (Only::Both, _) | (Only::Stream, Output::Stream) | (Only::Recording, Output::Recording))
}

const CHOICES: [(Only, &str); 3] = [
    (Only::Both, "Stream et enregistrement"),
    (Only::Stream, "Stream seulement"),
    (Only::Recording, "Enregistrement seulement"),
];

/// Sous-menu « Visible dans » du clic droit d'un élément.
pub fn menu(ui: &mut egui::Ui, scene: &str, item: &SceneItem, name: &str, cmd: &mut Option<Cmd>) {
    ui.menu_button(format!("{}  Visible dans", icon::MONITOR_PLAY), |ui| {
        let now = of(item);
        for (v, label) in CHOICES {
            if ui.radio(v == now, label).clicked() {
                *cmd = Some(Cmd::ItemRender {
                    scene: scene.to_owned(),
                    id: item.id,
                    label: format!("Visible dans : {label} pour \"{name}\""),
                    op: RenderOp::Output(v),
                });
                ui.close();
            }
        }
    });
}

/// Icône de la liste des sources pour un élément limité à une sortie.
pub fn badge(item: &SceneItem) -> Option<(&'static str, &'static str)> {
    match of(item) {
        Only::Both => None,
        Only::Stream => Some((icon::BROADCAST, "Stream seulement : absente de l'enregistrement")),
        Only::Recording => Some((icon::RECORD, "Enregistrement seulement : absente du stream")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choix_par_sortie() {
        let kind = obs_scene::item::ItemKind::default();
        let mut item = SceneItem::from_data(&obs_data::Data::new(), obs_scene::Canvas::new(1920, 1080), kind);
        assert_eq!(of(&item), Only::Both);
        assert!(shown_in(&item, Output::Stream) && shown_in(&item, Output::Recording));
        set(&mut item, Only::Stream);
        assert!(shown_in(&item, Output::Stream) && !shown_in(&item, Output::Recording));
        set(&mut item, Only::Recording);
        assert!(!shown_in(&item, Output::Stream) && shown_in(&item, Output::Recording));
        set(&mut item, Only::Both);
        assert!(!item.private_settings.has_user_value(KEY));
    }
}
