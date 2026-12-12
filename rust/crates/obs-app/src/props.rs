//! Fenêtre « Propriétés » d'une source, comme `OBSBasicProperties` et
//! `OBSPropertiesView` d'OBS.
//!
//! La liste des réglages vient du type de la source : ses `get_defaults`
//! et `get_properties` sont portés ici (mêmes clés, bornes, listes et
//! libellés français des modules d'OBS), construits avec `obs-properties`.
//! Les rappels « modifié » montrent ou cachent les lignes, comme dans OBS.
//!
//! Chaque changement s'applique tout de suite (l'aperçu suit) et toute la
//! session de réglage forme une seule étape d'annulation. « Annuler » remet
//! les réglages d'avant, « Valeurs par défaut » efface les valeurs
//! choisies (`obs_data_clear`), fermer avec des changements demande s'il
//! faut les garder.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, Color32, RichText};
use egui_phosphor::regular as icon;
use obs_data::{Data, DataArray};
use obs_platform::capture::{MonitorInfo, SearchMode, WindowInfo};
use obs_properties::{
    ComboFormat, ComboType, EditableListType, ListValue, NumberType, PathType, Properties, PropertyContainer,
    PropertyKind, TextInfoType, TextType,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

pub(crate) mod dshow;
#[cfg(test)]
pub use dshow::device_id as dshow_device_id;
pub use dshow::{activation as dshow_activation, set_obs_fps};

// ------------------------------------------------------------ schémas

/// `image_filter` d'`image-source.c` (Windows).
const IMAGE_FILTER: &str = "All formats (*.bmp *.tga *.png *.jpeg *.jpg *.jxr *.gif *.psd *.webp);;\
BMP Files (*.bmp);;Targa Files (*.tga);;PNG Files (*.png);;JPEG Files (*.jpeg *.jpg);;JXR Files (*.jxr);;\
GIF Files (*.gif);;PSD Files (*.psd);;WebP Files (*.webp);;All Files (*.*)";

/// `file_filter` d'`obs-slideshow-mk2.c` (Windows).
const SLIDESHOW_FILTER: &str = "Image files (*.bmp *.tga *.png *.jpeg *.jpg *.jxr *.gif *.webp)";

/// Filtre de `ffmpeg_source_getproperties`, libellés français.
const MEDIA_FILTER: &str = "Tous les fichiers multimédias (*.mp4 *.m4v *.ts *.mov *.mxf *.flv *.mkv *.avi *.mp3 *.ogg *.aac *.wav *.gif *.webm);;\
Fichiers vidéo (*.mp4 *.m4v *.ts *.mov *.mxf *.flv *.mkv *.avi *.gif *.webm);;\
Fichiers audio (*.mp3 *.aac *.ogg *.wav);;Tous les fichiers (*.*)";

/// `default_css` d'`obs-browser-plugin.cpp`.
const BROWSER_CSS: &str = "body { background-color: rgba(0, 0, 0, 0); margin: 0px auto; overflow: hidden; }";

/// Le dossier d'un chemin, barre finale comprise (chemin de départ des
/// sélecteurs de fichiers d'OBS).
fn folder_of(path: &str) -> Option<String> {
    let p = path.replace('\\', "/");
    p.rfind('/').map(|i| p[..=i].to_owned())
}

/// Montre ou cache une propriété (`obs_property_set_visible`).
fn vis(props: &mut Properties, name: &str, on: bool) {
    if let Some(p) = props.get_mut(name) {
        p.set_visible(on);
    }
}

/// `get_defaults` du type (versionné) : valeurs par défaut posées dans `s`.
pub fn defaults(versioned_id: &str, base: (u32, u32), s: &mut Data) {
    let _ = base;
    if crate::props_transitions::defaults(versioned_id, s) {
        return;
    }
    match versioned_id {
        "dshow_input" => dshow::defaults(s),
        "color_source" => {
            s.set_default_int("color", 0xFFFF_FFFF);
            s.set_default_int("width", 400);
            s.set_default_int("height", 400);
        }
        "color_source_v2" => {
            s.set_default_int("color", 0xFFFF_FFFF);
            s.set_default_int("width", 1920);
            s.set_default_int("height", 1080);
        }
        "color_source_v3" => {
            s.set_default_int("color", 0xFFD1_D1D1);
            s.set_default_int("width", 1920);
            s.set_default_int("height", 1080);
        }
        "image_source" => {
            s.set_default_bool("unload", false);
            s.set_default_bool("linear_alpha", false);
        }
        crate::source_clone::ID => crate::source_clone::defaults(s),
        crate::gradient_source::ID => crate::gradient_source::defaults(s),
        crate::replay_source::ID => crate::replay_source::defaults(s),
        id if crate::stroke_glow::source(id).is_some() => {
            if let Some(kind) = crate::stroke_glow::source(id) {
                crate::stroke_glow::defaults(kind, s);
            }
        }
        "vlc_source" => crate::vlc_source::defaults(s),
        "slideshow_v2" => {
            s.set_default_string("transition", "fade");
            s.set_default_int("slide_time", 2000);
            s.set_default_int("transition_speed", 700);
            s.set_default_string("use_custom_size", "1920x1080");
            s.set_default_string("playback_behavior", "always_play");
            s.set_default_string("slide_mode", "mode_auto");
            s.set_default_string("playback_mode", "loop");
        }
        "text_gdiplus" | "text_gdiplus_v2" | "text_gdiplus_v3" => {
            let mut font = Data::new();
            font.set_default_string("face", "Arial");
            font.set_default_int("size", if versioned_id == "text_gdiplus" { 36 } else { 256 });
            s.set_default_obj("font", font);
            s.set_default_string("align", "left");
            s.set_default_string("valign", "top");
            s.set_default_int("color", 0xFF_FFFF);
            s.set_default_int("opacity", 100);
            s.set_default_int("gradient_color", 0xFF_FFFF);
            s.set_default_int("gradient_opacity", 100);
            s.set_default_double("gradient_dir", 90.0);
            s.set_default_int("bk_color", 0);
            s.set_default_int("bk_opacity", 0);
            s.set_default_int("outline_size", 2);
            s.set_default_int("outline_color", 0xFF_FFFF);
            s.set_default_int("outline_opacity", 100);
            s.set_default_int("chatlog_lines", 6);
            s.set_default_bool("extents_wrap", true);
            s.set_default_int("extents_cx", 100);
            s.set_default_int("extents_cy", 100);
            s.set_default_int("transform", 0);
            s.set_default_bool("antialiasing", true);
        }
        "ffmpeg_source" => {
            s.set_default_bool("is_local_file", true);
            s.set_default_bool("looping", false);
            s.set_default_bool("clear_on_media_end", true);
            s.set_default_bool("restart_on_activate", true);
            s.set_default_bool("linear_alpha", false);
            s.set_default_int("reconnect_delay_sec", 10);
            s.set_default_int("buffering_mb", 2);
            s.set_default_int("speed_percent", 100);
            s.set_default_bool("log_changes", true);
        }
        "monitor_capture" => {
            s.set_default_int("method", 0);
            s.set_default_string("monitor_id", INVALID_DISPLAY);
            s.set_default_int("monitor_wgc", 0);
            s.set_default_bool("capture_cursor", true);
            s.set_default_bool("force_sdr", false);
        }
        "window_capture" => {
            s.set_default_int("method", 0);
            s.set_default_bool("cursor", true);
            s.set_default_bool("force_sdr", false);
            s.set_default_bool("compatibility", false);
            s.set_default_bool("client_area", true);
        }
        "game_capture" => {
            s.set_default_string("capture_mode", "any_fullscreen");
            s.set_default_int("priority", 2);
            s.set_default_bool("sli_compatibility", false);
            s.set_default_bool("capture_cursor", true);
            s.set_default_bool("allow_transparency", false);
            s.set_default_bool("premultiplied_alpha", false);
            s.set_default_bool("limit_framerate", false);
            s.set_default_bool("capture_overlays", false);
            s.set_default_bool("anti_cheat_hook", true);
            s.set_default_int("hook_rate", 1);
            s.set_default_string("rgb10a2_space", "srgb");
        }
        "wasapi_input_capture" | "wasapi_output_capture" => {
            s.set_default_string("device_id", "default");
            s.set_default_bool("use_device_timing", versioned_id == "wasapi_output_capture");
        }
        "browser_source" => {
            s.set_default_string("url", "https://obsproject.com/browser-source");
            s.set_default_int("width", 800);
            s.set_default_int("height", 600);
            s.set_default_int("fps", 30);
            // Windows : texture partagée, `ENABLE_BROWSER_SHARED_TEXTURE`.
            s.set_default_bool("fps_custom", false);
            s.set_default_bool("shutdown", false);
            s.set_default_bool("restart_when_active", false);
            // `DEFAULT_CONTROL_LEVEL` : `ControlLevel::ReadObs`.
            s.set_default_int("webpage_control_level", 1);
            s.set_default_string("css", BROWSER_CSS);
            s.set_default_bool("reroute_audio", false);
        }
        _ => {}
    }
}

/// `get_properties` du type (versionné), `None` s'il n'est pas encore porté.
/// `s` : réglages effectifs (chemins de départ des sélecteurs).
pub fn properties(versioned_id: &str, s: &Data, base: (u32, u32)) -> Option<Properties> {
    if versioned_id == "dshow_input" {
        return Some(dshow::properties(dshow::devices(), s.get_bool("active")));
    }
    if crate::props_transitions::configurable(versioned_id) {
        return crate::props_transitions::properties(versioned_id, s);
    }
    let mut p = Properties::new();
    match versioned_id {
        "color_source" | "color_source_v2" | "color_source_v3" => {
            p.add_color_alpha("color", "Couleur");
            p.add_int("width", "Largeur", 1, 4096, 1);
            p.add_int("height", "Hauteur", 1, 4096, 1);
        }
        "image_source" => {
            p.add_path("file", "Fichier image", PathType::File, Some(IMAGE_FILTER), None);
            p.add_bool("unload", "Décharger l'image quand elle n'est pas affichée");
            p.add_bool("linear_alpha", "Appliquer l'alpha dans l'espace linéaire");
        }
        "slideshow_v2" => {
            if let Some(l) =
                p.add_list("playback_behavior", "Comportement de Visibilité", ComboType::List, ComboFormat::String)
            {
                l.list_add_string("Toujours jouer même si non visible", "always_play");
                l.list_add_string("Arrêter si non visible, redémarrer si visible", "stop_restart");
                l.list_add_string("Suspendre si non visible, reprendre si visible", "pause_unpause");
            }
            if let Some(l) = p.add_list("slide_mode", "Mode Diapo", ComboType::List, ComboFormat::String) {
                l.list_add_string("Automatique", "mode_auto");
                l.list_add_string("Manuel (utiliser les raccourcis clavier pour contrôler le diapo)", "mode_manual");
            }
            if let Some(l) = p.add_list("transition", "Transition", ComboType::List, ComboFormat::String) {
                l.list_add_string("Coupure", "cut");
                l.list_add_string("Fondu", "fade");
                l.list_add_string("Balayage", "swipe");
                l.list_add_string("Glissement", "slide");
            }
            if let Some(n) = p.add_int("slide_time", "Temps entre les couches", 50, 3_600_000, 50) {
                n.int_set_suffix(Some(" ms"));
            }
            if let Some(n) = p.add_int("transition_speed", "Vitesse de transition", 0, 3_600_000, 50) {
                n.int_set_suffix(Some(" ms"));
            }
            if let Some(l) = p.add_list("playback_mode", "Mode de lecture", ComboType::List, ComboFormat::String) {
                l.list_add_string("Une seule fois", "once");
                l.list_add_string("Boucle", "loop");
                l.list_add_string("Aléatoire", "random");
            }
            p.add_bool("hide", "Masquer lorsque le diaporama est terminé");
            if let Some(l) = p.add_list(
                "use_custom_size",
                "Taille du Cadre/Rapport d'aspect",
                ComboType::Editable,
                ComboFormat::String,
            ) {
                let size = format!("{}x{}", base.0, base.1);
                l.list_add_string(&size, &size);
            }
            let last = s.get_array("files").and_then(|a| a.iter().last().map(|f| f.get_string("value").to_owned()));
            let start = last.as_deref().and_then(folder_of);
            p.add_editable_list(
                "files",
                "Fichiers image",
                EditableListType::Files,
                Some(SLIDESHOW_FILTER),
                start.as_deref(),
            );
        }
        "vlc_source" => {
            use crate::vlc_source as v;
            p.add_bool(v::S_LOOP, "Répéter la liste de lecture");
            p.add_bool(v::S_SHUFFLE, "Lecture aléatoire");
            if let Some(l) =
                p.add_list(v::S_BEHAVIOR, "Comportement de visibilité", ComboType::List, ComboFormat::String)
            {
                l.list_add_string(
                    "Arrêter quand la source n'est pas visible, redémarrer lorsqu'elle est visible",
                    "stop_restart",
                );
                l.list_add_string(
                    "Mettre en pause lorsque la source n'est pas visible, reprendre lorsqu'elle est visible",
                    "pause_unpause",
                );
                l.list_add_string("Toujours lire même lorsque la source n'est pas visible", "always_play");
            }
            let exts = |e: &str| e.replace(';', " ");
            let filter = format!(
                "Fichiers multimédias ({} {} {});;Fichiers vidéo ({});;Fichiers audio ({});;Fichiers de liste de lecture ({})",
                exts(v::EXTENSIONS_VIDEO),
                exts(v::EXTENSIONS_AUDIO),
                exts(v::EXTENSIONS_PLAYLIST),
                exts(v::EXTENSIONS_VIDEO),
                exts(v::EXTENSIONS_AUDIO),
                exts(v::EXTENSIONS_PLAYLIST)
            );
            let last =
                s.get_array(v::S_PLAYLIST).and_then(|a| a.iter().last().map(|f| f.get_string("value").to_owned()));
            let start = last.as_deref().filter(|p| !p.contains("://")).and_then(folder_of);
            p.add_editable_list(
                v::S_PLAYLIST,
                "Liste de lecture",
                EditableListType::FilesAndUrls,
                Some(&filter),
                start.as_deref(),
            );
            if let Some(n) = p.add_int(v::S_NETWORK_CACHING, "Mise en cache réseau", 100, 60000, 10) {
                n.int_set_suffix(Some(" ms"));
            }
            p.add_int(v::S_TRACK, "Piste audio", 1, 10, 1);
            p.add_bool(v::S_SUBTITLE_ENABLE, "Activer les sous-titres");
            p.add_int(v::S_SUBTITLE_TRACK, "Piste de sous-titre", 1, 1000, 1);
        }
        "text_gdiplus" | "text_gdiplus_v2" | "text_gdiplus_v3" => {
            p.add_font("font", "Police");
            if let Some(b) = p.add_bool("read_from_file", "Lire à partir d'un fichier") {
                b.set_modified_callback(|props, _, s| {
                    let on = s.get_bool("read_from_file");
                    vis(props, "text", !on);
                    vis(props, "file", on);
                    true
                });
            }
            let start = folder_of(s.get_string("file"));
            p.add_text("text", "Texte", TextType::Multiline);
            p.add_path(
                "file",
                "Fichier texte (UTF-8)",
                PathType::File,
                Some("Fichiers texte (*.txt);;Tous les fichiers (*.*)"),
                start.as_deref(),
            );
            p.add_bool("antialiasing", "Activer le lissage de la police");
            if let Some(l) = p.add_list("transform", "Transformer le texte", ComboType::List, ComboFormat::Int) {
                l.list_add_int("Aucune", 0);
                l.list_add_int("Majuscules", 1);
                l.list_add_int("Minuscules", 2);
                l.list_add_int("Capitalisation des mots", 3);
            }
            p.add_bool("vertical", "Vertical");
            p.add_color("color", "Couleur");
            if let Some(n) = p.add_int_slider("opacity", "Opacité", 0, 100, 1) {
                n.int_set_suffix(Some("%"));
            }
            if let Some(b) = p.add_bool("gradient", "Dégradé") {
                b.set_modified_callback(|props, _, s| {
                    let on = s.get_bool("gradient");
                    for k in ["gradient_color", "gradient_opacity", "gradient_dir"] {
                        vis(props, k, on);
                    }
                    true
                });
            }
            p.add_color("gradient_color", "Couleur du dégradé");
            if let Some(n) = p.add_int_slider("gradient_opacity", "Opacité du dégradé", 0, 100, 1) {
                n.int_set_suffix(Some("%"));
            }
            p.add_float_slider("gradient_dir", "Direction du dégradé", 0.0, 360.0, 0.1);
            p.add_color("bk_color", "Couleur de l'arrière-plan");
            if let Some(n) = p.add_int_slider("bk_opacity", "Transparence de l'arrière-plan", 0, 100, 1) {
                n.int_set_suffix(Some("%"));
            }
            if let Some(l) = p.add_list("align", "Alignement", ComboType::List, ComboFormat::String) {
                l.list_add_string("À gauche", "left");
                l.list_add_string("Centré", "center");
                l.list_add_string("À droite", "right");
            }
            if let Some(l) = p.add_list("valign", "Alignement vertical", ComboType::List, ComboFormat::String) {
                l.list_add_string("En haut", "top");
                l.list_add_string("Centré", "center");
                l.list_add_string("En bas", "bottom");
            }
            if let Some(b) = p.add_bool("outline", "Contour") {
                b.set_modified_callback(|props, _, s| {
                    let on = s.get_bool("outline");
                    for k in ["outline_size", "outline_color", "outline_opacity"] {
                        vis(props, k, on);
                    }
                    true
                });
            }
            p.add_int("outline_size", "Épaisseur du contour", 1, 20, 1);
            p.add_color("outline_color", "Couleur du contour");
            if let Some(n) = p.add_int_slider("outline_opacity", "Opacité du contour", 0, 100, 1) {
                n.int_set_suffix(Some("%"));
            }
            if let Some(b) = p.add_bool("chatlog", "Mode discussion") {
                b.set_modified_callback(|props, _, s| {
                    let on = s.get_bool("chatlog");
                    vis(props, "chatlog_lines", on);
                    true
                });
            }
            p.add_int("chatlog_lines", "Lignes de discussion", 1, 1000, 1);
            if let Some(b) = p.add_bool("extents", "Utiliser une taille personnalisée") {
                b.set_modified_callback(|props, _, s| {
                    let on = s.get_bool("extents");
                    for k in ["extents_wrap", "extents_cx", "extents_cy"] {
                        vis(props, k, on);
                    }
                    true
                });
            }
            p.add_int("extents_cx", "Largeur", 32, 8000, 1);
            p.add_int("extents_cy", "Hauteur", 32, 8000, 1);
            p.add_bool("extents_wrap", "Retour à la ligne automatique");
        }
        "ffmpeg_source" => {
            if let Some(b) = p.add_bool("is_local_file", "Fichier local") {
                b.set_modified_callback(|props, _, s| {
                    let on = s.get_bool("is_local_file");
                    for k in ["input", "input_format", "buffering_mb", "seekable", "reconnect_delay_sec"] {
                        vis(props, k, !on);
                    }
                    for k in ["local_file", "looping", "speed_percent"] {
                        vis(props, k, on);
                    }
                    true
                });
            }
            let start = folder_of(s.get_string("local_file"));
            p.add_path("local_file", "Fichier local", PathType::File, Some(MEDIA_FILTER), start.as_deref());
            p.add_bool("looping", "Lire en boucle");
            p.add_bool("restart_on_activate", "Reprendre depuis le début quand cette source redevient active");
            if let Some(n) = p.add_int_slider("buffering_mb", "Tampon réseau (Mo)", 0, 16, 1) {
                n.int_set_suffix(Some(" MB"));
            }
            p.add_text("input", "Entrée", TextType::Default);
            p.add_text("input_format", "Format d'entrée", TextType::Default);
            if let Some(n) = p.add_int_slider("reconnect_delay_sec", "Délai de reconnexion", 1, 60, 1) {
                n.int_set_suffix(Some(" S"));
            }
            p.add_bool("hw_decode", "Utiliser le décodage matériel (si disponible)");
            p.add_bool("clear_on_media_end", "Ne rien afficher lorsque la lecture se termine");
            if let Some(b) = p.add_bool("close_when_inactive", "Fermer le fichier quand cette source est inactive") {
                b.set_long_description(Some(
                    "Ferme le fichier lorsque la source ne s'affiche pas sur le stream ou\nl'enregistrement. \
Cela permet de modifier le fichier lorsque la source n'est pas active,\nmais il peut y avoir un délai de démarrage \
lorsque la source se réactive.",
                ));
            }
            if let Some(n) = p.add_int_slider("speed_percent", "Vitesse", 1, 200, 1) {
                n.int_set_suffix(Some("%"));
            }
            if let Some(l) = p.add_list("color_range", "Gamme de couleurs YUV", ComboType::List, ComboFormat::Int) {
                l.list_add_int("Auto", 0);
                l.list_add_int("Limité", 1);
                l.list_add_int("Complète", 2);
            }
            p.add_bool("linear_alpha", "Appliquer l'alpha dans l'espace linéaire");
            p.add_bool("seekable", "Navigable");
            if let Some(t) = p.add_text("ffmpeg_options", "Options FFmpeg", TextType::Default) {
                t.set_long_description(Some(
                    "Vous permet de définir les options FFmpeg. Les options ne sont acceptées qu'au format \
option=valeur.\nIl est possible de définir plusieurs options en les séparant par un espace.\nExemple : \
rtsp_transport=tcp rtsp_flags=prefer_tcp",
                ));
            }
        }
        "browser_source" => {
            if let Some(b) = p.add_bool("is_local_file", "Fichier local") {
                b.set_modified_callback(|props, _, s| {
                    let on = s.get_bool("is_local_file");
                    vis(props, "url", !on);
                    vis(props, "local_file", on);
                    true
                });
            }
            let start = folder_of(s.get_string("url"));
            p.add_path("local_file", "Fichier local", PathType::File, Some("*.*"), start.as_deref());
            p.add_text("url", "URL", TextType::Default);
            p.add_int("width", "Largeur", 1, 8192, 1);
            p.add_int("height", "Hauteur", 1, 8192, 1);
            p.add_bool("reroute_audio", "Contrôler l'audio via OBS");
            if let Some(b) = p.add_bool("fps_custom", "Définir manuellement le débit d'images (FPS)") {
                b.set_modified_callback(|props, _, s| {
                    let on = s.get_bool("fps_custom");
                    vis(props, "fps", on);
                    true
                });
            }
            p.add_int("fps", "Images par seconde", 1, 60, 1);
            if let Some(t) = p.add_text("css", "CSS personnalisé", TextType::Multiline) {
                t.text_set_monospace(true);
            }
            p.add_bool("shutdown", "Désactiver la source quand elle n'est pas visible");
            p.add_bool("restart_when_active", "Rafraîchir le navigateur lorsque la scène devient active");
            if let Some(l) =
                p.add_list("webpage_control_level", "Permissions de la page", ComboType::List, ComboFormat::Int)
            {
                l.list_add_int("Aucun accès à OBS", 0);
                l.list_add_int("Accès en lecture aux informations d'état OBS", 1);
                l.list_add_int(
                    "Accès en lecture aux informations utilisateur (Collection de scène actuelle, Transitions)",
                    2,
                );
                l.list_add_int("Accès basique à OBS (enregistrer le tampon de relecture, etc.)", 3);
                l.list_add_int(
                    "Accès avancé à OBS (Changement de scène, Démarrer/Arrêter le tampon de relecture, etc.)",
                    4,
                );
                l.list_add_int("Accès complet à OBS (Démarrer/Arrêter le stream sans avertissement, etc.)", 5);
            }
            p.add_button("refreshnocache", "Rafraîchir le cache de cette page", |_, _| false);
        }
        "monitor_capture" => {
            let build = windows_build();
            if let Some(l) = p.add_list("method", "Méthode de capture", ComboType::List, ComboFormat::Int) {
                l.list_add_int("Automatique", 0);
                l.list_add_int("Moderne (WGC)", 2);
                l.list_add_int("Hérité (DXGI)", 1);
                l.list_item_disable(1, build < WGC_BUILD);
                // `display_capture_method_changed` cherche « cursor », qui
                // n'existe pas ici (« capture_cursor ») : rien ne bouge, comme
                // dans OBS.
            }
            if let Some(l) = p.add_list("monitor_id", "Écran", ComboType::List, ComboFormat::String) {
                if s.get_string("monitor_id") == INVALID_DISPLAY {
                    l.list_add_string("[Sélectionnez un écran à capturer]", INVALID_DISPLAY);
                    l.list_item_disable(0, true);
                }
                for m in cached_monitors() {
                    l.list_add_string(&m.description("Écran principal"), &m.id);
                }
            }
            p.add_bool("capture_cursor", "Capturer le curseur");
            p.add_bool("force_sdr", "Forcer le SDR");
        }
        "window_capture" => {
            let build = windows_build();
            if let Some(l) = p.add_list("window", "Fenêtre", ComboType::List, ComboFormat::String) {
                if WindowInfo::decode(s.get_string("window")).is_none() {
                    l.list_add_string("[Sélectionnez une fenêtre à capturer]", "");
                    l.list_item_disable(0, true);
                }
                for w in cached_windows(SearchMode::ExcludeMinimized) {
                    l.list_add_string(&w.description(), &w.encoded());
                }
                l.set_modified_callback(|props, _, s| {
                    wc_visibility(props, s);
                    keep_window_setting(props, s, "window", 0);
                    true
                });
            }
            if let Some(l) = p.add_list("method", "Méthode de capture", ComboType::List, ComboFormat::Int) {
                l.list_add_int("Automatique", 0);
                l.list_add_int("Moderne (WGC)", 2);
                l.list_add_int("Hérité (BitBlt)", 1);
                l.list_item_disable(1, build < WGC_BUILD);
                l.set_modified_callback(|props, _, s| {
                    wc_visibility(props, s);
                    true
                });
            }
            priority_list(&mut p);
            add_compat_info(&mut p);
            if build >= PROCESS_AUDIO_BUILD
                && let Some(b) = p.add_bool("capture_audio", "Capture audio (BÊTA)")
            {
                b.set_long_description(Some(CAPTURE_AUDIO_TT));
            }
            p.add_bool("cursor", "Capturer le curseur");
            p.add_bool("compatibility", "Compatibilité multi-cartes graphiques");
            p.add_bool("client_area", "Zone cliente");
            p.add_bool("force_sdr", "Forcer le SDR");
        }
        "game_capture" => {
            if let Some(l) = p.add_list("capture_mode", "Mode", ComboType::List, ComboFormat::String) {
                l.list_add_string("Capturer les applications en plein écran", "any_fullscreen");
                l.list_add_string("Capturer une fenêtre spécifique", "window");
                l.list_add_string("Capturer la fenêtre au premier plan via un raccourci clavier", "hotkey");
                l.set_modified_callback(|props, _, s| {
                    let window = if older_game_format(s) {
                        !s.get_bool("capture_any_fullscreen")
                    } else {
                        s.get_string("capture_mode") == "window"
                    };
                    vis(props, "window", window);
                    vis(props, "priority", window);
                    true
                });
            }
            if let Some(l) = p.add_list("window", "Fenêtre", ComboType::List, ComboFormat::String) {
                l.list_add_string("", "");
                for w in cached_windows(SearchMode::IncludeMinimized) {
                    if !game_blacklisted(&w.exe) {
                        l.list_add_string(&w.description(), &w.encoded());
                    }
                }
                l.set_modified_callback(|props, _, s| {
                    let modified = keep_window_setting(props, s, "window", 1);
                    let any = if older_game_format(s) {
                        s.get_bool("capture_any_fullscreen")
                    } else {
                        matches!(s.get_string("capture_mode"), "any_fullscreen" | "hotkey")
                    };
                    if any {
                        return modified;
                    }
                    let w = WindowInfo::decode(s.get_string("window"));
                    set_compat(props, check_compat(w.as_ref(), CompatKind::Game));
                    true
                });
            }
            priority_list(&mut p);
            add_compat_info(&mut p);
            if windows_build() >= PROCESS_AUDIO_BUILD
                && let Some(b) = p.add_bool("capture_audio", "Capture audio (BÊTA)")
            {
                b.set_long_description(Some(CAPTURE_AUDIO_TT));
            }
            p.add_bool("sli_compatibility", "Mode de capture SLI/Crossfire (Lent)");
            p.add_bool("allow_transparency", "Autoriser la transparence");
            p.add_bool("premultiplied_alpha", "Valeurs alpha prémultipliées");
            p.add_bool("limit_framerate", "Limiter la fréquence d'images de la capture");
            p.add_bool("capture_cursor", "Capturer le curseur");
            p.add_bool("anti_cheat_hook", "Utiliser la méthode de capture compatible anti-triche");
            p.add_bool("capture_overlays", "Capturer les surcouches tierces (comme Steam)");
            if let Some(l) = p.add_list("hook_rate", "Vitesse de capture", ComboType::List, ComboFormat::Int) {
                l.list_add_int("Lente", 0);
                l.list_add_int("Normal (recommandé)", 1);
                l.list_add_int("Rapide", 2);
                l.list_add_int("La plus rapide", 3);
            }
            if let Some(l) =
                p.add_list("rgb10a2_space", "Espace de couleurs RGB10A2", ComboType::List, ComboFormat::String)
            {
                l.list_add_string("sRGB", "srgb");
                l.list_add_string("Rec. 2100 (PQ)", "2100pq");
            }
        }
        "wasapi_process_output_capture" => {
            if let Some(l) = p.add_list("window", "Fenêtre", ComboType::List, ComboFormat::String) {
                for w in cached_windows(SearchMode::IncludeMinimized) {
                    l.list_add_string(&w.description(), &w.encoded());
                }
                l.set_modified_callback(|props, _, s| {
                    keep_window_setting(props, s, "window", 0);
                    true
                });
            }
            priority_list(&mut p);
        }
        "wasapi_input_capture" | "wasapi_output_capture" => {
            let devices = audio_devices(versioned_id == "wasapi_input_capture");
            if let Some(l) = p.add_list("device_id", "Périphérique", ComboType::List, ComboFormat::String) {
                if !devices.is_empty() {
                    l.list_add_string("Par défaut", "default");
                }
                for (name, id) in &devices {
                    l.list_add_string(name, id);
                }
            }
            p.add_bool("use_device_timing", "Utiliser l'horodatage du périphérique");
        }
        _ => return None,
    }
    Some(p)
}

/// Périphériques audio actifs (`GetWASAPIAudioDevices`) : nom et
/// identifiant WASAPI, relus au plus toutes les trois secondes.
pub(crate) fn audio_devices(input: bool) -> Vec<(String, String)> {
    use cpal::traits::{DeviceTrait, HostTrait};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    type List = Vec<(String, String)>;
    static CACHE: Mutex<Option<(Instant, List, List)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if c.as_ref().is_none_or(|(t, _, _)| t.elapsed() > Duration::from_secs(3)) {
        let host = cpal::default_host();
        let read = |it: Option<Box<dyn Iterator<Item = cpal::Device>>>| -> List {
            it.into_iter()
                .flatten()
                .filter_map(|d| Some((d.description().ok()?.name().to_owned(), d.id().ok()?.id().to_string())))
                .collect()
        };
        let inputs = read(host.input_devices().ok().map(|i| Box::new(i) as Box<dyn Iterator<Item = cpal::Device>>));
        let outputs = read(host.output_devices().ok().map(|i| Box::new(i) as Box<dyn Iterator<Item = cpal::Device>>));
        *c = Some((Instant::now(), inputs, outputs));
    }
    let (_, inputs, outputs) = c.as_ref().expect("rempli juste avant");
    if input { inputs.clone() } else { outputs.clone() }
}

/// Réglages effectifs : ceux de la source, valeurs par défaut du type en
/// dessous.
pub fn effective(versioned_id: &str, settings: &Data, base: (u32, u32)) -> Data {
    let mut s = settings.clone();
    defaults(versioned_id, base, &mut s);
    s
}

/// Liste prête à dessiner : propriétés du type, rappels appliqués
/// (`obs_properties_apply_settings`).
pub fn build(versioned_id: &str, settings: &Data, base: (u32, u32)) -> Option<(Properties, Data)> {
    let mut eff = effective(versioned_id, settings, base);
    let mut p = properties(versioned_id, &eff, base)?;
    p.apply_settings(&mut eff);
    Some((p, eff))
}

// ------------------------------------------------------------ modifications

/// Une valeur posée par la vue.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Bool(bool),
    Int(i64),
    Double(f64),
    Str(String),
    Obj(Data),
    Array(DataArray),
    /// Bouton cliqué : l'action revient à l'application, rien à écrire.
    Click,
}

pub fn apply(s: &mut Data, key: &str, e: Edit) {
    match e {
        // « Convert Shader » d'obs-shaderfilter (filtre et transition) : le
        // bouton réécrit le texte du shader.
        Edit::Click if key == crate::shader_convert::BUTTON => crate::shader_convert::apply(s),
        Edit::Click => {}
        Edit::Bool(v) => s.set_bool(key, v),
        Edit::Int(v) => s.set_int(key, v),
        Edit::Double(v) => s.set_double(key, v),
        Edit::Str(v) => s.set_string(key, &v),
        Edit::Obj(v) => s.set_obj(key, v),
        Edit::Array(v) => s.set_array(key, v),
    }
}

/// Couleur d'OBS (`0xAABBGGRR`) en octets RVBA.
fn rgba(c: i64) -> [u8; 4] {
    let c = c as u32;
    [c as u8, (c >> 8) as u8, (c >> 16) as u8, (c >> 24) as u8]
}

fn obs_int(c: [u8; 4]) -> i64 {
    i64::from(u32::from_le_bytes(c))
}

/// Filtre de fichiers d'OBS (`Nom (*.a *.b);;…`) pour le sélecteur.
pub fn parse_filter(f: &str) -> Vec<(String, Vec<String>)> {
    f.split(";;")
        .filter_map(|part| {
            let part = part.trim();
            if part.is_empty() {
                return None;
            }
            let (name, pats) = match (part.find('('), part.rfind(')')) {
                (Some(a), Some(b)) if a < b => (part[..a].trim(), &part[a + 1..b]),
                _ => ("", part),
            };
            let exts: Vec<String> = pats
                .split_whitespace()
                .map(|p| {
                    let e = p.trim_start_matches('*').trim_start_matches('.');
                    if e.is_empty() || e == "*" { "*".to_owned() } else { e.to_owned() }
                })
                .collect();
            let name = if name.is_empty() { pats.trim().to_owned() } else { name.to_owned() };
            (!exts.is_empty()).then_some((name, exts))
        })
        .collect()
}

fn file_dialog(filter: Option<&str>, start: Option<&str>) -> rfd::FileDialog {
    let mut d = rfd::FileDialog::new();
    for (name, exts) in parse_filter(filter.unwrap_or("")) {
        d = d.add_filter(name, &exts);
    }
    if let Some(dir) = start.filter(|p| !p.is_empty()) {
        d = d.set_directory(dir);
    }
    d
}

// ------------------------------------------------------------ captures

/// `INVALID_DISPLAY` de la capture d'écran.
const INVALID_DISPLAY: &str = "DUMMY";
/// Windows 10 1903 : Windows Graphics Capture (`wgc_supported`).
const WGC_BUILD: u32 = 18362;
/// Windows 10 2004 : curseur WGC réglable et audio d'une application.
const PROCESS_AUDIO_BUILD: u32 = 19041;

const CAPTURE_AUDIO_TT: &str = "Lorsque cette option est activée, elle crée une source \"Capture audio de \
l'application\" qui se met automatiquement à jour en fonction de la fenêtre/application capturée.\nNotez que si \
l'audio du bureau est configuré, cela pourrait entraîner un écho.";

#[cfg(windows)]
fn windows_build() -> u32 {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(obs_platform::capture::windows_build)
}

#[cfg(not(windows))]
fn windows_build() -> u32 {
    0
}

/// Listes relues au plus toutes les deux secondes (la fenêtre se redessine
/// à chaque image).
struct Lists {
    at: std::time::Instant,
    visible: Vec<WindowInfo>,
    all: Vec<WindowInfo>,
    monitors: Vec<MonitorInfo>,
}

fn lists<R>(f: impl FnOnce(&Lists) -> R) -> R {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<Lists>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if c.as_ref().is_none_or(|l| l.at.elapsed() > std::time::Duration::from_secs(2)) {
        #[cfg(windows)]
        let (visible, all, monitors) = (
            obs_platform::capture::windows(SearchMode::ExcludeMinimized, |_| true),
            obs_platform::capture::windows(SearchMode::IncludeMinimized, |_| true),
            obs_platform::capture::monitors(),
        );
        #[cfg(not(windows))]
        let (visible, all, monitors) = (Vec::new(), Vec::new(), Vec::new());
        *c = Some(Lists { at: std::time::Instant::now(), visible, all, monitors });
    }
    f(c.as_ref().expect("rempli juste avant"))
}

fn cached_windows(mode: SearchMode) -> Vec<WindowInfo> {
    lists(|l| if mode == SearchMode::ExcludeMinimized { l.visible.clone() } else { l.all.clone() })
}

pub(crate) fn cached_monitors() -> Vec<MonitorInfo> {
    lists(|l| l.monitors.clone())
}

/// Liste « Critères d'association de fenêtre » (`window_priority`).
fn priority_list(p: &mut Properties) {
    if let Some(l) = p.add_list("priority", "Critères d'association de fenêtre", ComboType::List, ComboFormat::Int) {
        l.list_add_int("Le nom de fenêtre doit correspondre", 1);
        l.list_add_int("Titre correspondant, sinon trouver une fenêtre de même type", 0);
        l.list_add_int("Titre correspondant, sinon trouver une fenêtre du même exécutable", 2);
    }
}

/// `obs_properties_add_text(…, "compat_info", NULL, OBS_TEXT_INFO)`, inactif.
fn add_compat_info(p: &mut Properties) {
    let d = obs_properties::TextData {
        text_type: TextType::Info,
        monospace: false,
        info_type: TextInfoType::Normal,
        info_word_wrap: true,
    };
    if let Some(t) = p.add(obs_properties::Property::new("compat_info", None, PropertyKind::Text(d))) {
        t.set_enabled(false);
    }
}

/// `ms_check_window_property_setting` : une fenêtre enregistrée absente de
/// la liste y est remise, grisée, au rang `idx`.
fn keep_window_setting(props: &mut Properties, s: &Data, key: &str, idx: usize) -> bool {
    let cur = s.get_string(key);
    let Some(p) = props.get_mut(key) else { return false };
    let listed = p
        .list()
        .is_some_and(|l| l.items.iter().any(|i| matches!(&i.value, ListValue::String(Some(v)) if v.as_str() == cur)));
    if cur.is_empty() || listed {
        return false;
    }
    let w = WindowInfo::decode(cur).unwrap_or_default();
    p.list_insert(idx, Some(&format!("[{}]: {}", w.exe, w.title)), ListValue::String(Some(cur.into())));
    p.list_item_disable(idx, true);
    true
}

/// `choose_method` de la capture de fenêtre : 1 BitBlt, 2 WGC.
fn wc_method(method: i64, class: Option<&str>) -> i64 {
    const PARTIAL: [&str; 2] = ["chrome", "mozilla"];
    const WHOLE: [&str; 17] = [
        "ApplicationFrameWindow",
        "Windows.UI.Core.CoreWindow",
        "WinUIDesktopWin32WindowClass",
        "GAMINGSERVICESUI_HOSTING_WINDOW_CLASS",
        "XLMAIN",
        "PPTFrameClass",
        "screenClass",
        "PodiumParent",
        "OpusApp",
        "OMain",
        "Framework::CFrame",
        "rctrl_renwnd32",
        "MSWinPub",
        "OfficeApp-Frame",
        "WindowsWebview2Wrapper",
        "SDL_app",
        "WINDOWSCLIENT",
    ];
    if windows_build() < WGC_BUILD {
        return 1;
    }
    if method != 0 {
        return method;
    }
    let Some(class) = class else { return 1 };
    let low = class.to_lowercase();
    if PARTIAL.iter().any(|c| low.contains(c)) || WHOLE.iter().any(|c| c.eq_ignore_ascii_case(class)) { 2 } else { 1 }
}

/// `update_settings_visibility` puis `wc_check_compatibility`.
fn wc_visibility(props: &mut Properties, s: &Data) {
    let w = WindowInfo::decode(s.get_string("window"));
    let method = wc_method(s.get_int("method"), w.as_ref().map(|w| w.class.as_str()));
    let (bitblt, wgc) = (method == 1, method == 2);
    let cursor_toggle = wgc && windows_build() >= PROCESS_AUDIO_BUILD;
    vis(props, "cursor", bitblt || cursor_toggle);
    vis(props, "compatibility", bitblt);
    vis(props, "client_area", wgc);
    vis(props, "force_sdr", wgc);
    let kind = if wgc { CompatKind::WindowWgc } else { CompatKind::WindowBitblt };
    set_compat(props, check_compat(w.as_ref(), kind));
}

fn set_compat(props: &mut Properties, compat: Option<(i64, String)>) {
    let Some(p) = props.get_mut("compat_info") else { return };
    match compat {
        Some((severity, message)) => {
            p.set_long_description(Some(&message));
            p.text_set_info_type(match severity {
                1 => TextInfoType::Warning,
                2 => TextInfoType::Error,
                _ => TextInfoType::Normal,
            });
            p.set_visible(true);
        }
        None => {
            p.set_visible(false);
        }
    }
}

/// `using_older_non_mode_format`
fn older_game_format(s: &Data) -> bool {
    s.has_user_value("capture_any_fullscreen") && !s.has_user_value("capture_mode")
}

/// `is_blacklisted_exe` de la capture de jeu.
fn game_blacklisted(exe: &str) -> bool {
    const LIST: [&str; 20] = [
        "explorer",
        "steam",
        "battle.net",
        "galaxyclient",
        "skype",
        "uplay",
        "origin",
        "devenv",
        "taskmgr",
        "chrome",
        "discord",
        "firefox",
        "systemsettings",
        "applicationframehost",
        "cmd",
        "shellexperiencehost",
        "winstore.app",
        "searchui",
        "lockapp",
        "windowsinternal.composableshell.experiences.textinput.inputapp",
    ];
    LIST.iter().any(|b| format!("{b}.exe").eq_ignore_ascii_case(exe))
}

/// Type de capture pour la base de compatibilité (`source_type`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum CompatKind {
    Game,
    WindowBitblt,
    WindowWgc,
}

/// Libellés français des messages de la base (`win-capture/fr-FR.ini`).
fn compat_text(key: &str) -> Option<&'static str> {
    Some(match key {
        "Compatibility.GameCapture.Admin" => {
            "%name% peut nécessiter qu'OBS soit exécuté en tant qu'administrateur pour utiliser la capture de jeu."
        }
        "Compatibility.GameCapture.Blocked" => {
            "%name% ne peut pas être capturé via la capture de jeu. Utilisez plutôt la capture de fenêtre ou la capture d'écran."
        }
        "Compatibility.GameCapture.Blocked.Applications" => {
            "Les applications %name% ne peuvent pas être capturées via la capture de jeu. Utilisez plutôt la capture de fenêtre ou la capture d'écran."
        }
        "Compatibility.GameCapture.Blocked.Applications.Built" => {
            "Les jeux créés avec %name% ne peuvent pas être capturés via la capture de jeu. Utilisez plutôt la capture de fenêtre ou la capture d'écran."
        }
        "Compatibility.GameCapture.WrongGPU" => {
            "Si l'aperçu est vide, assurez-vous que %name% s'exécute sur le même GPU qu'OBS."
        }
        "Compatibility.WindowCapture.BitBlt" => {
            "%name% peut ne pas être capturable en utilisant la méthode de capture sélectionnée (BitBlt)."
        }
        "Compatibility.WindowCapture.BitBlt.Applications" => {
            "Les applications %name% pourraient ne pas être capturées en utilisant la méthode de capture sélectionnée (BitBlt)."
        }
        "Compatibility.WindowCapture.BitBlt.Applications.Based" => {
            "Les applications basées sur %name% pourraient ne pas être capturées en utilisant la méthode de capture sélectionnée (BitBlt)."
        }
        "Compatibility.Application.CSGO" => {
            "%name% peut nécessiter l'option de lancement -allow_third_party_software pour utiliser la capture de jeu."
        }
        "Compatibility.Application.Minecraft" => {
            "Si vous rencontrez des problèmes pour capturer Minecraft: Édition Java, consultez notre guide de dépannage."
        }
        _ => return None,
    })
}

/// Entrées de `compatibility.json` (`open_compat_file`) : celui mis à jour
/// par OBS dans sa configuration, sinon celui de son installation.
fn compat_entries() -> &'static [serde_json::Value] {
    static ENTRIES: OnceLock<Vec<serde_json::Value>> = OnceLock::new();
    ENTRIES.get_or_init(|| {
        let mut files = Vec::new();
        if let Some(appdata) = std::env::var_os("APPDATA") {
            files.push(
                std::path::PathBuf::from(appdata).join("obs-studio/plugin_config/win-capture/compatibility.json"),
            );
        }
        if let Some(root) = crate::encoder_props::obs_root() {
            files.push(root.join("data/obs-plugins/win-capture/compatibility.json"));
        }
        files
            .iter()
            .find_map(|f| {
                let root: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(f).ok()?).ok()?;
                // `COMPAT_FORMAT_VERSION`
                (root.get("format_version")?.as_i64()? == 1).then_some(())?;
                root.get("entries")?.as_array().cloned()
            })
            .unwrap_or_default()
    })
}

/// `check_compatibility` : premier message de la base qui correspond.
fn check_compat(w: Option<&WindowInfo>, kind: CompatKind) -> Option<(i64, String)> {
    compat_match(compat_entries(), w, kind)
}

fn compat_match(entries: &[serde_json::Value], w: Option<&WindowInfo>, kind: CompatKind) -> Option<(i64, String)> {
    let text = |e: &serde_json::Value, k: &str| e.get(k).and_then(|v| v.as_str()).map(str::to_owned);
    let flag = |e: &serde_json::Value, k: &str| e.get(k).and_then(serde_json::Value::as_bool).unwrap_or(false);
    for e in entries {
        let applies = match kind {
            CompatKind::Game => flag(e, "game_capture"),
            CompatKind::WindowWgc => flag(e, "window_capture_wgc"),
            CompatKind::WindowBitblt => flag(e, "window_capture"),
        };
        if !applies {
            continue;
        }
        let m = e.get("match_flags").and_then(serde_json::Value::as_i64).unwrap_or(0);
        let (j_exe, j_title, j_class) = (
            text(e, "executable").unwrap_or_default(),
            text(e, "window_title").unwrap_or_default(),
            text(e, "window_class").unwrap_or_default(),
        );
        if m & 4 != 0 && w.is_none_or(|w| w.class != j_class) {
            continue;
        }
        if m & 1 != 0 && w.is_none_or(|w| !w.exe.eq_ignore_ascii_case(&j_exe)) {
            continue;
        }
        // Titre : début seulement (« Minecraft 1.18 »).
        if m & 2 != 0
            && w.is_none_or(|w| {
                let t = w.title.to_lowercase();
                !t.starts_with(&j_title.to_lowercase())
            })
        {
            continue;
        }
        let key = text(e, "translation_key").unwrap_or_default();
        let mut msg = compat_text(&key).map(str::to_owned).or_else(|| text(e, "message")).unwrap_or_default();
        msg = msg.replace("<code>", "").replace("</code>", "");
        if let Some(name) = text(e, "name")
            && msg.contains('%')
        {
            msg = msg.replace("%name%", &name);
        }
        if let Some(url) = text(e, "url").filter(|u| u.starts_with("https://")) {
            msg.push('\n');
            msg.push_str(&url);
        }
        let severity = e.get("severity").and_then(serde_json::Value::as_i64).unwrap_or(0);
        return Some((severity, msg));
    }
    None
}

// ------------------------------------------------------------ polices

/// Familles de polices installées (registre de Windows, machine et
/// utilisateur), triées.
pub fn font_families() -> &'static [String] {
    static FAMILIES: OnceLock<Vec<String>> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        let mut set = BTreeSet::new();
        #[cfg(windows)]
        {
            use winreg::RegKey;
            use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
            const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";
            for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
                if let Ok(k) = RegKey::predef(root).open_subkey(KEY) {
                    for (name, _) in k.enum_values().flatten() {
                        set.extend(family_names(&name));
                    }
                }
            }
        }
        set.into_iter().collect()
    })
}

/// Familles d'une entrée du registre (« Arial Bold Italic (TrueType) »,
/// « Cambria & Cambria Math (TrueType) ») : les variantes de style de GDI
/// (gras, italique) sont retirées, les graisses nommées restent des
/// familles (« Segoe UI Light »), comme GDI+ les voit.
pub fn family_names(value: &str) -> Vec<String> {
    let base = value.rsplit_once(" (").map_or(value, |(a, _)| a);
    base.split(" & ")
        .map(|n| {
            let mut n = n.trim();
            while let Some(rest) = ["Bold", "Italic", "Oblique", "Regular"]
                .iter()
                .find_map(|w| n.strip_suffix(w).filter(|r| r.ends_with(' ')))
            {
                n = rest.trim_end();
            }
            n.to_owned()
        })
        .filter(|n| !n.is_empty())
        .collect()
}

/// Style écrit par OBS d'après les drapeaux gras (1) et italique (2).
fn font_style(flags: i64) -> &'static str {
    match flags & 3 {
        1 => "Bold",
        2 => "Italic",
        3 => "Bold Italic",
        _ => "Regular",
    }
}

// ------------------------------------------------------------ vue

/// État de la vue entre deux images.
#[derive(Default)]
pub(crate) struct ViewState {
    /// Police en cours de choix (nom de la propriété).
    font_open: Option<String>,
    font_filter: String,
    /// Ligne choisie de chaque liste modifiable.
    list_sel: HashMap<String, usize>,
    /// Saisie d'une entrée de liste : propriété, ligne remplacée, texte.
    entry: Option<(String, Option<usize>, String)>,
    /// Mots de passe montrés.
    shown: BTreeSet<String>,
    /// Largeur des champs de la série de lignes en cours.
    field: f32,
}

/// Dessine les propriétés visibles ; les changements vont dans `edits`.
pub(crate) fn view(
    ui: &mut egui::Ui,
    props: &Properties,
    s: &Data,
    st: &mut ViewState,
    edits: &mut Vec<(String, Edit)>,
) {
    if props.is_empty() {
        ui.label(RichText::new("Aucune propriété disponible").color(ICON()));
        return;
    }
    sections(ui, props, s, st, edits);
}

fn label_cell(ui: &mut egui::Ui, p: &obs_properties::Property, with_text: bool) {
    label_cell_colored(ui, p, with_text, PARAGRAPH());
}

/// `errorLabel` d'OBS : libellé en rouge quand l'élément choisi est grisé.
fn label_cell_colored(ui: &mut egui::Ui, p: &obs_properties::Property, with_text: bool, color: Color32) {
    ui.horizontal(|ui| {
        if with_text {
            ui.label(RichText::new(p.description().unwrap_or(p.name())).color(color));
        }
        if let Some(tip) = p.long_description() {
            ui.label(RichText::new(icon::INFO).color(ICON())).on_hover_text(tip);
        }
    });
}

/// Lignes et groupes, dans l'ordre : un groupe prend toute la largeur, comme
/// son cadre (`QGroupBox`) dans OBS.
fn sections(ui: &mut egui::Ui, props: &Properties, s: &Data, st: &mut ViewState, edits: &mut Vec<(String, Edit)>) {
    let list: Vec<&obs_properties::Property> = props.iter().filter(|p| p.visible()).collect();
    for run in
        list.chunk_by(|a, b| !matches!(a.kind(), PropertyKind::Group(_)) && !matches!(b.kind(), PropertyKind::Group(_)))
    {
        if let [p] = run
            && let PropertyKind::Group(g) = p.kind()
        {
            group(ui, p, g, s, st, edits);
            continue;
        }
        // Champs aussi larges que possible, sans dépasser la fenêtre.
        let mut label = 150.0f32;
        for p in run.iter().filter(|p| {
            let info = matches!(p.kind(), PropertyKind::Text(d) if d.text_type == TextType::Info);
            !info && !matches!(p.kind(), PropertyKind::Bool | PropertyKind::Button(_))
        }) {
            let text = egui::WidgetText::from(p.description().unwrap_or(p.name()));
            let w = text.into_galley(ui, None, f32::INFINITY, egui::TextStyle::Body).size().x;
            label = label.max(w + if p.long_description().is_some() { 24.0 } else { 0.0 });
        }
        st.field = (ui.available_width() - label - 24.0).clamp(160.0, 360.0);
        egui::Grid::new(("lignes", run[0].name())).num_columns(2).spacing([16.0, 9.0]).min_col_width(150.0).show(
            ui,
            |ui| {
                rows(ui, run, s, st, edits);
            },
        );
    }
}

/// `AddGroup` : le cadre d'un groupe, son titre (ou sa case) au-dessus.
fn group(
    ui: &mut egui::Ui,
    p: &obs_properties::Property,
    g: &obs_properties::GroupData,
    s: &Data,
    st: &mut ViewState,
    edits: &mut Vec<(String, Edit)>,
) {
    let key = p.name().to_owned();
    let desc = p.description().unwrap_or(p.name()).to_owned();
    let checkable = g.group_type == obs_properties::GroupType::Checkable;
    let mut on = !checkable || s.get_bool(&key);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if checkable {
            if ui.add_enabled(p.enabled(), egui::Checkbox::new(&mut on, desc.as_str())).changed() {
                edits.push((key.clone(), Edit::Bool(on)));
            }
        } else {
            ui.label(RichText::new(desc.as_str()).color(TITLE()));
        }
        if let Some(tip) = p.long_description() {
            ui.label(RichText::new(icon::INFO).color(ICON())).on_hover_text(tip);
        }
    });
    ui.add_enabled_ui(on && p.enabled(), |ui| {
        egui::Frame::new().stroke(egui::Stroke::new(1.0, BORDER())).corner_radius(4).inner_margin(10).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.push_id(("groupe", &key), |ui| sections(ui, &g.content, s, st, edits));
        });
    });
    ui.add_space(6.0);
}

fn rows(
    ui: &mut egui::Ui,
    props: &[&obs_properties::Property],
    s: &Data,
    st: &mut ViewState,
    edits: &mut Vec<(String, Edit)>,
) {
    for p in props {
        let key = p.name().to_owned();
        let desc = p.description().unwrap_or(p.name()).to_owned();
        let mut edit = None;
        match p.kind() {
            PropertyKind::Bool => {
                label_cell(ui, p, false);
                let mut v = s.get_bool(&key);
                if ui.add_enabled(p.enabled(), egui::Checkbox::new(&mut v, desc.as_str())).changed() {
                    edit = Some(Edit::Bool(v));
                }
            }
            PropertyKind::Int(d) => {
                label_cell(ui, p, true);
                let mut v = s.get_int(&key);
                let suffix = d.suffix.as_deref().unwrap_or("").to_owned();
                let range = i64::from(d.min)..=i64::from(d.max);
                let r = ui.add_enabled_ui(p.enabled(), |ui| {
                    if d.number_type == NumberType::Slider {
                        ui.spacing_mut().slider_width = (st.field - 100.0).min(220.0);
                        ui.add(egui::Slider::new(&mut v, range).step_by(f64::from(d.step.max(1))).suffix(suffix))
                    } else {
                        ui.add(egui::DragValue::new(&mut v).range(range).speed(f64::from(d.step.max(1))).suffix(suffix))
                    }
                });
                let name = p.description().unwrap_or(p.name()).to_owned();
                r.inner.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, p.enabled(), &name));
                if r.inner.changed() {
                    edit = Some(Edit::Int(v));
                }
            }
            PropertyKind::Float(d) => {
                label_cell(ui, p, true);
                let mut v = s.get_double(&key);
                let suffix = d.suffix.as_deref().unwrap_or("").to_owned();
                let decimals = if d.step > 0.0 { (-d.step.log10().floor()).clamp(0.0, 6.0) as usize } else { 2 };
                let r = ui.add_enabled_ui(p.enabled(), |ui| {
                    if d.number_type == NumberType::Slider {
                        ui.spacing_mut().slider_width = (st.field - 100.0).min(220.0);
                        ui.add(
                            egui::Slider::new(&mut v, d.min..=d.max)
                                .step_by(d.step)
                                .fixed_decimals(decimals)
                                .suffix(suffix),
                        )
                    } else {
                        ui.add(
                            egui::DragValue::new(&mut v)
                                .range(d.min..=d.max)
                                .speed(d.step)
                                .fixed_decimals(decimals)
                                .suffix(suffix),
                        )
                    }
                });
                if r.inner.changed() {
                    edit = Some(Edit::Double(v));
                }
            }
            PropertyKind::Text(d) => {
                if d.text_type == TextType::Info {
                    // Message (avertissement de compatibilité…) : texte long,
                    // sinon valeur, avec ses liens. Sans valeur ni texte long,
                    // la description prend la place de la valeur et la ligne
                    // n'a pas de libellé (`AddText`, `OBS_TEXT_INFO`).
                    let bare = s.get_string(&key).is_empty() && p.long_description().is_none();
                    let desc = p.description().unwrap_or("");
                    ui.label(RichText::new(if bare { "" } else { desc }).color(PARAGRAPH()));
                    let (glyph, c) = match d.info_type {
                        TextInfoType::Warning => (icon::WARNING, INFO()),
                        TextInfoType::Error => (icon::WARNING_OCTAGON, WARNING()),
                        TextInfoType::Normal => (icon::INFO, PARAGRAPH()),
                    };
                    let text = if bare {
                        desc.to_owned()
                    } else {
                        p.long_description().unwrap_or(s.get_string(&key)).to_owned()
                    };
                    if text.is_empty() {
                        ui.label("");
                    } else {
                        ui.horizontal_top(|ui| {
                            ui.label(RichText::new(glyph).color(c));
                            ui.vertical(|ui| {
                                ui.set_max_width(st.field - 24.0);
                                for line in text.lines() {
                                    if line.starts_with("https://") {
                                        ui.hyperlink_to(line.trim_start_matches("https://"), line);
                                    } else {
                                        ui.label(RichText::new(line).color(c));
                                    }
                                }
                            });
                        });
                    }
                } else {
                    label_cell(ui, p, true);
                    let mut v = s.get_string(&key).to_owned();
                    let r = ui
                        .add_enabled_ui(p.enabled(), |ui| match d.text_type {
                            TextType::Multiline => {
                                let mut t = egui::TextEdit::multiline(&mut v).desired_rows(4).desired_width(st.field);
                                if d.monospace {
                                    t = t.font(egui::TextStyle::Monospace);
                                }
                                ui.add(t)
                            }
                            TextType::Password => {
                                ui.horizontal(|ui| {
                                    let shown = st.shown.contains(&key);
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut v)
                                            .password(!shown)
                                            .desired_width(st.field - 80.0),
                                    );
                                    if ui.button(if shown { "Masquer" } else { "Afficher" }).clicked() {
                                        if shown {
                                            st.shown.remove(&key);
                                        } else {
                                            st.shown.insert(key.clone());
                                        }
                                    }
                                    r
                                })
                                .inner
                            }
                            _ => ui.add(egui::TextEdit::singleline(&mut v).desired_width(st.field)),
                        })
                        .inner;
                    if r.changed() {
                        edit = Some(Edit::Str(v));
                    }
                }
            }
            PropertyKind::Path(d) => {
                label_cell(ui, p, true);
                let mut v = s.get_string(&key).to_owned();
                ui.add_enabled_ui(p.enabled(), |ui| {
                    ui.horizontal(|ui| {
                        if ui.add(egui::TextEdit::singleline(&mut v).desired_width(st.field - 90.0)).changed() {
                            edit = Some(Edit::Str(v.clone()));
                        }
                        if ui.button("Parcourir").clicked() {
                            let start = folder_of(&v).or_else(|| d.default_path.as_deref().map(str::to_owned));
                            let dialog = file_dialog(d.filter.as_deref(), start.as_deref());
                            let picked = match d.path_type {
                                PathType::File => dialog.pick_file(),
                                PathType::FileSave => dialog.save_file(),
                                PathType::Directory => dialog.pick_folder(),
                            };
                            if let Some(path) = picked {
                                // OBS écrit des barres obliques.
                                edit = Some(Edit::Str(path.to_string_lossy().replace('\\', "/")));
                            }
                        }
                    });
                });
            }
            PropertyKind::List(d) => {
                let warning = d.combo_type != ComboType::Editable
                    && d.items.iter().any(|it| it.disabled && list_value_eq(&it.value, s, &key));
                label_cell_colored(ui, p, true, if warning { WARNING() } else { PARAGRAPH() });
                edit = list_combo(ui, p.enabled(), &key, p.description().unwrap_or(p.name()), d, s, st.field);
            }
            PropertyKind::Color | PropertyKind::ColorAlpha => {
                label_cell(ui, p, true);
                let alpha = matches!(p.kind(), PropertyKind::ColorAlpha);
                let mut c = rgba(s.get_int(&key));
                ui.add_enabled_ui(p.enabled(), |ui| {
                    ui.horizontal(|ui| {
                        let changed = if alpha {
                            ui.color_edit_button_srgba_unmultiplied(&mut c)
                                .on_hover_text("Sélectionner une couleur")
                                .changed()
                        } else {
                            let mut rgb = [c[0], c[1], c[2]];
                            let r = ui.color_edit_button_srgb(&mut rgb).on_hover_text("Sélectionner une couleur");
                            c = [rgb[0], rgb[1], rgb[2], 0xFF];
                            r.changed()
                        };
                        let hex = if alpha {
                            format!("#{:02X}{:02X}{:02X}{:02X}", c[3], c[0], c[1], c[2])
                        } else {
                            format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
                        };
                        ui.label(RichText::new(hex).monospace().color(PARAGRAPH()));
                        if changed {
                            edit = Some(Edit::Int(obs_int(c)));
                        }
                    });
                });
            }
            PropertyKind::Font => {
                label_cell(ui, p, true);
                edit = font_cell(ui, p.enabled(), &key, s, st);
            }
            PropertyKind::EditableList(d) => {
                label_cell(ui, p, true);
                edit = editable_list(ui, p.enabled(), &key, &desc, d, s, st);
            }
            // Dessiné par `sections`.
            PropertyKind::Group(_) => {}
            PropertyKind::Button(_) => {
                // `AddButton` : bouton du texte de la propriété, sans libellé.
                label_cell(ui, p, false);
                if ui.add_enabled(p.enabled(), egui::Button::new(desc.as_str())).clicked() {
                    edit = Some(Edit::Click);
                }
            }
            PropertyKind::FrameRate(_) => {
                // Aucun type porté n'en a encore : rien à montrer plutôt
                // qu'un contrôle sans effet.
                continue;
            }
        }
        ui.end_row();
        if let Some(e) = edit {
            edits.push((key, e));
        }
    }
}

fn list_value_eq(v: &ListValue, s: &Data, key: &str) -> bool {
    match v {
        ListValue::Int(i) => s.get_int(key) == *i,
        ListValue::Float(f) => (s.get_double(key) - f).abs() < 1e-9,
        ListValue::Bool(b) => s.get_bool(key) == *b,
        ListValue::String(t) => s.get_string(key) == t.as_deref().unwrap_or(""),
    }
}

/// La valeur autoselect de la clé vaut-elle cet élément ?
fn autoselect_eq(v: &ListValue, s: &Data, key: &str) -> bool {
    s.has_autoselect_value(key)
        && match v {
            ListValue::Int(i) => s.get_autoselect_int(key) == *i,
            ListValue::Float(f) => (s.get_autoselect_double(key) - f).abs() < 1e-9,
            ListValue::Bool(b) => s.get_autoselect_bool(key) == *b,
            ListValue::String(t) => s.get_autoselect_string(key) == t.as_deref().unwrap_or(""),
        }
}

fn list_edit(v: &ListValue) -> Edit {
    match v {
        ListValue::Int(i) => Edit::Int(*i),
        ListValue::Float(f) => Edit::Double(*f),
        ListValue::Bool(b) => Edit::Bool(*b),
        ListValue::String(t) => Edit::Str(t.as_deref().unwrap_or("").to_owned()),
    }
}

fn list_combo(
    ui: &mut egui::Ui,
    enabled: bool,
    key: &str,
    name: &str,
    d: &obs_properties::ListData,
    s: &Data,
    width: f32,
) -> Option<Edit> {
    let mut edit = None;
    ui.add_enabled_ui(enabled, |ui| {
        if d.combo_type == ComboType::Editable {
            ui.horizontal(|ui| {
                let mut v = s.get_string(key).to_owned();
                if ui.add(egui::TextEdit::singleline(&mut v).desired_width((width - 60.0).min(240.0))).changed() {
                    edit = Some(Edit::Str(v));
                }
                egui::ComboBox::from_id_salt(("liste", key)).selected_text("").width(28.0).show_ui(ui, |ui| {
                    for it in &d.items {
                        let name = it.name.as_deref().unwrap_or("");
                        if ui.add_enabled(!it.disabled, egui::Button::selectable(false, name)).clicked() {
                            edit = Some(list_edit(&it.value));
                        }
                    }
                });
            });
            return;
        }
        let idx = d.items.iter().position(|it| list_value_eq(&it.value, s, key));
        let current = idx.map(|i| &d.items[i]);
        // Valeur choisie par le type (`obs_data_set_autoselect_*`) : OBS
        // l'ajoute au nom de l'élément choisi.
        let auto_name = idx.and_then(|i| {
            let a = d.items.iter().position(|it| autoselect_eq(&it.value, s, key))?;
            (a != i).then(|| {
                format!(
                    "{} (sélection automatique : {})",
                    d.items[i].name.as_deref().unwrap_or(""),
                    d.items[a].name.as_deref().unwrap_or("")
                )
            })
        });
        // Valeur absente d'une liste non vide : OBS prend le premier élément.
        if idx.is_none()
            && let Some(first) = d.items.first()
        {
            edit = Some(list_edit(&first.value));
        }
        let text = match current {
            Some(_) if auto_name.is_some() => auto_name.clone().unwrap_or_default(),
            Some(it) => it.name.as_deref().unwrap_or("").to_owned(),
            // Valeur absente de la liste : montrée telle quelle, comme OBS.
            None => match d.format {
                ComboFormat::Int => s.get_int(key).to_string(),
                ComboFormat::Float => s.get_double(key).to_string(),
                ComboFormat::Bool => s.get_bool(key).to_string(),
                _ => s.get_string(key).to_owned(),
            },
        };
        let r = egui::ComboBox::from_id_salt(("liste", key)).selected_text(text).width(width).show_ui(ui, |ui| {
            for (i, it) in d.items.iter().enumerate() {
                let sel = idx == Some(i);
                let name = match &auto_name {
                    Some(n) if sel => n.as_str(),
                    _ => it.name.as_deref().unwrap_or(""),
                };
                if ui.add_enabled(!it.disabled, egui::Button::selectable(sel, name)).clicked() && !sel {
                    edit = Some(list_edit(&it.value));
                }
            }
        });
        r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, name));
    });
    edit
}

/// Choix de police déplié (« Choisir une police » de la barre d'outils
/// Sources) : familles, taille et styles ; `filter` : recherche.
pub(crate) fn font_chooser(ui: &mut egui::Ui, key: &str, s: &Data, filter: &mut String) -> Option<Edit> {
    let mut st =
        ViewState { font_open: Some(key.to_owned()), font_filter: std::mem::take(filter), ..Default::default() };
    let e = font_cell(ui, true, key, s, &mut st);
    *filter = st.font_filter;
    e
}

fn font_cell(ui: &mut egui::Ui, enabled: bool, key: &str, s: &Data, st: &mut ViewState) -> Option<Edit> {
    let font = s.get_obj(key).cloned().unwrap_or_default();
    let face = font.get_string("face").to_owned();
    let size = font.get_int("size");
    let flags = font.get_int("flags");
    let style = font.get_string("style").to_owned();
    let mut edit = None;
    let set = |face: &str, size: i64, flags: i64| {
        let mut f = Data::new();
        f.set_string("face", face);
        f.set_string("style", font_style(flags));
        f.set_int("size", size);
        f.set_int("flags", flags);
        Some(Edit::Obj(f))
    };
    ui.add_enabled_ui(enabled, |ui| {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let shown = if style.is_empty() || style == "Regular" {
                    format!("{face} {size}")
                } else {
                    format!("{face} {style} {size}")
                };
                ui.label(RichText::new(shown).color(TITLE()).strong());
                let open = st.font_open.as_deref() == Some(key);
                if ui.add(egui::Button::new("Sélectionner la police").selected(open)).clicked() {
                    st.font_open = if open { None } else { Some(key.to_owned()) };
                }
            });
            if st.font_open.as_deref() != Some(key) {
                return;
            }
            egui::Frame::new().fill(WRAPPER()).corner_radius(4).inner_margin(10).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::MAGNIFYING_GLASS).color(ICON()));
                    ui.add(
                        egui::TextEdit::singleline(&mut st.font_filter)
                            .hint_text("Chercher une police")
                            .desired_width(220.0),
                    );
                });
                let filter = st.font_filter.to_lowercase();
                egui::ScrollArea::vertical().id_salt(("polices", key)).max_height(180.0).show(ui, |ui| {
                    ui.set_min_width(320.0);
                    for fam in
                        font_families().iter().filter(|f| filter.is_empty() || f.to_lowercase().contains(&filter))
                    {
                        if ui.add(egui::Button::selectable(*fam == face, fam.as_str())).clicked() && *fam != face {
                            edit = set(fam, size, flags);
                        }
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Taille");
                    let mut v = size;
                    if ui.add(egui::DragValue::new(&mut v).range(1..=1638)).changed() {
                        edit = set(&face, v, flags);
                    }
                    for (bit, name) in [(1, "Gras"), (2, "Italique"), (4, "Souligné"), (8, "Barré")] {
                        let mut on = flags & bit != 0;
                        if ui.checkbox(&mut on, name).changed() {
                            edit = set(&face, size, if on { flags | bit } else { flags & !bit });
                        }
                    }
                });
            });
        });
    });
    edit
}

fn new_entry(value: &str) -> Data {
    let mut d = Data::new();
    d.set_string("value", value);
    d.set_bool("selected", false);
    d.set_bool("hidden", false);
    d
}

fn editable_list(
    ui: &mut egui::Ui,
    enabled: bool,
    key: &str,
    desc: &str,
    d: &obs_properties::EditableListData,
    s: &Data,
    st: &mut ViewState,
) -> Option<Edit> {
    let arr = s.get_array(key).cloned().unwrap_or_default();
    let mut out: Option<DataArray> = None;
    let sel = st.list_sel.get(key).copied().filter(|i| *i < arr.len());
    ui.add_enabled_ui(enabled, |ui| {
        ui.vertical(|ui| {
            egui::Frame::new()
                .fill(WRAPPER())
                .stroke(egui::Stroke::new(1.0, BORDER()))
                .corner_radius(4)
                .inner_margin(4)
                .show(ui, |ui| {
                    ui.set_min_size(egui::vec2(360.0, 90.0));
                    egui::ScrollArea::vertical().id_salt(("liste-modifiable", key)).max_height(160.0).show(ui, |ui| {
                        for (i, item) in arr.iter().enumerate() {
                            let r = ui.add(
                                egui::Button::selectable(sel == Some(i), item.get_string("value"))
                                    .wrap_mode(egui::TextWrapMode::Truncate),
                            );
                            if r.clicked() {
                                st.list_sel.insert(key.to_owned(), i);
                            }
                            if r.double_clicked() {
                                st.entry = Some((key.to_owned(), Some(i), item.get_string("value").to_owned()));
                            }
                        }
                    });
                });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let add = ui.button(icon::PLUS).on_hover_text("Ajouter");
                egui::Popup::menu(&add).show(|ui| {
                    ui.set_min_width(220.0);
                    if d.list_type == EditableListType::Strings {
                        if ui.button("Ajouter").clicked() {
                            st.entry = Some((key.to_owned(), None, String::new()));
                        }
                        return;
                    }
                    let start = d.default_path.as_deref();
                    if ui.button("Ajouter des fichiers").clicked()
                        && let Some(files) = file_dialog(d.filter.as_deref(), start).pick_files()
                    {
                        let mut a = arr.clone();
                        for f in files {
                            a.push(new_entry(&f.to_string_lossy().replace('\\', "/")));
                        }
                        out = Some(a);
                    }
                    if ui.button("Ajouter un répertoire").clicked()
                        && let Some(dir) = file_dialog(None, start).pick_folder()
                    {
                        let mut a = arr.clone();
                        a.push(new_entry(&dir.to_string_lossy().replace('\\', "/")));
                        out = Some(a);
                    }
                    if d.list_type == EditableListType::FilesAndUrls && ui.button("Ajouter un chemin/URL").clicked() {
                        st.entry = Some((key.to_owned(), None, String::new()));
                    }
                });
                ui.add_enabled_ui(sel.is_some(), |ui| {
                    let Some(i) = sel else { return };
                    if ui.button(icon::MINUS).on_hover_text("Supprimer").clicked() {
                        let mut a = arr.clone();
                        a.remove(i);
                        out = Some(a);
                        st.list_sel.remove(key);
                    }
                    if ui.button(icon::GEAR_SIX).on_hover_text(format!("Éditer l'entrée de « {desc} »")).clicked() {
                        st.entry = Some((
                            key.to_owned(),
                            Some(i),
                            arr.get(i).map(|e| e.get_string("value").to_owned()).unwrap_or_default(),
                        ));
                    }
                    if ui
                        .add_enabled(i > 0, egui::Button::new(icon::CARET_UP))
                        .on_hover_text("Déplacer vers le haut")
                        .clicked()
                    {
                        let mut a = arr.clone();
                        let e = a.remove(i);
                        a.insert(i - 1, e);
                        out = Some(a);
                        st.list_sel.insert(key.to_owned(), i - 1);
                    }
                    if ui
                        .add_enabled(i + 1 < arr.len(), egui::Button::new(icon::CARET_DOWN))
                        .on_hover_text("Déplacer vers le bas")
                        .clicked()
                    {
                        let mut a = arr.clone();
                        let e = a.remove(i);
                        a.insert(i + 1, e);
                        out = Some(a);
                        st.list_sel.insert(key.to_owned(), i + 1);
                    }
                });
            });
            // Saisie d'une entrée (ajout ou modification).
            if let Some((k, at, text)) = st.entry.as_mut()
                && k == key
            {
                let title = match at {
                    Some(_) => format!("Éditer l'entrée de « {desc} »"),
                    None => format!("Ajouter une entrée à « {desc} »"),
                };
                ui.label(RichText::new(title).color(ICON()));
                let mut done = None;
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(text).desired_width(280.0));
                    if ui.button("OK").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                        done = Some(true);
                    }
                    if ui.button("Annuler").clicked() {
                        done = Some(false);
                    }
                });
                match done {
                    Some(true) => {
                        let mut a = arr.clone();
                        let value = text.trim().to_owned();
                        if !value.is_empty() {
                            match *at {
                                Some(i) => {
                                    if let Some(e) = a.get_mut(i) {
                                        e.set_string("value", &value);
                                    }
                                }
                                None => {
                                    a.push(new_entry(&value));
                                }
                            }
                            out = Some(a);
                        }
                        st.entry = None;
                    }
                    Some(false) => st.entry = None,
                    None => {}
                }
            }
        });
    });
    out.map(Edit::Array)
}

// ------------------------------------------------------------ fenêtre

/// Valeurs utilisateur posées par les rappels (`last_video_device_id`,
/// `last_resolution`…) : OBS les écrit dans les réglages mêmes de la source.
pub(crate) fn callback_writes(settings: &Data, eff: &Data) -> Vec<(String, obs_data::Value)> {
    use obs_data::Slot;
    eff.iter()
        .filter_map(|(k, it)| {
            let v = it.value(Slot::User)?;
            (settings.item(k).and_then(|i| i.value(Slot::User)) != Some(v)).then(|| (k.to_owned(), v.clone()))
        })
        .collect()
}

/// Une fenêtre « Propriétés » ouverte.
pub(crate) struct PropsWindow {
    pub uuid: String,
    pub name: String,
    /// Réglages à l'ouverture (« Annuler »).
    before: Data,
    changed: bool,
    confirm_close: bool,
    view: ViewState,
}

/// Nom de l'étape d'annulation (`Undo.Properties`).
pub(crate) fn undo_label(name: &str) -> String {
    format!("Changement de propriété sur « {name} »")
}

/// Bouton de la fenêtre.
enum Close {
    Keep,
    Revert,
}

impl App {
    /// Ouvre les propriétés d'une source (double-clic, menu, roue).
    pub(crate) fn open_properties(&mut self, uuid: &str) {
        if self.props_win.as_ref().is_some_and(|w| w.uuid == uuid) {
            return;
        }
        self.close_properties(Close::Keep);
        let Some(doc) = self.doc.as_mut() else { return };
        let Some(src) = doc.source_by_uuid(uuid) else { return };
        doc.stick(Some(&undo_label(&src.name)));
        self.props_win = Some(PropsWindow {
            uuid: uuid.to_owned(),
            name: src.name.clone(),
            before: src.settings.clone(),
            changed: false,
            confirm_close: false,
            view: ViewState::default(),
        });
    }

    fn close_properties(&mut self, how: Close) {
        let Some(w) = self.props_win.take() else { return };
        let Some(doc) = self.doc.as_mut() else { return };
        if matches!(how, Close::Revert) && w.changed {
            let label = undo_label(&w.name);
            if !doc.drop_step(&label) {
                // Une autre modification s'est glissée entre-temps : on remet
                // seulement les réglages, dans la même étape.
                let before = w.before.clone();
                doc.edit_source(&label, &w.uuid, |s| s.settings = before);
            }
            self.refresh();
        }
        if let Some(doc) = self.doc.as_mut() {
            doc.stick(None);
        }
    }

    /// Un bouton des propriétés : son action sur la source en marche, et
    /// le réglage qu'il écrit s'il en écrit un.
    pub(crate) fn property_button(&mut self, uuid: &str, key: &str) -> Option<(String, Edit)> {
        let src = self.doc.as_ref()?.source_by_uuid(uuid)?;
        // `BrowserSource::Refresh`
        if src.id == crate::replay_source::ID && key == "replay_button" {
            self.replay_source_button(uuid);
            return None;
        }
        if src.id == "browser_source" && key == "refreshnocache" {
            self.video.as_ref()?.browser_refresh(uuid);
            return None;
        }
        if src.id != "dshow_input" {
            return None;
        }
        let dialog = match key {
            // `ActivateClicked` : `SetActive(!active)`, qui écrit « active ».
            "activate" => {
                let mut s = src.settings.clone();
                s.set_default_bool("active", true);
                return Some(("active".into(), Edit::Bool(!s.get_bool("active"))));
            }
            "video_config" => obs_platform::dshowcap::Dialog::Video,
            "xbar_config" => obs_platform::dshowcap::Dialog::Crossbar,
            _ => return None,
        };
        self.video.as_ref()?.dshow_dialog(uuid, dialog);
        None
    }

    /// Applique des changements de la vue aux réglages de la source.
    pub(crate) fn apply_props(&mut self, edits: Vec<(String, Edit)>) -> bool {
        let (clicks, mut edits): (Vec<_>, Vec<_>) = edits.into_iter().partition(|(_, e)| matches!(e, Edit::Click));
        if let Some(uuid) = self.props_win.as_ref().map(|w| w.uuid.clone()) {
            for (k, _) in clicks {
                edits.extend(self.property_button(&uuid, &k));
            }
        }
        if edits.is_empty() {
            return false;
        }
        let Some(w) = self.props_win.as_mut() else { return false };
        let Some(doc) = self.doc.as_mut() else { return false };
        let label = undo_label(&w.name);
        let changed = doc.edit_source(&label, &w.uuid, |s| {
            for (k, e) in edits {
                apply(&mut s.settings, &k, e);
            }
        });
        w.changed |= changed;
        if changed {
            self.refresh();
        }
        changed
    }

    /// « Valeurs par défaut » : `obs_data_clear`.
    pub(crate) fn props_defaults(&mut self) {
        let Some(w) = self.props_win.as_mut() else { return };
        let Some(doc) = self.doc.as_mut() else { return };
        let label = undo_label(&w.name);
        if doc.edit_source(&label, &w.uuid, |s| s.settings = Data::new()) {
            w.changed = true;
            self.refresh();
        }
    }

    pub(crate) fn props_window(&mut self, ctx: &egui::Context) {
        if self.props_auto
            && self.props_win.is_none()
            && let Some(u) = self.selected.clone()
        {
            self.props_auto = false;
            self.open_properties(&u);
        }
        let Some(w) = self.props_win.as_ref() else {
            // Fenêtre fermée : la liste d'une source de script est à refaire
            // (celle d'un filtre suit la fenêtre des filtres).
            if self.scripts.source_props.as_ref().is_some_and(|(u, _)| !self.is_script_filter(u)) {
                self.scripts.source_props = None;
            }
            return;
        };
        let uuid = w.uuid.clone();
        // Type défini par un script : `get_properties` du script.
        let script_built = self.script_source_props(&uuid);
        let is_script = script_built.is_some();
        let Ok(l) = self.loaded.as_ref() else { return };
        // La source a disparu (supprimée, autre collection) : la fenêtre se ferme.
        let global = l.globals.iter().map(|(_, g)| g).find(|g| g.uuid == uuid);
        let Some(src) = l.source(&uuid).or(global).cloned() else {
            self.props_win = None;
            if let Some(d) = self.doc.as_mut() {
                d.stick(None);
            }
            return;
        };
        let base = (l.base.width, l.base.height);
        if let Some(p) = &self.profile {
            set_obs_fps(p.fps_frac.0, p.fps_frac.1);
        }
        let built = if is_script {
            script_built
        } else if src.id == crate::downstream_keyer::OUTPUT_ID {
            // `output_source_properties` : vues et canaux du module.
            let mut eff = effective(&src.versioned_id, &src.settings, base);
            let mut p = self.output_source_properties();
            p.apply_settings(&mut eff);
            Some((p, eff))
        } else if let Some(kind) = crate::stroke_glow::source(&src.id) {
            let mut eff = effective(&src.versioned_id, &src.settings, base);
            let mut p = crate::stroke_glow::properties(kind, true, &crate::shader_filter::enum_sources(l));
            p.apply_settings(&mut eff);
            Some((p, eff))
        } else if src.id == crate::replay_source::ID {
            // `replay_source_properties` : sources, scènes et sources de
            // texte de la collection.
            let mut eff = effective(&src.versioned_id, &src.settings, base);
            let mut p = crate::replay_source::properties(&crate::replay_source::PropsCtx::of(l));
            p.apply_settings(&mut eff);
            Some((p, eff))
        } else if src.id == crate::gradient_source::ID {
            // `gradient_steps_modified` : une ligne de réglages par étape.
            let mut eff = effective(&src.versioned_id, &src.settings, base);
            let mut p = crate::gradient_source::properties(&eff);
            p.apply_settings(&mut eff);
            Some((p, eff))
        } else if src.id == crate::source_clone::ID {
            // `source_clone_properties` lit les sources et canevas de la
            // collection.
            let mut eff = effective(&src.versioned_id, &src.settings, base);
            let mut p = crate::source_clone::properties(l, &src.uuid);
            p.apply_settings(&mut eff);
            Some((p, eff))
        } else {
            build(&src.versioned_id, &src.settings, base)
        };
        // Une source de script écrit elle-même ses réglages (`obs_data_set_*`).
        let writes = if is_script {
            Vec::new()
        } else {
            built.as_ref().map(|(_, eff)| callback_writes(&src.settings, eff)).unwrap_or_default()
        };
        let mut edits = Vec::new();
        let mut defaults_clicked = false;
        let mut close: Option<Close> = None;
        let mut open = true;
        let title = format!("Propriétés pour « {} »", src.name);
        let textures = &mut self.textures;
        let video = &mut self.video;
        let w = self.props_win.as_mut().expect("fenêtre ouverte");
        crate::fenetre::Window::new(title)
            .id(egui::Id::unique("fenetre-proprietes"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([640.0, 640.0])
            .min_width(520.0)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .show(ctx, |ui| {
                // Aperçu de la source, comme en haut de la fenêtre d'OBS
                // (absent pour une source sans image).
                let audio_only = matches!(
                    src.id.as_str(),
                    "wasapi_input_capture" | "wasapi_output_capture" | "wasapi_process_output_capture"
                );
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), if audio_only { 0.0 } else { 200.0 }),
                    egui::Sense::hover(),
                );
                if !audio_only {
                    ui.painter().rect_filled(rect, 4.0, Color32::BLACK);
                }
                let painter = ui.painter().with_clip_rect(rect);
                let rendered = if audio_only { None } else { video.as_mut().and_then(|v| v.source(ui.ctx(), l, &src)) };
                if let Some((tex, size)) = rendered {
                    crate::video::paint_fit(&painter, tex, size, rect.shrink(6.0));
                }
                let mut p = crate::preview::Painter {
                    ctx: ui.ctx(),
                    painter: &painter,
                    loaded: l,
                    textures,
                    screen: obs_scene::Affine2::IDENTITY,
                    selected: None,
                    accent: ACCENT(),
                    crop_color: crate::a11y::colors().crop,
                    labels: Vec::new(),
                    hits: Vec::new(),
                    selected_frame: None,
                    selected_parent: None,
                    sizes: Vec::new(),
                    boxes: Vec::new(),
                    content: true,
                    video_sizes: None,
                };
                if !audio_only && rendered.is_none() && !p.source_fit(&src, rect.shrink(6.0)) {
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("{}  Aperçu disponible avec le moteur vidéo", icon::MONITOR),
                        text_font(13.0),
                        ICON(),
                    );
                }
                ui.add_space(10.0);
                let list_h = (ui.available_height() - 48.0).max(160.0);
                egui::ScrollArea::vertical()
                    .id_salt("proprietes-liste")
                    .max_height(list_h)
                    // Vraie fenêtre : les boutons restent en bas.
                    .auto_shrink([false, !crate::fenetre::in_window()])
                    .show(ui, |ui| match &built {
                        Some((props, eff)) => view(ui, props, eff, &mut w.view, &mut edits),
                        None => {
                            ui.label(
                                RichText::new(format!(
                                    "{}  Les propriétés de ce type de source arrivent avec son portage.",
                                    icon::HOURGLASS_MEDIUM
                                ))
                                .color(ICON()),
                            );
                        }
                    });
                ui.add_space(8.0);
                ui.separator();
                if w.confirm_close {
                    ui.label(RichText::new("Paramètres modifiés").color(TITLE()).strong());
                    ui.label("Des modifications n'ont pas été enregistrées. Voulez-vous les conserver ?");
                    ui.horizontal(|ui| {
                        if ui.button("Oui").clicked() {
                            close = Some(Close::Keep);
                        }
                        if ui.button("Non").clicked() {
                            close = Some(Close::Revert);
                        }
                        if ui.button("Annuler").clicked() {
                            w.confirm_close = false;
                        }
                    });
                    return;
                }
                egui::Sides::new().show(
                    ui,
                    |ui| {
                        if ui.add_enabled(built.is_some(), egui::Button::new("Valeurs par défaut")).clicked() {
                            defaults_clicked = true;
                        }
                    },
                    |ui| {
                        if ui.button("Annuler").clicked() {
                            close = Some(Close::Revert);
                        }
                        if ui.add(egui::Button::new(RichText::new("OK").color(TITLE())).fill(PRIMARY())).clicked() {
                            close = Some(Close::Keep);
                        }
                    },
                );
            });
        if !open {
            // Croix : comme OBS, on demande s'il faut garder les changements.
            if w.changed {
                w.confirm_close = true;
            } else {
                close = Some(Close::Keep);
            }
        }
        // Écrites sans étape d'annulation : la source les aurait posées
        // d'elle-même, comme dans OBS.
        if !writes.is_empty()
            && let Some(doc) = self.doc.as_mut()
            && doc.edit_source_quiet(&uuid, |s| {
                for (k, v) in writes {
                    s.settings.set_value(obs_data::Slot::User, &k, v);
                }
            })
        {
            self.refresh();
        }
        if !edits.is_empty() {
            let keys: Vec<(String, bool)> = edits.iter().map(|(k, e)| (k.clone(), matches!(e, Edit::Click))).collect();
            self.apply_props(edits);
            if is_script {
                self.script_source_edited(&uuid, &keys);
            }
        }
        if defaults_clicked {
            self.props_defaults();
        }
        if let Some(how) = close {
            self.close_properties(how);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtre_de_fichiers_d_obs() {
        let f = parse_filter("All formats (*.bmp *.png);;BMP Files (*.bmp);;All Files (*.*)");
        assert_eq!(f[0], ("All formats".to_owned(), vec!["bmp".to_owned(), "png".to_owned()]));
        assert_eq!(f[2], ("All Files".to_owned(), vec!["*".to_owned()]));
        assert_eq!(parse_filter("*.*"), vec![("*.*".to_owned(), vec!["*".to_owned()])]);
        assert!(parse_filter("").is_empty());
    }

    #[test]
    fn familles_de_polices_du_registre() {
        assert_eq!(family_names("Arial Bold Italic (TrueType)"), vec!["Arial"]);
        assert_eq!(family_names("Arial Black (TrueType)"), vec!["Arial Black"]);
        assert_eq!(family_names("Cambria & Cambria Math (TrueType)"), vec!["Cambria", "Cambria Math"]);
        assert_eq!(family_names("Segoe UI Light (TrueType)"), vec!["Segoe UI Light"]);
    }

    #[test]
    fn rappels_du_texte_et_du_media() {
        let mut s = Data::new();
        let (p, _) = build("text_gdiplus_v3", &s, (1920, 1080)).unwrap();
        assert!(p.get("text").unwrap().visible());
        assert!(!p.get("file").unwrap().visible());
        assert!(!p.get("outline_size").unwrap().visible());
        s.set_bool("read_from_file", true);
        s.set_bool("outline", true);
        let (p, eff) = build("text_gdiplus_v3", &s, (1920, 1080)).unwrap();
        assert!(!p.get("text").unwrap().visible());
        assert!(p.get("file").unwrap().visible());
        assert!(p.get("outline_color").unwrap().visible());
        assert_eq!(eff.get_obj("font").unwrap().get_int("size"), 256);
        assert_eq!(effective("text_gdiplus", &Data::new(), (1, 1)).get_obj("font").unwrap().get_int("size"), 36);

        let (p, _) = build("ffmpeg_source", &Data::new(), (1920, 1080)).unwrap();
        assert!(p.get("local_file").unwrap().visible());
        assert!(!p.get("input").unwrap().visible());
        let mut s = Data::new();
        s.set_bool("is_local_file", false);
        let (p, _) = build("ffmpeg_source", &s, (1920, 1080)).unwrap();
        assert!(p.get("input").unwrap().visible() && p.get("reconnect_delay_sec").unwrap().visible());
        assert!(!p.get("speed_percent").unwrap().visible());
    }

    #[test]
    fn valeurs_par_defaut_sans_ecrire_dans_la_source() {
        let s = Data::new();
        let eff = effective("color_source_v3", &s, (1920, 1080));
        assert_eq!(eff.get_int("color"), 0xFFD1_D1D1);
        assert!(!eff.has_user_value("color"));
        let (p, eff) = build("slideshow_v2", &s, (2560, 1440)).unwrap();
        let ObsList(items) = list_of(&p, "use_custom_size");
        assert_eq!(items, vec!["2560x1440".to_owned()]);
        assert_eq!(eff.get_string("playback_mode"), "loop");
        assert_eq!(effective("browser_source", &s, (1, 1)).get_int("webpage_control_level"), 1);
        // `vlcs_defaults`.
        let vlc = effective("vlc_source", &s, (1, 1));
        assert!(vlc.get_bool("loop") && !vlc.get_bool("shuffle") && !vlc.get_bool("subtitle_enable"));
        assert_eq!(vlc.get_string("playback_behavior"), "stop_restart");
        assert_eq!((vlc.get_int("network_caching"), vlc.get_int("track"), vlc.get_int("subtitle")), (400, 1, 1));
        assert!(properties("vlc_source", &s, (1, 1)).is_some());
        let cam = effective("dshow_input", &s, (1, 1));
        assert_eq!(cam.get_int("frame_interval"), -1);
        assert!(cam.get_bool("autorotation") && !cam.get_bool("hw_decode"));
        // `GetWASAPIDefaultsInput` / `GetWASAPIDefaultsDeviceOutput`.
        assert!(!effective("wasapi_input_capture", &s, (1, 1)).get_bool("use_device_timing"));
        assert!(effective("wasapi_output_capture", &s, (1, 1)).get_bool("use_device_timing"));
        assert_eq!(effective("wasapi_input_capture", &s, (1, 1)).get_string("device_id"), "default");
    }

    #[test]
    fn base_de_compatibilite_d_obs() {
        let entries: Vec<serde_json::Value> = serde_json::from_str(
            r#"[
            {"name": "CS:GO", "translation_key": "Compatibility.Application.CSGO", "severity": 1, "executable": "csgo.exe",
             "window_class": "", "window_title": "", "match_flags": 1, "game_capture": true, "window_capture": false,
             "window_capture_wgc": false, "message": "en", "url": "https://help.example/faq"},
            {"name": "Minecraft", "translation_key": "Inconnue", "severity": 2, "executable": "", "window_class": "",
             "window_title": "Minecraft", "match_flags": 2, "game_capture": false, "window_capture": true,
             "window_capture_wgc": false, "message": "%name% message brut"}
        ]"#,
        )
        .unwrap();
        let w = |t: &str, e: &str| WindowInfo { title: t.into(), class: "c".into(), exe: e.into() };
        let (sev, msg) = compat_match(&entries, Some(&w("x", "CSGO.EXE")), CompatKind::Game).unwrap();
        assert_eq!(sev, 1);
        assert!(msg.starts_with("CS:GO peut nécessiter l'option de lancement -allow_third_party_software"));
        assert!(msg.ends_with("\nhttps://help.example/faq"));
        assert!(compat_match(&entries, Some(&w("x", "csgo.exe")), CompatKind::WindowBitblt).is_none());
        let (sev, msg) =
            compat_match(&entries, Some(&w("minecraft 1.18", "javaw.exe")), CompatKind::WindowBitblt).unwrap();
        assert_eq!((sev, msg.as_str()), (2, "Minecraft message brut"));
        assert!(compat_match(&entries, None, CompatKind::Game).is_none());
    }

    #[test]
    fn captures_methode_et_fenetre_gardee() {
        if windows_build() >= WGC_BUILD {
            assert_eq!(wc_method(0, Some("Chrome_WidgetWin_1")), 2);
            assert_eq!(wc_method(0, Some("sdl_app")), 2);
            assert_eq!(wc_method(0, Some("Notepad")), 1);
            assert_eq!(wc_method(0, None), 1);
            assert_eq!(wc_method(1, Some("Chrome")), 1);
        }
        assert!(game_blacklisted("Discord.exe") && !game_blacklisted("FiveM.exe"));
        // Fenêtre enregistrée qui n'existe plus : remise en tête, grisée.
        let mut s = Data::new();
        s.set_string("window", "Absente#3A 1:Classe:absente.exe");
        let (p, _) = build("wasapi_process_output_capture", &s, (1920, 1080)).unwrap();
        let first = &p.get("window").unwrap().list().unwrap().items[0];
        assert_eq!(first.name.as_deref(), Some("[absente.exe]: Absente: 1"));
        assert!(first.disabled);
    }

    #[test]
    fn captures_lignes_visibles() {
        let s = Data::new();
        let (p, _) = build("game_capture", &s, (1920, 1080)).unwrap();
        assert!(!p.get("window").unwrap().visible() && !p.get("priority").unwrap().visible());
        let mut s = Data::new();
        s.set_string("capture_mode", "window");
        let (p, _) = build("game_capture", &s, (1920, 1080)).unwrap();
        assert!(p.get("window").unwrap().visible());
        // Ancien format : `capture_any_fullscreen` sans `capture_mode`.
        let mut s = Data::new();
        s.set_bool("capture_any_fullscreen", false);
        let (p, _) = build("game_capture", &s, (1920, 1080)).unwrap();
        assert!(p.get("window").unwrap().visible());

        let (p, eff) = build("monitor_capture", &Data::new(), (1920, 1080)).unwrap();
        let first = &p.get("monitor_id").unwrap().list().unwrap().items[0];
        assert_eq!(first.name.as_deref(), Some("[Sélectionnez un écran à capturer]"));
        assert!(first.disabled && eff.get_bool("capture_cursor"));

        let (p, _) = build("window_capture", &Data::new(), (1920, 1080)).unwrap();
        let first = &p.get("window").unwrap().list().unwrap().items[0];
        assert_eq!(first.name.as_deref(), Some("[Sélectionnez une fenêtre à capturer]"));
        // Sans fenêtre : BitBlt, donc curseur et compatibilité, pas la zone cliente.
        assert!(p.get("cursor").unwrap().visible() && p.get("compatibility").unwrap().visible());
        assert!(!p.get("client_area").unwrap().visible() && !p.get("compat_info").unwrap().visible());
    }

    struct ObsList(Vec<String>);
    fn list_of(p: &Properties, key: &str) -> ObsList {
        ObsList(
            p.get(key).unwrap().list().unwrap().items.iter().map(|i| i.name.as_deref().unwrap().to_owned()).collect(),
        )
    }

    #[test]
    fn ecritures_des_rappels() {
        let mut settings = Data::new();
        settings.set_string("video_device_id", "Cam:x");
        let mut eff = settings.clone();
        eff.set_default_int("res_type", 0);
        eff.set_autoselect_string("resolution", "640x480");
        eff.set_string("last_video_device_id", "Cam:x");
        // Seules les valeurs utilisateur nouvelles comptent (pas les
        // valeurs par défaut ni autoselect).
        let w = callback_writes(&settings, &eff);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].0, "last_video_device_id");
    }

    #[test]
    fn couleur_obs_aller_retour() {
        assert_eq!(rgba(0xFF33_2211), [0x11, 0x22, 0x33, 0xFF]);
        assert_eq!(obs_int([0x11, 0x22, 0x33, 0xFF]), 0xFF33_2211);
        let mut s = Data::new();
        apply(&mut s, "font", Edit::Obj(Data::new()));
        apply(&mut s, "width", Edit::Int(12));
        assert_eq!(s.get_int("width"), 12);
    }
}
