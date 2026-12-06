//! Propriétés des transitions d'obs-transitions (`swipe_properties`,
//! `slide_properties`, `stinger_properties`, `fade_to_color_properties`,
//! `luma_wipe_properties`) et leurs valeurs par défaut. Coupure et Fondu
//! n'en ont pas.

use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, GroupType, PathType, Properties, PropertyContainer};

/// Fichiers vidéo du stinger (`FILE_FILTER`).
const VIDEO_FILTER: &str =
    "Fichiers vidéo (*.mp4 *.ts *.mov *.wmv *.flv *.mkv *.avi *.gif *.webm);;Tous les fichiers (*.*)";

/// Images de `luma_wipes/wipes.json`, avec leur nom traduit.
pub const LUMA_WIPES: [(&str, &str); 34] = [
    ("Portes coulissantes en diagonale (en bas à gauche)", "barndoor-botleft.png"),
    ("Portes coulissantes horizontales", "barndoor-h.png"),
    ("Portes coulissantes en diagonale (en haut à gauche)", "barndoor-topleft.png"),
    ("Portes coulissantes verticales", "barndoor-v.png"),
    ("Persiennes horizontales", "blinds-h.png"),
    ("Boîte (vers le bas à gauche)", "box-botleft.png"),
    ("Boîte (vers le bas à droite)", "box-botright.png"),
    ("Boîte (vers le haut à gauche)", "box-topleft.png"),
    ("Boîte (vers le haut à droîte)", "box-topright.png"),
    ("Explosion", "burst.png"),
    ("Échiquier (petit)", "checkerboard-small.png"),
    ("Cercles", "circles.png"),
    ("Horloge", "clock.png"),
    ("Nuage", "cloud.png"),
    ("Rideau", "curtain.png"),
    ("Ventilateur", "fan.png"),
    ("Fractale", "fractal.png"),
    ("Diaphragme", "iris.png"),
    ("Balayage horizontal", "linear-h.png"),
    ("Balayage en diagonale (de gauche à droite)", "linear-topleft.png"),
    ("Balayage en diagonale (de droite à gauche)", "linear-topright.png"),
    ("Balayage vertical", "linear-v.png"),
    ("Zigzags en parallèle (horizontal)", "parallel-zigzag-h.png"),
    ("Zigzags en parallèle (vertical)", "parallel-zigzag-v.png"),
    ("Plasma", "sinus9.png"),
    ("Spirale", "spiral.png"),
    ("Carré", "square.png"),
    ("Carrés", "squares.png"),
    ("Rayures", "stripes.png"),
    ("Bandes horizontales", "strips-h.png"),
    ("Bandes verticales", "strips-v.png"),
    ("Aquarelle", "watercolor.png"),
    ("Zigzags à l'horizontale", "zigzag-h.png"),
    ("Zigzags à la verticale", "zigzag-v.png"),
];

/// La transition a-t-elle des propriétés (`obs_is_source_configurable`) ?
pub fn configurable(id: &str) -> bool {
    matches!(
        id,
        "swipe_transition"
            | "slide_transition"
            | "obs_stinger_transition"
            | "fade_to_color_transition"
            | "wipe_transition"
            | crate::shader_filter::TRANSITION_ID
            | crate::move_transition::ID
    )
}

/// `get_defaults` de chaque transition.
pub fn defaults(id: &str, s: &mut Data) -> bool {
    match id {
        "obs_stinger_transition" => s.set_default_bool("hw_decode", true),
        "fade_to_color_transition" => {
            s.set_default_int("color", 0xFF00_0000);
            s.set_default_int("switch_point", 50);
        }
        "wipe_transition" => {
            s.set_default_string("luma_image", "linear-h.png");
            s.set_default_double("luma_softness", 0.03);
            s.set_default_bool("luma_invert", false);
        }
        "swipe_transition" | "slide_transition" | "cut_transition" | "fade_transition" => {}
        crate::shader_filter::TRANSITION_ID => crate::shader_filter::transition_defaults(s),
        crate::move_transition::ID => crate::move_transition::defaults(s),
        _ => return false,
    }
    true
}

fn directions(p: &mut Properties) {
    if let Some(l) = p.add_list("direction", "Direction", ComboType::List, ComboFormat::String) {
        for (name, v) in [("Gauche", "left"), ("Droite", "right"), ("Haut", "up"), ("Bas", "down")] {
            l.list_add_string(name, v);
        }
    }
}

/// Propriétés d'une transition, rappels compris (`transition_point_type_modified`,
/// `track_matte_layout_modified`, `track_matte_enabled_modified`, lus sur
/// les réglages).
pub fn properties(id: &str, s: &Data) -> Option<Properties> {
    if id == crate::shader_filter::TRANSITION_ID {
        return Some(crate::shader_filter::transition_properties(s));
    }
    if id == crate::move_transition::ID {
        return Some(crate::move_transition::properties());
    }
    let mut p = Properties::new();
    match id {
        "swipe_transition" => {
            directions(&mut p);
            p.add_bool("swipe_in", "Recouvrement");
        }
        "slide_transition" => directions(&mut p),
        "fade_to_color_transition" => {
            p.add_color("color", "Couleur");
            if let Some(sp) = p.add_int_slider("switch_point", "Point de transition par couleur crête", 0, 100, 1) {
                sp.int_set_suffix(Some("%"));
            }
        }
        "wipe_transition" => {
            if let Some(l) = p.add_list("luma_image", "Image", ComboType::List, ComboFormat::String) {
                for (name, file) in LUMA_WIPES {
                    l.list_add_string(name, file);
                }
            }
            p.add_float("luma_softness", "Douceur", 0.0, 1.0, 0.05);
            p.add_bool("luma_invert", "Inverser");
        }
        "obs_stinger_transition" => {
            p.set_flags(obs_properties::DEFER_UPDATE);
            p.add_path("path", "Fichier vidéo", PathType::File, Some(VIDEO_FILTER), None);
            let matte = s.get_bool("track_matte_enabled");
            let tp_label = if matte { "Type de transition audio" } else { "Type de transition" };
            if let Some(l) = p.add_list("tp_type", tp_label, ComboType::List, ComboFormat::Int) {
                l.list_add_int("Temps", 0);
                l.list_add_int("Image", 1);
            }
            p.add_bool("hw_decode", "Utiliser le décodage matériel si possible");
            if let Some(b) = p.add_bool("preload", "Précharger la vidéo en mémoire") {
                b.set_long_description(Some(
                    "Charge le stinger entier en RAM, évitant le décodage en temps réel pendant la lecture.\n\
                     Nécessite beaucoup de RAM (une vidéo typique de 5 secondes 1080p60 prend ~1 Go).",
                ));
            }
            let by_frame = s.get_int("tp_type") == 1;
            let tp = if by_frame { "Point de transition (image)" } else { "Point de transition" };
            if let Some(t) = p.add_int("transition_point", tp, 0, 120000, 1) {
                t.int_set_suffix(if by_frame { None } else { Some(" ms") });
            }
            let mut g = Properties::new();
            if let Some(l) = g.add_list("track_matte_layout", "Disposition du cache", ComboType::List, ComboFormat::Int)
            {
                l.list_add_int("Même fichier, côte à côte (stinger à gauche, cache de piste à droite)", 0);
                l.list_add_int("Même fichier, empilé (stinger en haut, cache de piste en bas)", 1);
                l.list_add_int("Masque uniquement", 3);
            }
            if let Some(path) = g.add_path(
                "track_matte_path",
                "Fichier vidéo du cache de piste",
                PathType::File,
                Some(VIDEO_FILTER),
                None,
            ) {
                // Fichier séparé seulement (disposition retirée par OBS).
                path.set_visible(s.get_int("track_matte_layout") == 2);
            }
            g.add_bool("invert_matte", "Inverser les couleurs du masque");
            p.add_group("track_matte_enabled", "Utiliser un cache de piste", GroupType::Checkable, g);
            p.add_bool("enable_monitoring", "Monitoring audio");
            if let Some(l) = p.add_list("audio_fade_style", "Style de fondu audio", ComboType::List, ComboFormat::Int) {
                l.list_add_int("Fondu en fermeture jusqu'au point de transition puis fondu en ouverture", 0);
                l.list_add_int("Fondu enchaîné", 1);
            }
        }
        _ => return None,
    }
    Some(p)
}
