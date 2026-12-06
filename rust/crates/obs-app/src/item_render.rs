//! Rendu d'un élément, du clic droit d'OBS (`AddScaleFilteringMenu`,
//! `AddBlendingModeMenu`, `AddBlendingMethodMenu`, `AddDeinterlacingMenu`) :
//! filtre de mise à l'échelle, mode et méthode de fusion de l'élément,
//! désentrelacement de la source (vidéo asynchrone seulement). Les choix
//! sont rangés comme OBS (`scale_filter`, `blend_type`, `blend_method`,
//! `deinterlace_mode`, `deinterlace_field_order`) ; ce logiciel n'a pas
//! encore de moteur de rendu pour les appliquer à l'aperçu.

use crate::edit::Cmd;
use eframe::egui;
use egui_phosphor::regular as icon;
use obs_scene::{BlendMethod, BlendType, DeinterlaceFieldOrder, DeinterlaceMode, ScaleFilter, SceneItem, Source};

/// Ce qu'un choix change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RenderOp {
    Scale(ScaleFilter),
    Blend(BlendType),
    Method(BlendMethod),
    /// Enregistrement sélectif : sortie où l'élément paraît.
    Output(crate::selective::Only),
}

/// Sources sans image (`OBS_SOURCE_VIDEO` absent) : pas de ces menus.
pub fn has_video(id: &str) -> bool {
    !matches!(
        id,
        "wasapi_input_capture"
            | "wasapi_output_capture"
            | "wasapi_process_output_capture"
            | "asio_input_capture"
            | "coreaudio_input_capture"
            | "coreaudio_output_capture"
            | "pulse_input_capture"
            | "pulse_output_capture"
            | "alsa_input_capture"
            | "jack_output_capture"
    )
}

/// Vidéo asynchrone (`OBS_SOURCE_ASYNC_VIDEO`) : périphériques et médias.
pub fn is_async_video(id: &str) -> bool {
    matches!(
        id,
        "dshow_input"
            | "ffmpeg_source"
            | "vlc_source"
            | "decklink-input"
            | "aja_source"
            | "av_capture_input"
            | "av_capture_input_v2"
            | "v4l2_input"
    )
}

const SCALE: [(ScaleFilter, &str); 6] = [
    (ScaleFilter::Disable, "Désactiver"),
    (ScaleFilter::Point, "Point"),
    (ScaleFilter::Bilinear, "Bilinéaire"),
    (ScaleFilter::Bicubic, "Bicubique"),
    (ScaleFilter::Lanczos, "Lanczos"),
    (ScaleFilter::Area, "Zone"),
];

const BLEND: [(BlendType, &str); 7] = [
    (BlendType::Normal, "Normal"),
    (BlendType::Additive, "Ajouter"),
    (BlendType::Subtract, "Soustraction"),
    (BlendType::Screen, "Superposition"),
    (BlendType::Multiply, "Produit"),
    (BlendType::Lighten, "Éclaircir"),
    (BlendType::Darken, "Obscurcir"),
];

const METHOD: [(BlendMethod, &str); 2] =
    [(BlendMethod::Default, "Par défaut"), (BlendMethod::SrgbOff, "SRGB désactivé")];

const DEINTERLACE: [(DeinterlaceMode, &str); 9] = [
    (DeinterlaceMode::Disable, "Désactiver"),
    (DeinterlaceMode::Discard, "Abandonner"),
    (DeinterlaceMode::Retro, "Rétro"),
    (DeinterlaceMode::Blend, "Mélange"),
    (DeinterlaceMode::Blend2x, "Mélange 2x"),
    (DeinterlaceMode::Linear, "Linéaire"),
    (DeinterlaceMode::Linear2x, "Linéaire 2x"),
    (DeinterlaceMode::Yadif, "Yadif"),
    (DeinterlaceMode::Yadif2x, "Yadif 2x"),
];

const ORDER: [(DeinterlaceFieldOrder, &str); 2] = [
    (DeinterlaceFieldOrder::Top, "Champ du haut prioritaire"),
    (DeinterlaceFieldOrder::Bottom, "Champ du bas prioritaire"),
];

/// Une liste de choix exclusifs ; rend celui qui a été cliqué.
fn choices<T: Copy + PartialEq>(ui: &mut egui::Ui, list: &[(T, &str)], now: T) -> Option<T> {
    let mut picked = None;
    for (v, label) in list {
        if ui.radio(*v == now, *label).clicked() {
            picked = Some(*v);
            ui.close();
        }
    }
    picked
}

/// Les sous-menus de rendu d'un élément ; `scene` : la scène ou le groupe
/// qui le contient.
pub fn render_menus(ui: &mut egui::Ui, scene: &str, item: &SceneItem, src: &Source, cmd: &mut Option<Cmd>) {
    if !has_video(&src.id) {
        return;
    }
    let op = |label: String, op: RenderOp| Cmd::ItemRender { scene: scene.to_owned(), id: item.id, label, op };
    ui.menu_button(format!("{}  Filtre de mise à l'échelle", icon::ARROWS_OUT), |ui| {
        if let Some(v) = choices(ui, &SCALE, item.scale_filter) {
            let label = format!("Filtrage de l’échelle sur \"{}\" dans \"{scene}\"", src.name);
            *cmd = Some(op(label, RenderOp::Scale(v)));
        }
    });
    ui.menu_button(format!("{}  Mode de fusion", icon::STACK_SIMPLE), |ui| {
        if let Some(v) = choices(ui, &BLEND, item.blend_type) {
            let label = format!("Mode de Fusion sur \"{}\" dans \"{scene}\"", src.name);
            *cmd = Some(op(label, RenderOp::Blend(v)));
        }
    });
    ui.menu_button(format!("{}  Méthode de fusion", icon::DROP_HALF), |ui| {
        if let Some(v) = choices(ui, &METHOD, item.blend_method) {
            let label = format!("Méthode de Fusion sur \"{}\" dans \"{scene}\"", src.name);
            *cmd = Some(op(label, RenderOp::Method(v)));
        }
    });
    if is_async_video(&src.id) {
        ui.menu_button(format!("{}  Désentrelacement", icon::ROWS), |ui| {
            let uuid = src.uuid.clone();
            if let Some(v) = choices(ui, &DEINTERLACE, src.deinterlace_mode) {
                let label = format!("Mode de Désentrelacement sur \"{}\"", src.name);
                *cmd = Some(Cmd::Deinterlace { uuid: uuid.clone(), label, mode: Some(v), order: None });
            }
            ui.separator();
            if let Some(v) = choices(ui, &ORDER, src.deinterlace_field_order) {
                let label = format!("Ordre des Champs pour le Désentrelacement sur \"{}\"", src.name);
                *cmd = Some(Cmd::Deinterlace { uuid, label, mode: None, order: Some(v) });
            }
        });
    }
}

impl RenderOp {
    pub fn apply(self, item: &mut SceneItem) {
        match self {
            Self::Scale(v) => item.scale_filter = v,
            Self::Blend(v) => item.blend_type = v,
            Self::Method(v) => item.blend_method = v,
            Self::Output(v) => crate::selective::set(item, v),
        }
    }
}
