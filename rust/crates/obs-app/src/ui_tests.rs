//! Tests d'interface : la vraie fenêtre, pilotée comme par une personne
//! (clics, glisser, clavier) avec egui_kittest, sur une collection de test
//! dans un dossier temporaire ; puis le fichier enregistré est relu.

use crate::App;
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use obs_scene::SceneCollection;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const COLLECTION: &str = r#"{
    "name": "Essai",
    "current_scene": "A", "current_program_scene": "A",
    "scene_order": [{"name": "A"}, {"name": "B"}, {"name": "C"}],
    "sources": [
        {"name": "A", "uuid": "00000000-0000-4000-8000-00000000000a", "id": "scene", "versioned_id": "scene",
         "settings": {"id_counter": 2, "custom_size": false, "items": [
            {"name": "Fond", "source_uuid": "00000000-0000-4000-8000-0000000000c1", "id": 1, "visible": true, "locked": false},
            {"name": "Titre", "source_uuid": "00000000-0000-4000-8000-0000000000c2", "id": 2, "visible": true, "locked": false}]}},
        {"name": "B", "uuid": "00000000-0000-4000-8000-00000000000b", "id": "scene", "versioned_id": "scene",
         "settings": {"id_counter": 0, "custom_size": false, "items": []}},
        {"name": "C", "uuid": "00000000-0000-4000-8000-00000000000c", "id": "scene", "versioned_id": "scene",
         "settings": {"id_counter": 0, "custom_size": false, "items": []}},
        {"name": "Fond", "uuid": "00000000-0000-4000-8000-0000000000c1", "id": "color_source", "versioned_id": "color_source_v3", "settings": {}},
        {"name": "Titre", "uuid": "00000000-0000-4000-8000-0000000000c2", "id": "text_gdiplus", "versioned_id": "text_gdiplus_v3", "settings": {}}
    ]}"#;

/// Dossier de configuration d'OBS de test : une collection « Essai ».
fn fixture() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    // Un seul dossier, vidé au premier essai du processus : les lancements
    // successifs ne laissent pas chacun leurs centaines de dossiers.
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let root = ROOT.get_or_init(|| {
        let r = std::env::temp_dir().join("obs-rs-ui");
        let _ = std::fs::remove_dir_all(&r);
        r
    });
    let dir = root.join(N.fetch_add(1, Ordering::Relaxed).to_string());
    let scenes = dir.join("basic").join("scenes");
    std::fs::create_dir_all(&scenes).unwrap();
    std::fs::write(scenes.join("Essai.json"), COLLECTION).unwrap();
    std::fs::write(dir.join("user.ini"), "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\n").unwrap();
    dir
}

fn harness(dir: &Path) -> Harness<'static, App> {
    harness_dt(dir, 0.25)
}

/// Harnais dont chaque pas avance l'horloge d'egui de `dt` secondes.
fn harness_dt(dir: &Path, dt: f32) -> Harness<'static, App> {
    let dir = dir.to_owned();
    let mut h = Harness::builder()
        .with_size([1500.0, 920.0])
        .with_step_dt(dt)
        .with_max_steps(400)
        // Les séparateurs d'egui_dock n'ont pas de nom accessible (hors de
        // notre code) ; nos propres widgets en ont un.
        .with_accessibility_check(false)
        .build_eframe(move |cc| {
            cc.egui_ctx.add_font_provider(std::sync::Arc::new(egui_system_font_provider::SystemFontProvider::new()));
            App::build(&cc.egui_ctx, Some(dir), true)
        });
    h.run_steps(8);
    h
}

/// Écrit les modifications en attente et relit le fichier.
fn saved(h: &mut Harness<'static, App>, dir: &Path) -> SceneCollection {
    h.state_mut().doc.as_mut().unwrap().save_now();
    SceneCollection::load(dir.join("basic/scenes/Essai.json")).unwrap()
}

fn items(c: &SceneCollection, scene: &str) -> Vec<String> {
    c.scenes().into_iter().find(|(s, _)| s.name == scene).unwrap().1.items.iter().map(|i| i.name.clone()).collect()
}

/// Double-clic de la souris au centre d'un élément (deux appuis rapprochés).
fn double_click(h: &mut Harness<'static, App>, label: &str) {
    let at = h.get_by_label(label).rect().center();
    h.hover_at(at);
    h.step();
    // Le harnais de ce test avance l'horloge de 1/20 s par pas : les deux
    // clics restent sous le délai de double-clic d'egui (0,3 s).
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        h.step();
    }
}

/// Glisse du centre d'une ligne vers un point, par petits pas.
fn drag(h: &mut Harness<'static, App>, from: egui::Pos2, to: egui::Pos2) {
    h.hover_at(from);
    h.step();
    h.drag_at(from);
    h.step();
    for k in 1..=6 {
        h.hover_at(from + (to - from) * (k as f32 / 6.0));
        h.step();
    }
    h.drop_at(to);
    h.run_steps(4);
}

#[test]
fn glisser_une_scene_en_tete() {
    let dir = fixture();
    let mut h = harness(&dir);
    let c = h.get_by_label("C").rect().center();
    let a = h.get_by_label("A").rect();
    drag(&mut h, c, egui::pos2(c.x, a.top() + 4.0));
    assert_eq!(saved(&mut h, &dir).scene_order(), vec!["C", "A", "B"]);
}

#[test]
fn glisser_une_source_et_annuler() {
    let dir = fixture();
    let mut h = harness(&dir);
    // La liste affiche Titre (en haut) puis Fond : Fond passe au-dessus.
    let fond = h.get_by_label("Fond").rect().center();
    let titre = h.get_by_label("Titre").rect();
    drag(&mut h, fond, egui::pos2(fond.x, titre.top() + 3.0));
    assert_eq!(items(&saved(&mut h, &dir), "A"), vec!["Titre", "Fond"]);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(3);
    assert_eq!(items(&saved(&mut h, &dir), "A"), vec!["Fond", "Titre"]);
}

#[test]
fn oeil_et_verrou() {
    let dir = fixture();
    let mut h = harness(&dir);
    let r = h.get_by_label("Titre").rect();
    // Indicateurs à droite de la ligne : œil (dernier), verrou (avant).
    let eye = egui::pos2(r.right() - 17.0, r.center().y);
    h.hover_at(eye);
    h.step();
    h.drag_at(eye);
    h.step();
    h.drop_at(eye);
    h.run_steps(3);
    let lock = egui::pos2(r.right() - 39.0, r.center().y);
    h.hover_at(lock);
    h.step();
    h.drag_at(lock);
    h.step();
    h.drop_at(lock);
    h.run_steps(3);
    let c = saved(&mut h, &dir);
    let (_, a) = c.scenes().into_iter().find(|(s, _)| s.name == "A").unwrap();
    let titre = a.items.iter().find(|i| i.name == "Titre").unwrap();
    assert!(!titre.visible && titre.locked);
}

#[test]
fn ajouter_une_scene_et_la_nommer() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Ajouter une scène").click();
    h.run_steps(4);
    // Le nouveau nom est sélectionné : la frappe le remplace.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.step();
    h.event(egui::Event::Text("Pause".into()));
    h.step();
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let order = saved(&mut h, &dir).scene_order();
    assert_eq!(order, vec!["A", "Pause", "B", "C"]);
}

#[test]
fn supprimer_avec_confirmation() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Fond").click();
    h.run_steps(3);
    h.key_press(egui::Key::Delete);
    h.run_steps(4);
    h.get_by_label("Supprimer").click();
    h.run_steps(4);
    let c = saved(&mut h, &dir);
    assert_eq!(items(&c, "A"), vec!["Titre"]);
    // Plus utilisée nulle part, la source disparaît comme dans OBS.
    assert!(!c.sources().iter().any(|s| s.name == "Fond"));
}

/// Point du canevas (pixels de la scène) vers l'écran de l'aperçu.
fn on_screen(h: &Harness<'static, App>, x: f32, y: f32) -> egui::Pos2 {
    let m = h.state().last_screen.expect("aperçu dessiné");
    let (x, y) = m.apply(x, y);
    egui::pos2(x, y)
}

fn item(c: &SceneCollection, scene: &str, name: &str) -> obs_scene::SceneItem {
    let (_, s) = c.scenes().into_iter().find(|(s, _)| s.name == scene).unwrap();
    s.items.into_iter().find(|i| i.name == name).unwrap()
}

const BASE: obs_scene::Canvas = obs_scene::Canvas { width: 1920, height: 1080 };

#[test]
fn deplacer_dans_l_apercu_puis_annuler() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Fond").click();
    h.run_steps(3);
    let from = on_screen(&h, 960.0, 540.0);
    let to = on_screen(&h, 1260.0, 690.0);
    drag(&mut h, from, to);
    let fond = item(&saved(&mut h, &dir), "A", "Fond");
    let p = fond.absolute_pos(BASE);
    assert!((p.x - 300.0).abs() < 4.0 && (p.y - 150.0).abs() < 4.0, "{p:?}");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(3);
    let p = item(&saved(&mut h, &dir), "A", "Fond").absolute_pos(BASE);
    assert_eq!((p.x, p.y), (0.0, 0.0));
}

#[test]
fn etirer_par_le_coin_et_tourner() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Fond").click();
    h.run_steps(3);
    // Coin bas droit ramené au milieu : moitié de la taille, proportions gardées.
    let (corner, mid) = (on_screen(&h, 1920.0, 1080.0), on_screen(&h, 960.0, 540.0));
    drag(&mut h, corner, mid);
    let fond = item(&saved(&mut h, &dir), "A", "Fond");
    let s = fond.canvas_scale(BASE);
    assert!((s.x - 0.5).abs() < 0.01 && (s.y - 0.5).abs() < 0.01, "{s:?}");
    // Poignée de rotation : 22 points au-dessus du milieu du bord haut.
    let top = on_screen(&h, 480.0, 0.0);
    let knob = top - egui::vec2(0.0, 22.0);
    let center = on_screen(&h, 480.0, 270.0);
    drag(&mut h, knob, center + egui::vec2(300.0, 0.0));
    let fond = item(&saved(&mut h, &dir), "A", "Fond");
    assert!((fond.rot - 90.0).abs() < 0.01, "{}", fond.rot);
}

#[test]
fn raccourcis_du_menu_transformer() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Fond").click();
    h.run_steps(3);
    // Flèches : 10 pixels avec Maj, 1 sans.
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    let p = item(&saved(&mut h, &dir), "A", "Fond").absolute_pos(BASE);
    assert_eq!((p.x, p.y), (10.0, 1.0));
    // Ctrl+F : adapter à l'écran, avec un cadre.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    h.run_steps(3);
    let fond = item(&saved(&mut h, &dir), "A", "Fond");
    assert_eq!(fond.bounds_type, obs_scene::BoundsType::ScaleInner);
    // Ctrl+R : réinitialiser.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::R);
    h.run_steps(3);
    let fond = item(&saved(&mut h, &dir), "A", "Fond");
    assert_eq!(fond.bounds_type, obs_scene::BoundsType::None);
    assert_eq!(fond.absolute_pos(BASE).x, 0.0);
    // Ctrl+Maj+Z rétablit (et n'annule pas).
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::Z);
    h.run_steps(3);
    assert_eq!(item(&saved(&mut h, &dir), "A", "Fond").bounds_type, obs_scene::BoundsType::None);
}

#[test]
fn menu_edition_transformer_et_fenetre() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Fond").click();
    h.run_steps(3);
    h.get_by_label("Édition").click();
    h.run_steps(3);
    h.get_by_label("Transformer").click();
    h.run_steps(3);
    h.get_by_label("Rotation de 90° sens horaire").click();
    h.run_steps(4);
    let fond = item(&saved(&mut h, &dir), "A", "Fond");
    assert_eq!(fond.rot, 90.0);
    // Le coin haut gauche englobant n'a pas bougé (OBS : SetItemTL).
    let (tl, _) = fond.item_box(BASE, (1920, 1080));
    assert!(tl.x.abs() < 0.6 && tl.y.abs() < 0.6, "{tl:?}");
    // Ctrl+E ouvre la fenêtre ; « Réinitialiser » remet tout à zéro.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::E);
    h.run_steps(4);
    h.get_by_label("Transformation de « Fond »");
    h.get_by_label("Réinitialiser").click();
    h.run_steps(4);
    assert_eq!(item(&saved(&mut h, &dir), "A", "Fond").rot, 0.0);
}

#[test]
fn copier_coller_une_source() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Fond").click();
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::C);
    h.run_steps(2);
    h.get_by_label("B").click();
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::V);
    h.run_steps(3);
    h.get_by_label("Édition").click();
    h.run_steps(3);
    h.get_by_label("Coller (Dupliquer)").click();
    h.run_steps(4);
    let c = saved(&mut h, &dir);
    assert_eq!(items(&c, "B"), vec!["Fond", "Fond 2"]);
    let (_, b) = c.scenes().into_iter().find(|(s, _)| s.name == "B").unwrap();
    // La référence garde la source ; le doublon en est une nouvelle.
    assert_eq!(b.items[0].source_uuid, "00000000-0000-4000-8000-0000000000c1");
    assert_ne!(b.items[1].source_uuid, "00000000-0000-4000-8000-0000000000c1");
    assert!(c.sources().iter().any(|s| s.name == "Fond 2" && s.id == "color_source"));
}

fn settings_of(c: &SceneCollection, name: &str) -> obs_data::Data {
    c.sources().into_iter().find(|s| s.name == name).unwrap().settings
}

#[test]
fn proprietes_ok_annuler_et_valeurs_par_defaut() {
    use crate::props::Edit;
    let dir = fixture();
    let mut h = harness(&dir);
    // Clic droit sur la source > Propriétés.
    h.get_by_label("Fond").click_secondary();
    h.run_steps(3);
    // Le menu (sous la ligne) et non la barre d'outils Sources (au-dessus).
    let label = format!("{}  Propriétés", egui_phosphor::regular::GEAR_SIX);
    h.get_all_by_label(&label).max_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).unwrap().click();
    h.run_steps(4);
    assert!(h.query_by_label("Propriétés pour « Fond »").is_some());
    assert!(h.query_all_by_label("Largeur").next().is_some() && h.query_all_by_label("Hauteur").next().is_some());
    // Deux changements : une seule étape d'annulation, même espacés.
    h.state_mut().apply_props(vec![("width".into(), Edit::Int(640))]);
    h.run_steps(2);
    h.state_mut().apply_props(vec![("color".into(), Edit::Int(0xFF00_00FF))]);
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.query_by_label("Propriétés pour « Fond »").is_none());
    let s = settings_of(&saved(&mut h, &dir), "Fond");
    assert_eq!((s.get_int("width"), s.get_int("color")), (640, 0xFF00_00FF));
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), Some("Changement de propriété sur « Fond »"));
    h.state_mut().doc.as_mut().unwrap().undo();
    h.run_steps(2);
    assert!(!settings_of(&saved(&mut h, &dir), "Fond").has_user_value("width"));
    h.state_mut().doc.as_mut().unwrap().redo();
    h.state_mut().refresh();
    h.run_steps(2);

    // Annuler : les réglages d'avant, sans étape en plus.
    h.state_mut().open_properties("00000000-0000-4000-8000-0000000000c1");
    h.run_steps(2);
    h.state_mut().apply_props(vec![("height".into(), Edit::Int(99))]);
    h.run_steps(2);
    h.get_by_label("Annuler").click();
    h.run_steps(3);
    let s = settings_of(&saved(&mut h, &dir), "Fond");
    assert_eq!((s.get_int("width"), s.has_user_value("height")), (640, false));
    assert!(h.state().doc.as_ref().unwrap().redo_label().is_none());

    // Valeurs par défaut : tout est effacé.
    h.state_mut().open_properties("00000000-0000-4000-8000-0000000000c1");
    h.run_steps(2);
    h.get_by_label("Valeurs par défaut").click();
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(settings_of(&saved(&mut h, &dir), "Fond").is_empty());
}

#[test]
fn proprietes_du_texte_lignes_visibles() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.state_mut().open_properties("00000000-0000-4000-8000-0000000000c2");
    h.run_steps(3);
    assert!(h.query_by_label("Propriétés pour « Titre »").is_some());
    assert!(h.query_by_label("Fichier texte (UTF-8)").is_none());
    assert!(h.query_by_label("Arial 256").is_some());
    h.get_by_label("Lire à partir d'un fichier").click();
    h.run_steps(3);
    assert!(h.query_by_label("Fichier texte (UTF-8)").is_some());
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(settings_of(&saved(&mut h, &dir), "Titre").get_bool("read_from_file"));
}

#[test]
fn collections_et_profils_par_les_menus() {
    use crate::manage::{Action, Dialog, Kind};
    let dir = fixture();
    let mut h = harness(&dir);
    let ask = |h: &mut Harness<'static, App>, kind, action, text: &str| {
        h.state_mut().manage = Some(Dialog::Name { kind, action, text: text.to_owned(), error: None, focus: false });
        h.run_steps(4);
        h.get_by_label("OK").click();
        h.run_steps(4);
    };
    // Nouvelle collection : fichier créé, ouverte, gardée dans user.ini.
    ask(&mut h, Kind::Collection, Action::New, "  Concert  ");
    let path = dir.join("basic/scenes/Concert.json");
    assert!(path.exists());
    assert_eq!(h.state().collection.as_deref(), Some(path.as_path()));
    assert_eq!(h.state().loaded.as_ref().unwrap().order, vec!["Scène"]);
    let ini = std::fs::read_to_string(dir.join("user.ini")).unwrap();
    assert!(ini.contains("SceneCollection=Concert") && ini.contains("SceneCollectionFile=Concert.json"), "{ini}");
    // Nom déjà pris : la fenêtre reste avec l'avertissement d'OBS.
    ask(&mut h, Kind::Collection, Action::Duplicate, "Essai");
    assert!(h.state().manage.is_some());
    assert!(
        h.query_by_label("⚠  Ce nom existe déjà").is_some()
            || h.query_by_label_contains("Ce nom existe déjà").is_some()
    );
    h.state_mut().manage = None;
    // Renommer la collection ouverte.
    ask(&mut h, Kind::Collection, Action::Rename, "Concert live");
    assert!(!path.exists() && dir.join("basic/scenes/Concert_live.json").exists());
    // Supprimer : retour sur « Essai ».
    h.state_mut().manage = Some(Dialog::Remove { kind: Kind::Collection, name: "Concert live".into() });
    h.run_steps(4);
    h.get_by_label("Oui").click();
    h.run_steps(4);
    assert!(!dir.join("basic/scenes/Concert_live.json").exists());
    assert_eq!(h.state().collection.as_deref(), Some(dir.join("basic/scenes/Essai.json").as_path()));
    // Profils : nouveau puis dupliqué, le second devient le profil en cours.
    ask(&mut h, Kind::Profile, Action::New, "Stream");
    ask(&mut h, Kind::Profile, Action::Duplicate, "Local");
    assert!(dir.join("basic/profiles/Stream/basic.ini").exists());
    assert_eq!(h.state().profile_dir.as_deref(), Some("Local"));
    assert_eq!(h.state().profiles.len(), 2);
    let ini = std::fs::read_to_string(dir.join("user.ini")).unwrap();
    assert!(ini.contains("Profile=Local") && ini.contains("ProfileDir=Local"), "{ini}");
}

/// Propriétés audio avancées : mono, pistes et écoute partent dans la
/// collection avec les libellés d'OBS, et « Annuler » revient en arrière
/// jusque dans la tranche du mixeur.
#[test]
fn proprietes_audio_avancees() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let json = std::fs::read_to_string(&path).unwrap().replace(
        r#"{"name": "Titre", "source_uuid": "00000000-0000-4000-8000-0000000000c2", "id": 2, "visible": true, "locked": false}]}},"#,
        r#"{"name": "Titre", "source_uuid": "00000000-0000-4000-8000-0000000000c2", "id": 2, "visible": true, "locked": false},
            {"name": "Musique", "source_uuid": "00000000-0000-4000-8000-0000000000c3", "id": 3, "visible": true, "locked": false}]}},
        {"name": "Musique", "uuid": "00000000-0000-4000-8000-0000000000c3", "id": "ffmpeg_source", "versioned_id": "ffmpeg_source",
         "settings": {}, "mixers": 1, "balance": 0.5, "flags": 0},"#,
    );
    std::fs::write(&path, json).unwrap();
    let mut h = harness(&dir);
    h.state_mut().advanced_open = true;
    h.run_steps(4);
    h.get_by_label("Mono Musique").click();
    h.run_steps(2);
    h.get_by_label("Piste 3").click();
    h.run_steps(2);
    // Capture de contrôle à la demande (rendu wgpu de kittest).
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    let c = saved(&mut h, &dir);
    let src = c.sources().into_iter().find(|s| s.name == "Musique").unwrap();
    assert_eq!(src.flags & (1 << 1), 1 << 1);
    assert_eq!(src.mixers, 0b101);
    let doc = h.state_mut().doc.as_ref().unwrap();
    assert_eq!(doc.undo_label(), Some("Modifier les mélangeurs audio sur 'Musique'"));
    {
        let app = h.state_mut();
        app.doc.as_mut().unwrap().undo();
        app.refresh();
    }
    let s = h.state().strips.iter().find(|s| s.name == "Musique").unwrap();
    assert_eq!(s.props.mixers, 1);
    assert!(s.props.mono);
    assert!(s.meter.lock().unwrap().mono);
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), Some("Activer le son mono forcé sur 'Musique'"));
}

/// Paramètres, page Vidéo : la base passe en 2560x1440, la sortie de même
/// format reste, « Appliquer » n'écrit que les valeurs touchées dans
/// basic.ini (le reste du fichier intact) et le canevas suit.
#[test]
fn parametres_video_appliques() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]\nName=Essai\n\n[Video]\nBaseCX=1920\nBaseCY=1080\nOutputCX=1280\nOutputCY=720\n\n[Twitch]\nRefreshToken=garde\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness(&dir);
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    // Le champ et son texte portent la même valeur : le premier nœud.
    h.get_all_by_value("1920x1080").next().unwrap().click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_all_by_value("1920x1080").next().unwrap().type_text("2560x1440");
    h.run_steps(3);
    assert!(h.query_all_by_value("1280x720").next().is_some());
    h.run_steps(30);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let ini = std::fs::read_to_string(prof.join("basic.ini")).unwrap();
    assert!(ini.contains("BaseCX=2560") && ini.contains("BaseCY=1440"), "{ini}");
    assert!(ini.contains("OutputCX=1280") && ini.contains("ScaleType=bicubic"));
    assert!(ini.contains("RefreshToken=garde"));
    let app = h.state();
    assert_eq!(app.profile.as_ref().unwrap().base, (2560, 1440));
    let l = app.loaded.as_ref().unwrap();
    assert_eq!((l.base.width, l.base.height), (2560, 1440));
    assert!(!app.settings.as_ref().unwrap().video.changed.base);
}

/// Paramètres, page Audio : vumètre « Moyen » et appuyer-pour-parler sur
/// une source ; « Appliquer » écrit basic.ini et la source de la collection.
#[test]
fn parametres_audio_appliques() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(prof.join("basic.ini"), "[General]\nName=Essai\n").unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let path = dir.join("basic/scenes/Essai.json");
    let json = std::fs::read_to_string(&path).unwrap().replace(
        r#"{"name": "Titre", "source_uuid": "00000000-0000-4000-8000-0000000000c2", "id": 2, "visible": true, "locked": false}]}},"#,
        r#"{"name": "Titre", "source_uuid": "00000000-0000-4000-8000-0000000000c2", "id": 2, "visible": true, "locked": false},
            {"name": "Musique", "source_uuid": "00000000-0000-4000-8000-0000000000c3", "id": 3, "visible": true, "locked": false}]}},
        {"name": "Musique", "uuid": "00000000-0000-4000-8000-0000000000c3", "id": "ffmpeg_source", "versioned_id": "ffmpeg_source",
         "settings": {}, "mixers": 1},"#,
    );
    std::fs::write(&path, json).unwrap();
    let mut h = harness(&dir);
    // Page plus haute que la fenêtre : tout doit être visible pour cliquer.
    h.set_size(egui::vec2(1500.0, 1500.0));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Audio").click();
    h.run_steps(30);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Activer le \"Appuyer-pour-parler\" (Push-to-talk)").click();
    h.run_steps(2);
    h.get_by_label("Rapide").click();
    h.run_steps(2);
    h.get_by_label("Moyen (Type I PPM)").click();
    h.run_steps(2);
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let ini = std::fs::read_to_string(prof.join("basic.ini")).unwrap();
    assert!(ini.contains("MeterDecayRate=11.76"), "{ini}");
    assert!(!ini.contains("SampleRate"));
    let c = saved(&mut h, &dir);
    let src = c.sources().into_iter().find(|s| s.name == "Musique").unwrap();
    assert!(src.push_to_talk && !src.push_to_mute);
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), None);
}

/// Paramètres, Raccourcis : V pour « Appuyer-pour-parler » de la source,
/// Ctrl+Z saisi comme combinaison n'annule rien, puis « Appliquer » écrit
/// les touches dans « hotkeys » de la source et dans le gestionnaire.
#[test]
fn parametres_raccourcis_appliques() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]
Name=Essai
",
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]
SceneCollection=Essai
SceneCollectionFile=Essai
Profile=Essai
ProfileDir=Essai
",
    )
    .unwrap();
    let path = dir.join("basic/scenes/Essai.json");
    let json = std::fs::read_to_string(&path).unwrap().replace(
        r#"{"name": "Titre", "source_uuid": "00000000-0000-4000-8000-0000000000c2", "id": 2, "visible": true, "locked": false}]}},"#,
        r#"{"name": "Titre", "source_uuid": "00000000-0000-4000-8000-0000000000c2", "id": 2, "visible": true, "locked": false},
            {"name": "Musique", "source_uuid": "00000000-0000-4000-8000-0000000000c3", "id": 3, "visible": true, "locked": false}]}},
        {"name": "Musique", "uuid": "00000000-0000-4000-8000-0000000000c3", "id": "ffmpeg_source", "versioned_id": "ffmpeg_source",
         "settings": {}, "mixers": 1, "hotkeys": {"libobs.mute": [{"key": "OBS_KEY_M", "control": true}]}},"#,
    );
    std::fs::write(&path, json).unwrap();
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1500.0, 1500.0));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Raccourcis clavier").click();
    h.run_steps(30);
    // Scènes d'abord (triées), puis sources ; la touche lue dans la
    // collection est affichée.
    let rows = &h.state().settings.as_ref().unwrap().hotkeys.rows;
    // Interface d'abord, sans groupe.
    let front: Vec<&str> = rows.iter().take_while(|r| r.source.is_none()).map(|r| r.full_name.as_str()).collect();
    assert_eq!(
        front,
        [
            "Commencer le streaming",
            "Arrêter le streaming",
            "Arrêter le streaming (immédiatement)",
            "Démarrer l'enregistrement",
            "Arrêter l'enregistrement",
            "Mettre en pause l'enregistrement",
            "Reprendre l'enregistrement",
            "Fractionner le fichier cible",
            "Ajouter un marqueur de chapitre à l'enregistrement",
            "Ajouter le repère 1",
            "Ajouter le repère 2",
            "Ajouter le repère 3",
            "Ajouter le repère 4",
            "Afficher ou cacher l'affichage en jeu",
            "Démarrer le tampon de relecture",
            "Arrêter le tampon de relecture",
            "Sauvegarder la relecture",
            "Activer le mode studio",
            "Désactiver le mode studio",
            "Transition",
            "Réinitialiser les statistiques",
            "Capture d'écran de la sortie",
            "Capture d'écran de la source sélectionnée"
        ]
    );
    let order: Vec<(&str, &str)> =
        rows.iter().filter_map(|r| r.source.as_ref().map(|s| (s.1.as_str(), r.full_name.as_str()))).take(6).collect();
    assert_eq!(
        order,
        [
            ("A", "Passer à la scène"),
            ("A", "Afficher 'Fond'"),
            ("A", "Cacher 'Fond'"),
            ("A", "Afficher 'Titre'"),
            ("A", "Cacher 'Titre'"),
            ("A", "Afficher 'Musique'")
        ]
    );
    assert!(
        rows.iter().position(|r| r.full_name == "Couper l'Audio").unwrap()
            > rows.iter().rposition(|r| r.full_name == "Passer à la scène").unwrap()
    );
    assert!(
        h.state()
            .settings
            .as_ref()
            .unwrap()
            .hotkeys
            .rows
            .iter()
            .any(|r| r.full_name == "Couper l'Audio" && !r.original.is_empty())
    );
    h.get_by_label("Touches de « Appuyer-pour-parler » (Musique)").scroll_to_me();
    h.run_steps(4);
    h.get_by_label("Touches de « Appuyer-pour-parler » (Musique)").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(2);
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), None);
    h.key_press(egui::Key::V);
    h.run_steps(2);
    h.get_by_label("Touches de « Transition »").scroll_to_me();
    h.run_steps(4);
    h.get_by_label("Touches de « Transition »").click();
    h.run_steps(2);
    h.key_press(egui::Key::F9);
    h.run_steps(2);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // La page est plus haute que la fenêtre : le bouton est amené en vue.
    h.get_by_label("Appliquer").scroll_to_me();
    h.run_steps(6);
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let c = saved(&mut h, &dir);
    let src = c.sources().into_iter().find(|s| s.name == "Musique").unwrap();
    let ptt = src.hotkeys.get_array("libobs.push-to-talk").expect("touches écrites");
    assert_eq!(ptt.len(), 1);
    assert_eq!(ptt.iter().next().unwrap().get_string("key"), "OBS_KEY_V");
    let mute = src.hotkeys.get_array("libobs.mute").unwrap();
    assert_eq!(mute.iter().next().unwrap().get_string("key"), "OBS_KEY_M");
    assert!(mute.iter().next().unwrap().get_bool("control"));
    assert!(h.state().hotkeys.bindings().iter().any(|b| b.key.key == obs_hotkey::Key::from_name("OBS_KEY_V")));
    // Raccourci de l'interface : dans [Hotkeys] du profil, comme OBS.
    let ini = obs_config::Config::open(prof.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(ini.get_string("Hotkeys", "OBSBasic.Transition"), Some(r#"{"bindings":[{"key":"OBS_KEY_F9"}]}"#));
    assert_eq!(ini.get_string("Hotkeys", "OBSBasic.EnablePreviewProgram"), None);
}

/// Raccourcis d'OBS lus dans la collection : F2 passe à la scène B, H cache
/// « Titre » de la scène A ; ni l'un ni l'autre ne crée d'étape d'annulation.
#[test]
fn raccourcis_de_scene() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let json = std::fs::read_to_string(&path)
        .unwrap()
        .replace(
            r#""settings": {"id_counter": 0, "custom_size": false, "items": []}},
        {"name": "C""#,
            r#""settings": {"id_counter": 0, "custom_size": false, "items": []},
         "hotkeys": {"OBSBasic.SelectScene": [{"key": "OBS_KEY_F2"}]}},
        {"name": "C""#,
        )
        .replace(
            r#""visible": true, "locked": false}]}},
        {"name": "B""#,
            r#""visible": true, "locked": false}]},
         "hotkeys": {"libobs.hide_scene_item.2": [{"key": "OBS_KEY_H"}]}},
        {"name": "B""#,
        );
    std::fs::write(&path, json).unwrap();
    let mut h = harness(&dir);
    let hk = h.state().hotkeys.clone();
    let press = |k: obs_hotkey::Key| {
        hk.query(|_| false);
        hk.query(|x| x == k);
        hk.query(|_| false);
    };
    press(obs_hotkey::Key::F2);
    h.run_steps(3);
    assert_eq!((h.state().scene.as_str(), h.state().program.as_str()), ("B", "B"));
    press(obs_hotkey::Key::H);
    h.run_steps(3);
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), None);
    let c = saved(&mut h, &dir);
    let (_, a) = c.scenes().into_iter().find(|(s, _)| s.name == "A").unwrap();
    assert_eq!(a.items.iter().map(|i| i.visible).collect::<Vec<_>>(), [true, false]);
    assert_eq!(c.current_program_scene(), "B");
    // Déjà caché : la touche ne fait plus rien.
    press(obs_hotkey::Key::H);
    h.run_steps(3);
    assert!(h.state().hk_queue.lock().unwrap().is_empty());
    // Mode studio par raccourci, puis Transition : l'aperçu passe au programme.
    h.state().hk_queue.lock().unwrap().push(crate::scene_hotkeys::Action::Studio(true));
    h.run_steps(3);
    assert!(h.state().studio);
    assert!(h.state().frontend_hk.as_ref().unwrap().studio_on.load(Ordering::SeqCst));
    h.state_mut().pick_scene("C".into());
    assert_eq!(h.state().program, "B");
    h.state().hk_queue.lock().unwrap().push(crate::scene_hotkeys::Action::Transition);
    h.run_steps(3);
    assert_eq!(h.state().program, "C");
}

/// Mixeur lié à la scène : la musique est liée à 0 dB dans A et à -25 dB
/// dans B ; repasser à A la fait remonter en fondu, sans étape
/// d'annulation, et un curseur touché pendant un fondu l'arrête.
#[test]
fn mixeur_lie_a_la_scene() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let musique = r#"{"name": "Musique", "source_uuid": "00000000-0000-4000-8000-0000000000c3", "id": 9, "visible": true, "locked": false}"#;
    let json = std::fs::read_to_string(&path)
        .unwrap()
        .replace(
            r#""visible": true, "locked": false}]}},
        {"name": "B""#,
            &format!(
                r#""visible": true, "locked": false}}, {musique}]}}}},
        {{"name": "B""#
            ),
        )
        .replace(
            r#""settings": {"id_counter": 0, "custom_size": false, "items": []}},
        {"name": "C""#,
            &format!(
                r#""settings": {{"id_counter": 9, "custom_size": false, "items": [{musique}]}}}},
        {{"name": "Musique", "uuid": "00000000-0000-4000-8000-0000000000c3", "id": "ffmpeg_source", "versioned_id": "ffmpeg_source", "settings": {{}}, "mixers": 1}},
        {{"name": "C""#
            ),
        );
    std::fs::write(&path, json).unwrap();
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1500.0, 1200.0));
    h.run_steps(4);
    let uuid = "00000000-0000-4000-8000-0000000000c3";
    let vol = |h: &Harness<'static, App>| h.state().strips.iter().find(|s| s.uuid == uuid).unwrap().fader.db();
    // A : liée à 0 dB.
    h.get_by_label("Lier Musique").click();
    h.run_steps(3);
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), Some("Lier au mixeur de la scène"));
    // B : -25 dB à la main, puis liée.
    h.state_mut().pick_scene("B".into());
    h.run_steps(3);
    h.state_mut().strips.iter_mut().find(|s| s.uuid == uuid).unwrap().set_db(-25.0);
    h.run_steps(3);
    h.get_by_label("Lier Musique").click();
    h.run_steps(3);
    // Fondu court pour le test (réglé dans le menu Options).
    h.state_mut().set_mix_fade(Some(300));
    h.state_mut().pick_scene("A".into());
    h.state_mut().set_mix_fade(Some(300));
    h.run_steps(2);
    let label = h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned);
    assert!(!h.state().fades.is_empty());
    let mid = vol(&h);
    assert!((-25.0..0.0).contains(&mid), "{mid}");
    std::thread::sleep(std::time::Duration::from_millis(350));
    h.run_steps(3);
    assert!(h.state().fades.is_empty());
    assert!(vol(&h).abs() < 1e-3, "{}", vol(&h));
    // Écrit dans la source, sans nouvelle étape d'annulation.
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned), label);
    let c = saved(&mut h, &dir);
    let src = c.sources().into_iter().find(|s| s.name == "Musique").unwrap();
    assert!((src.volume - 1.0).abs() < 1e-4);
    // Vers B, puis curseur touché pendant le fondu : il s'arrête là.
    h.state_mut().pick_scene("B".into());
    h.run_steps(2);
    assert!(!h.state().fades.is_empty());
    h.state_mut().strips.iter_mut().find(|s| s.uuid == uuid).unwrap().set_db(-6.0);
    h.run_steps(3);
    assert!(h.state().fades.is_empty());
    assert!((vol(&h) + 6.0).abs() < 1e-3);
    // B retient maintenant -6 dB (la source y est liée).
    let c = saved(&mut h, &dir);
    let (b, _) = c.scenes().into_iter().find(|(s, _)| s.name == "B").unwrap();
    let mix = crate::scene_mix::SceneMix::of(&b);
    assert!((obs_audio::mul_to_db(mix.level(uuid).unwrap()) + 6.0).abs() < 1e-3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Délier : la scène n'en retient plus rien.
    h.get_by_label("Lier Musique").click();
    h.run_steps(3);
    assert!(h.state().program_mix().level(uuid).is_none());
}

/// Paramètres, Général : double-clic en mode studio, étiquettes masquées,
/// disposition verticale, écrits dans user.ini (seulement ce qui change) ;
/// le logiciel suit aussitôt.
#[test]
fn parametres_stream_appliques() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]
Name=Essai
[Video]
OutputCX=1280
OutputCY=720
",
    )
    .unwrap();
    std::fs::write(
        prof.join("service.json"),
        r#"{"type":"rtmp_common","settings":{"service":"Twitch","server":"auto","key":"cle-de-test"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]
SceneCollection=Essai
SceneCollectionFile=Essai
Profile=Essai
ProfileDir=Essai
",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.set_size(egui::vec2(1500.0, 1100.0));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Stream (flux)").click();
    h.run_steps(3);
    // Clé masquée tant qu'on ne demande pas à la voir.
    let key = h.get_by_role_and_label(egui::accesskit::Role::PasswordInput, "Clé de stream");
    assert_ne!(egui_kittest::kittest::NodeT::accesskit_node(&key).value().as_deref(), Some("cle-de-test"));
    h.get_by_label("Afficher : Clé de stream").click();
    h.run_steps(3);
    assert!(h.query_by_label("Masquer : Clé de stream").is_some());
    // « Afficher tout... » : la liste complète, un service peu courant.
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Service").click();
    h.run_steps(3);
    assert!(h.query_by_label("Lovecast").is_none());
    h.get_by_label("Afficher tout...").click();
    h.run_steps(4);
    // Plus bas dans la liste : on y fait défiler la liste d'abord.
    h.get_by_label("Lovecast").scroll_to_me();
    h.run_steps(4);
    h.get_by_label("Lovecast").click();
    h.run_steps(3);
    // Valeurs recommandées du service, puis l'avertissement à confirmer.
    assert_eq!(h.state().settings.as_ref().unwrap().stream.now.service, "Lovecast");
    assert!(h.query_by_label_contains("Débit vidéo maximal : 8000 kbps").is_some());
    h.get_by_label("Ignorer les paramètres recommandés du service de streaming").click();
    h.run_steps(3);
    h.get_by_label("Oui").click();
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let saved = obs_data::Data::from_json_file(prof.join("service.json")).unwrap();
    assert_eq!(saved.get_string("type"), "rtmp_common");
    let st = saved.get_obj("settings").unwrap();
    assert_eq!(st.get_string("service"), "Lovecast");
    assert_eq!(st.get_string("server"), "rtmp://live-a.lovecastapp.com:5222/app");
    assert_eq!(st.get_string("key"), "cle-de-test");
    let c = obs_config::Config::open(prof.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert!(c.get_bool("Stream1", "IgnoreRecommended"));
}

/// Service qui impose sa résolution (`UpdateResFPSLimits`) : la question
/// d'OBS, puis la page Vidéo limitée aux valeurs du service.
#[test]
fn service_impose_resolution() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]
Name=Essai
[Video]
BaseCX=2560
BaseCY=1440
OutputCX=2560
OutputCY=1440
FPSCommon=60
",
    )
    .unwrap();
    std::fs::write(
        prof.join("service.json"),
        r#"{"type":"rtmp_common","settings":{"service":"Twitch","server":"auto","key":"cle-de-test"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]
SceneCollection=Essai
SceneCollectionFile=Essai
Profile=Essai
ProfileDir=Essai
",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.set_size(egui::vec2(1500.0, 1100.0));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Stream (flux)").click();
    h.run_steps(3);
    assert!(h.query_by_label("Résolution ou débit d'images incompatible").is_none());
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Service").click();
    h.run_steps(3);
    h.get_by_label("Facebook Live").scroll_to_me();
    h.run_steps(3);
    h.get_by_label("Facebook Live").click();
    h.run_steps(4);
    assert!(h.query_by_label("Résolution ou débit d'images incompatible").is_some());
    assert!(
        h.query_by_label_contains(
            "Résolution : 1920x1080
FPS : 60"
        )
        .is_some()
    );
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Oui").click();
    h.run_steps(4);
    assert!(h.query_by_label("Résolution ou débit d'images incompatible").is_none());
    h.get_by_label("Vidéo").click();
    h.run_steps(3);
    // Sortie : liste fermée des résolutions du service.
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Résolution de Sortie (mise à l'échelle)").click();
    h.run_steps(3);
    assert!(h.query_by_label("852x480").is_some());
    assert!(h.query_by_label("2560x1440").is_none());
    h.get_by_label("1280x720").click();
    h.run_steps(3);
    // Types entier et fraction grisés.
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Valeurs courantes pour le débit d'images (FPS)").click();
    h.run_steps(3);
    let int = h.get_by_label("Valeurs entières pour le débit d'images (FPS)");
    assert!(egui_kittest::kittest::NodeT::accesskit_node(&int).is_disabled());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let c = obs_config::Config::open(prof.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!((c.get_uint("Video", "OutputCX"), c.get_uint("Video", "OutputCY")), (1280, 720));
    assert_eq!((c.get_uint("Video", "FPSType"), c.get_string("Video", "FPSCommon")), (0, Some("60")));
    let saved = obs_data::Data::from_json_file(prof.join("service.json")).unwrap();
    assert_eq!(saved.get_obj("settings").unwrap().get_string("service"), "Facebook Live");
}

/// Compte Twitch lié dans OBS : clé masquée, réglages du compte, et
/// déconnexion appliquée tout de suite.
#[test]
fn compte_twitch_lie() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]
Name=Essai
[Auth]
Type=Twitch
",
    )
    .unwrap();
    std::fs::write(
        prof.join("service.json"),
        r#"{"type":"rtmp_common","settings":{"service":"Twitch","server":"auto","key":"cle-de-test"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]
SceneCollection=Essai
SceneCollectionFile=Essai
Profile=Essai
ProfileDir=Essai
",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.set_size(egui::vec2(1500.0, 1100.0));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Stream (flux)").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(egui::accesskit::Role::PasswordInput, "Clé de stream").is_none());
    assert!(h.query_by_label("Activer le mode Test de bande passante").is_some());
    assert!(h.query_by_role_and_label(egui::accesskit::Role::ComboBox, "Extensions du chat Twitch").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Déconnecter le compte").click();
    h.run_steps(3);
    h.get_by_label("Oui").click();
    h.run_steps(4);
    let c = obs_config::Config::open(prof.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert!(!c.has_user_value("Auth", "Type"));
    // La clé revient, vide, et le message pour lier un compte s'affiche.
    assert!(h.query_by_role_and_label(egui::accesskit::Role::PasswordInput, "Clé de stream").is_some());
    assert!(h.query_by_label_contains("Lier un compte (recommandé)").is_some());
}

#[test]
fn parametres_apparence_appliques() {
    use crate::theme;
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]
Name=Essai
",
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[General]
CurrentTheme3=Dark
[Appearance]
ObsRsTheme=com.obsproject.Yami.Classic
[Basic]
SceneCollection=Essai
SceneCollectionFile=Essai
Profile=Essai
ProfileDir=Essai
",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.set_size(egui::vec2(1500.0, 1000.0));
    // Le thème du programme, rangé à part de celui d'OBS.
    assert_eq!(h.state().appearance.theme, "com.obsproject.Yami.Classic");
    assert_eq!(theme::BACKGROUND(), egui::Color32::from_rgb(58, 57, 58));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Apparence").click();
    h.run_steps(3);
    // Style Grey : l'interface le prend aussitôt ; « Annuler » rend Classic.
    h.get_by_label("Thème Grey").click();
    h.run_steps(3);
    assert_eq!(theme::BACKGROUND(), egui::Color32::from_rgb(33, 33, 33));
    h.get_by_label("Annuler").click();
    h.run_steps(3);
    assert_eq!(theme::BACKGROUND(), egui::Color32::from_rgb(58, 57, 58));
    // Style Light, densité compacte, police 11, puis « Appliquer ».
    h.get_by_label("Thème Light").click();
    h.run_steps(3);
    assert!(!theme::is_dark());
    h.get_by_label("Compacte").click();
    h.get_by_role_and_label(egui::accesskit::Role::Slider, "Taille de la police").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let u = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(u.get_string("Appearance", "Theme"), Some("com.obsproject.Yami.Light"));
    assert_eq!(u.get_int("Appearance", "FontScale"), 11);
    assert_eq!(u.get_int("Appearance", "Density"), -3);
    assert_eq!(h.state().appearance.density, -3);
    assert!((theme::font_factor() - 1.1).abs() < 1e-6);
    assert_eq!(theme::TITLE(), egui::Color32::from_rgb(0x0a, 0x0a, 0x0a));
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.state_mut().page = crate::Page::Editor;
        h.run_steps(6);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
}

#[test]
fn parametres_general_appliques() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]
Name=Essai
",
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]
SceneCollection=Essai
SceneCollectionFile=Essai
Profile=Essai
ProfileDir=Essai
",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.set_size(egui::vec2(1500.0, 2600.0));
    // Sans le réglage, un double-clic en mode studio ne fait que choisir.
    h.state_mut().set_studio(true);
    h.run_steps(3);
    double_click(&mut h, "B");
    h.run_steps(3);
    assert_eq!((h.state().scene.as_str(), h.state().program.as_str()), ("B", "A"));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Général").click();
    h.run_steps(3);
    h.get_by_label("Effectuer la transition vers la scène en cas de double clic").click();
    h.get_by_label("Activer la mise en page portrait/verticale").click();
    h.get_by_label("Afficher les étiquettes d'aperçu ou de programme").click();
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let u = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert!(u.get_bool("BasicWindow", "TransitionOnDoubleClick"));
    assert!(u.get_bool("BasicWindow", "StudioPortraitLayout"));
    assert!(!u.get_bool("BasicWindow", "StudioModeLabels"));
    assert_eq!(u.get_string("BasicWindow", "SnappingEnabled"), None);
    assert_eq!(u.get_string("Basic", "Profile"), Some("Essai"));
    let g = h.state().general.studio;
    assert!(g.double_click && g.portrait && !g.labels);
    // Le double-clic passe maintenant la scène au programme.
    h.state_mut().page = crate::Page::Editor;
    h.run_steps(3);
    double_click(&mut h, "C");
    h.run_steps(3);
    assert_eq!((h.state().scene.as_str(), h.state().program.as_str()), ("C", "C"));
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        // Ligne non choisie : la couleur se voit.
        h.get_by_label("Titre").click();
        h.run_steps(4);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
}

/// Menu Afficher : icônes de source, barre d'état et barres d'outils des
/// docks masquées et rangées dans user.ini ; Édition > Verrouiller la
/// prévisualisation : un clic dans l'aperçu ne choisit plus rien.
#[test]
fn menu_afficher_et_apercu_verrouille() {
    let dir = fixture();
    let mut h = harness(&dir);
    for label in ["Icônes de source", "Barre d'état", "Barres d'outils des Docks"] {
        h.get_by_label("Afficher").click();
        h.run_steps(2);
        h.get_by_label(label).click();
        h.run_steps(2);
    }
    let v = h.state().view;
    assert!(!v.source_icons && !v.status_bar && !v.toolbars && v.context_bar);
    let u = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert!(!u.get_bool("BasicWindow", "ShowSourceIcons"));
    assert!(!u.get_bool("BasicWindow", "ShowStatusBar"));
    assert!(!u.get_bool("BasicWindow", "ShowListboxToolbars"));
    assert_eq!(u.get_string("BasicWindow", "ShowContextToolbars"), None);
    // Barre des docks masquée : le bouton « Ajouter une scène » n'est plus là.
    assert!(h.query_by_label("Ajouter une scène").is_none());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Aperçu verrouillé.
    h.get_by_label("Édition").click();
    h.run_steps(2);
    h.get_by_label("Verrouiller la prévisualisation").click();
    h.run_steps(2);
    assert!(h.state().doc.as_ref().unwrap().preview_locked());
    let at = egui::pos2(640.0, 300.0);
    h.hover_at(at);
    h.step();
    h.drag_at(at);
    h.step();
    h.drop_at(at);
    h.run_steps(3);
    assert_eq!(h.state().selected, None);
    let c = saved(&mut h, &dir);
    assert!(c.data.get_bool("preview_locked"));
    // Déverrouillé : le même clic choisit l'élément.
    h.state_mut().doc.as_mut().unwrap().set_preview_locked(false);
    h.hover_at(at);
    h.step();
    h.drag_at(at);
    h.step();
    h.drop_at(at);
    h.run_steps(3);
    assert!(h.state().selected.is_some());
}

/// Scènes en grille : bascule par Afficher > Mode d'affichage des scènes,
/// rangée dans user.ini (`gridMode`) ; les cases se rangent en colonnes et
/// un glisser en deux dimensions change l'ordre.
#[test]
fn scenes_en_grille() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Afficher").click();
    h.run_steps(2);
    h.get_by_label("Mode d'affichage des scènes").click();
    h.run_steps(2);
    h.get_by_label("Grille").click();
    h.run_steps(3);
    assert!(h.state().view.grid);
    let u = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert!(u.get_bool("BasicWindow", "gridMode"));
    // Bloc Scènes étroit : deux colonnes, A et B côte à côte, C dessous.
    let (a, b, c) = (h.get_by_label("A").rect(), h.get_by_label("B").rect(), h.get_by_label("C").rect());
    assert_eq!(a.top(), b.top());
    assert!(b.left() > a.right() - 1.0);
    assert!(c.top() > a.bottom() - 1.0);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // C posée devant A (moitié gauche de la case A).
    drag(&mut h, c.center(), egui::pos2(a.left() + 10.0, a.center().y));
    let saved = saved(&mut h, &dir);
    let order: Vec<String> = saved.scene_order();
    assert_eq!(order, ["C", "A", "B"]);
}

/// « Définir la couleur » : une pastille, puis une couleur personnalisée
/// (Annuler rend l'ancienne), rangées comme OBS dans les
/// `private_settings` de l'élément.
#[test]
fn couleur_des_elements() {
    let dir = fixture();
    let mut h = harness(&dir);
    let open_menu = |h: &mut Harness<'static, App>| {
        h.get_by_label("Fond").click_secondary();
        h.run_steps(2);
        h.get_by_label_contains("Définir la couleur").click();
        h.run_steps(2);
    };
    open_menu(&mut h);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT3") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Vert").click();
    h.run_steps(3);
    let c = saved(&mut h, &dir);
    let fond = item(&c, "A", "Fond");
    assert_eq!(fond.private_settings.get_int("color-preset"), 4);
    assert_eq!(fond.private_settings.get_string("color"), "");
    // Couleur personnalisée : la fenêtre part de #55FF0000 ; Annuler.
    open_menu(&mut h);
    h.get_by_label("Couleur personnalisée").click();
    h.run_steps(3);
    assert_eq!(h.get_by_label("Code de la couleur").value().as_deref(), Some("#55ff0000"));
    h.get_by_label("Annuler").click();
    h.run_steps(3);
    assert!(h.state().color_dialog.is_none());
    assert_eq!(item(&saved(&mut h, &dir), "A", "Fond").private_settings.get_int("color-preset"), 4);
    // Puis un code tapé et OK.
    open_menu(&mut h);
    h.get_by_label("Couleur personnalisée").click();
    h.run_steps(3);
    let field = h.get_by_label("Code de la couleur");
    field.focus();
    field.type_text("");
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_label("Code de la couleur").type_text("#80ff8020");
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        // Le fondu d'apparition suit l'horloge réelle.
        std::thread::sleep(std::time::Duration::from_millis(300));
        h.run_steps(1);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("OK").click();
    h.run_steps(3);
    let fond = item(&saved(&mut h, &dir), "A", "Fond");
    assert_eq!(fond.private_settings.get_int("color-preset"), 1);
    assert_eq!(fond.private_settings.get_string("color"), "#80ff8020");
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Effacer, et Ctrl+Z la rend.
    open_menu(&mut h);
    h.get_by_label("Effacer").click();
    h.run_steps(3);
    assert_eq!(item(&saved(&mut h, &dir), "A", "Fond").private_settings.get_int("color-preset"), 0);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(3);
    let fond = item(&saved(&mut h, &dir), "A", "Fond");
    assert_eq!(fond.private_settings.get_int("color-preset"), 1);
    assert_eq!(fond.private_settings.get_string("color"), "#80ff8020");
}

/// Grouper (clic droit > Grouper les éléments sélectionnés) : le groupe
/// « Groupe » prend la place de l'élément, son nom est à saisir, les
/// copies dégroupées sont écrites ; Dissocier rend l'élément avec un
/// nouveau numéro et retire le groupe.
#[test]
fn grouper_et_dissocier() {
    let dir = fixture();
    let mut h = harness(&dir);
    let before = item(&saved(&mut h, &dir), "A", "Fond").absolute_pos(BASE);
    h.get_by_label("Fond").click_secondary();
    h.run_steps(2);
    h.get_by_label_contains("Grouper les éléments sélectionnés").click();
    h.run_steps(3);
    // Renommage ouvert sur « Groupe » : Entrée le garde.
    assert!(h.state().renaming.is_some());
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let c = saved(&mut h, &dir);
    assert_eq!(items(&c, "A"), ["Groupe", "Titre"]);
    assert_eq!(c.groups().len(), 1);
    let (_, g) = c.scenes().into_iter().find(|(s, _)| s.name == "Groupe").unwrap();
    assert_eq!(g.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["Fond"]);
    // Le groupe a la taille de la source (couleur 1920×1080 par défaut).
    assert_eq!(g.custom_size, Some(obs_scene::Canvas::new(1920, 1080)));
    let gi = item(&c, "A", "Groupe");
    assert_eq!(gi.group_backups.len(), 1);
    assert_eq!(gi.group_backups[0].get_vec2("pos"), Some(before));
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.get_by_role_and_label(egui::accesskit::Role::ListItem, "Groupe").click();
        h.run_steps(4);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Dissocier.
    h.get_by_role_and_label(egui::accesskit::Role::ListItem, "Groupe").click_secondary();
    h.run_steps(2);
    h.get_by_label_contains("Dissocier").click();
    h.run_steps(3);
    let c = saved(&mut h, &dir);
    assert_eq!(items(&c, "A"), ["Fond", "Titre"]);
    assert!(c.groups().is_empty());
    let fond = item(&c, "A", "Fond");
    assert_eq!(fond.id, 4);
    assert_eq!(fond.absolute_pos(BASE), before);
    // Ctrl+Z : le groupe revient.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(3);
    assert_eq!(items(&saved(&mut h, &dir), "A"), ["Groupe", "Titre"]);
}

/// Clic droit > Mode de fusion / Filtre de mise à l'échelle / Méthode de
/// fusion : rangés dans l'élément comme OBS, chacun sa ligne d'annulation ;
/// pas de désentrelacement pour une source qui n'est pas une vidéo
/// asynchrone.
#[test]
fn rendu_des_elements() {
    let dir = fixture();
    let mut h = harness(&dir);
    let pick = |h: &mut Harness<'static, App>, menu: &str, choice: &str| {
        h.get_by_label("Fond").click_secondary();
        h.run_steps(2);
        h.get_by_label_contains(menu).click();
        h.run_steps(2);
        h.get_by_label(choice).click();
        h.run_steps(3);
    };
    pick(&mut h, "Mode de fusion", "Produit");
    pick(&mut h, "Filtre de mise à l'échelle", "Lanczos");
    pick(&mut h, "Méthode de fusion", "SRGB désactivé");
    let fond = item(&saved(&mut h, &dir), "A", "Fond");
    assert_eq!(fond.blend_type, obs_scene::BlendType::Multiply);
    assert_eq!(fond.scale_filter, obs_scene::ScaleFilter::Lanczos);
    assert_eq!(fond.blend_method, obs_scene::BlendMethod::SrgbOff);
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), Some("Méthode de Fusion sur \"Fond\" dans \"A\""));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(3);
    let fond = item(&saved(&mut h, &dir), "A", "Fond");
    assert_eq!(fond.blend_method, obs_scene::BlendMethod::Default);
    assert_eq!(fond.scale_filter, obs_scene::ScaleFilter::Lanczos);
    // Une couleur n'est pas une vidéo asynchrone.
    h.get_by_label("Fond").click_secondary();
    h.run_steps(2);
    assert!(h.query_by_label_contains("Désentrelacement").is_none());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.get_by_label_contains("Mode de fusion").hover();
        h.run_steps(3);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    // Désentrelacement d'une source : écrit dans la source.
    let uuid = "00000000-0000-4000-8000-0000000000c1".to_owned();
    let label = "Mode de Désentrelacement sur \"Fond\"".to_owned();
    h.state_mut().run(crate::edit::Cmd::Deinterlace {
        uuid,
        label,
        mode: Some(obs_scene::DeinterlaceMode::Yadif2x),
        order: None,
    });
    let c = saved(&mut h, &dir);
    let fond = c.sources().into_iter().find(|s| s.name == "Fond").unwrap();
    assert_eq!(fond.deinterlace_mode, obs_scene::DeinterlaceMode::Yadif2x);
}

/// Transitions d'affichage et de masquage : Fondu choisi (nom et durée
/// d'OBS), durée changée sans étape d'annulation, copier puis coller sur
/// le masquage d'un autre élément, Aucune.
#[test]
fn transitions_des_elements() {
    let dir = fixture();
    let mut h = harness(&dir);
    let open = |h: &mut Harness<'static, App>, row: &str, menu: &str| {
        h.get_by_label(row).click_secondary();
        h.run_steps(2);
        h.get_by_label_contains(menu).click();
        h.run_steps(2);
    };
    open(&mut h, "Fond", "Transition à l'affichage");
    h.get_by_label("Fondu").click();
    h.run_steps(3);
    let fond = item(&saved(&mut h, &dir), "A", "Fond");
    let t = fond.show_transition.transition.clone().unwrap();
    assert_eq!(t.id, "fade_transition");
    assert_eq!(t.name, "Fond Transition à l'affichage");
    assert_eq!(fond.show_transition.duration, 300);
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), Some("Afficher la transition pour 'Fond'"));
    // Durée : champ du menu.
    open(&mut h, "Fond", "Transition à l'affichage");
    h.get_by_label("Durée de la transition à l'affichage").set_value_accesskit(1200.0);
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Copier").click();
    h.run_steps(3);
    assert_eq!(item(&saved(&mut h, &dir), "A", "Fond").show_transition.duration, 1200);
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), Some("Afficher la transition pour 'Fond'"));
    // Coller sur le masquage de Titre.
    open(&mut h, "Titre", "Transition de masquage");
    h.get_by_label("Coller").click();
    h.run_steps(3);
    let titre = item(&saved(&mut h, &dir), "A", "Titre");
    assert_eq!(titre.hide_transition.duration, 1200);
    assert_eq!(titre.hide_transition.transition.unwrap().name, "Fond Transition à l'affichage");
    // Aucune.
    open(&mut h, "Fond", "Transition à l'affichage");
    h.get_by_label("Aucune").click();
    h.run_steps(3);
    assert_eq!(item(&saved(&mut h, &dir), "A", "Fond").show_transition, obs_scene::ItemTransition::default());
}

/// Propriétés d'une transition d'élément : un type réglable choisi ouvre
/// sa fenêtre (comme OBS) ; OK garde, Annuler reprend.
#[test]
fn proprietes_des_transitions_d_element() {
    let dir = fixture();
    let mut h = harness(&dir);
    let open = |h: &mut Harness<'static, App>| {
        h.get_by_label("Fond").click_secondary();
        h.run_steps(2);
        h.get_by_label_contains("Transition à l'affichage").click();
        h.run_steps(2);
    };
    open(&mut h);
    h.get_by_label("Balayage").click();
    h.run_steps(3);
    assert!(h.state().trans_props.is_some());
    h.get_by_label("Recouvrement").click();
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.state().trans_props.is_none());
    let t = item(&saved(&mut h, &dir), "A", "Fond").show_transition.transition.unwrap();
    assert_eq!(t.id, "swipe_transition");
    assert!(t.settings.get_bool("swipe_in"));
    // Rouvert par le menu, changé puis Annuler : rien ne reste.
    open(&mut h);
    h.get_by_label("Propriétés").click();
    h.run_steps(3);
    h.get_by_label("Recouvrement").click();
    h.run_steps(3);
    h.get_by_label("Annuler").click();
    h.run_steps(3);
    let t = item(&saved(&mut h, &dir), "A", "Fond").show_transition.transition.unwrap();
    assert!(t.settings.get_bool("swipe_in"));
}

/// Clic droit d'une scène : Forcer une transition (nom, durée) et
/// Afficher dans la multivue, rangés dans la scène comme OBS.
#[test]
fn transition_forcee_et_multivue() {
    let dir = fixture();
    let mut h = harness(&dir);
    let open = |h: &mut Harness<'static, App>| {
        h.get_by_role_and_label(egui::accesskit::Role::ListItem, "B").click_secondary();
        h.run_steps(2);
    };
    open(&mut h);
    h.get_by_label_contains("Forcer une transition").click();
    h.run_steps(2);
    h.get_by_label("Coupure").click();
    h.run_steps(3);
    open(&mut h);
    h.get_by_label_contains("Forcer une transition").click();
    h.run_steps(2);
    h.get_by_label("Durée de la transition forcée").set_value_accesskit(800.0);
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    open(&mut h);
    h.get_by_label("Afficher dans la multivue").click();
    h.run_steps(3);
    let c = saved(&mut h, &dir);
    let b = c.sources().into_iter().find(|s| s.name == "B").unwrap();
    assert_eq!(b.private_settings.get_string("transition"), "Coupure");
    assert_eq!(b.private_settings.get_int("transition_duration"), 800);
    assert!(b.private_settings.has_user_value("show_in_multiview"));
    assert!(!b.private_settings.get_bool("show_in_multiview"));
    // Comme OBS, pas d'étape d'annulation.
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), None);
}

#[test]
fn mise_a_l_echelle_et_zoom_de_l_apercu() {
    let dir = fixture();
    let mut h = harness(&dir);
    // Adapté à la fenêtre au départ ; le bouton + passe à l'échelle fixe.
    assert!(!h.state().zoom.fixed);
    let from = h.state().zoom.level;
    h.get_by_label("Agrandir").click();
    h.run_steps(2);
    let z = h.state().zoom;
    assert!(z.fixed);
    assert_eq!(z.level, from + 1);
    assert!(h.query_by_label(&z.percent()).is_some());
    // Édition > Mise à l'échelle de l'aperçu > Canevas : 100 %.
    h.get_by_label("Édition").click();
    h.run_steps(2);
    h.get_by_label("Mise à l'échelle de l'aperçu").click();
    h.run_steps(2);
    h.get_by_label_contains("Canevas (").click();
    h.run_steps(3);
    assert_eq!((h.state().zoom.level, h.state().zoom.amount), (0, 1.0));
    assert!(h.query_by_label("100%").is_some());
    // Espace maintenu : la molette zoome, le glisser fait défiler.
    let at = egui::pos2(640.0, 300.0);
    h.hover_at(at);
    h.step();
    h.key_down(egui::Key::Space);
    h.step();
    for _ in 0..2 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    assert_eq!(h.state().zoom.level, 2);
    let before = h.state().zoom.scroll;
    h.drag_at(at);
    h.step();
    h.hover_at(at + egui::vec2(-120.0, -60.0));
    h.step();
    h.drop_at(at + egui::vec2(-120.0, -60.0));
    h.run_steps(2);
    h.key_up(egui::Key::Space);
    h.run_steps(2);
    let after = h.state().zoom.scroll;
    assert!(after.0 < before.0 && after.1 < before.1, "{before:?} -> {after:?}");
    // Le glisser n'a pas déplacé d'élément.
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), None);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        std::thread::sleep(std::time::Duration::from_millis(300));
        h.run_steps(2);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Réinitialiser le zoom : 100 % et vue recentrée.
    h.get_by_label("Édition").click();
    h.run_steps(2);
    h.get_by_label("Mise à l'échelle de l'aperçu").click();
    h.run_steps(2);
    h.get_by_label("Réinitialiser le zoom").click();
    h.run_steps(3);
    let z = h.state().zoom;
    assert_eq!((z.level, z.scroll), (0, (0.0, 0.0)));
    // Clic droit dans l'aperçu : le menu d'OBS, puis Activer l'aperçu.
    h.get_by_label("Réduire").click();
    h.run_steps(2);
    assert_eq!(h.state().zoom.level, -1);
    h.hover_at(egui::pos2(640.0, 300.0));
    h.step();
    h.event(egui::Event::PointerButton {
        pos: egui::pos2(640.0, 300.0),
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.event(egui::Event::PointerButton {
        pos: egui::pos2(640.0, 300.0),
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
    assert!(h.query_by_label("Verrouiller la prévisualisation").is_some());
    assert_eq!(h.query_all_by_label_contains("Ajouter une source").count(), 2);
    // L'élément sous le clic est choisi et son menu suit.
    assert!(h.state().selected.is_some());
    assert!(h.query_by_label_contains("Définir la couleur").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        std::thread::sleep(std::time::Duration::from_millis(300));
        h.run_steps(2);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Activer l'aperçu").click();
    h.run_steps(3);
    assert!(!h.state().view.preview);
    assert!(h.query_by_label("L'aperçu est actuellement désactivé").is_some());
    let u = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert!(!u.get_bool("BasicWindow", "PreviewEnabled"));
    // Clic droit sur le message : Activer l'aperçu.
    h.get_by_label("L'aperçu est actuellement désactivé").click_secondary();
    h.run_steps(2);
    h.get_by_label("Activer l'aperçu").click();
    h.run_steps(3);
    assert!(h.state().view.preview);
    assert!(h.query_by_label("L'aperçu est actuellement désactivé").is_none());
}

/// Paramètres > Général > Aperçu : zones sûres, guides d'espacement et
/// débordement de l'élément choisi.
#[test]
fn reperes_de_l_apercu() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(prof.join("basic.ini"), "[General]\nName=Essai\n").unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1500.0, 2600.0));
    assert!(h.state().general.preview.spacing && !h.state().general.preview.safe_areas);
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Général").click();
    h.run_steps(3);
    h.query_all_by_label("Afficher les zones sûres (EBU R 95)").next().expect("zones sûres").click();
    h.run_steps(2);
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let u = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert!(u.get_bool("BasicWindow", "ShowSafeAreas"));
    assert_eq!(u.get_string("BasicWindow", "SpacingHelpersEnabled"), None);
    assert!(h.state().general.preview.safe_areas);
    h.state_mut().page = crate::Page::Editor;
    h.set_size(egui::vec2(1500.0, 920.0));
    // « Fond » réduit de moitié et poussé hors du coin gauche : il déborde.
    {
        let s = h.state_mut();
        let doc = s.doc.as_mut().unwrap();
        doc.edit_item("Transformer", "A", 1, |it, c| {
            let mut info = it.info(c);
            info.pos.x = -200.0;
            info.pos.y = 300.0;
            info.scale.x = 0.5;
            info.scale.y = 0.5;
            it.set_info(&info, c);
        });
        s.refresh();
        s.selected = Some("00000000-0000-4000-8000-0000000000c1".into());
    }
    h.run_steps(3);
    // Les guides de « Fond » : haut et bas (la gauche sort du canevas).
    let s = h.state();
    let (scene, id, _) = s.selected_item().unwrap();
    let (item, _) = s.item_at(&scene, id).unwrap();
    let (w, hh) = s.sizes.get("00000000-0000-4000-8000-0000000000c1").copied().expect("taille de la couleur connue");
    let base = s.loaded.as_ref().unwrap().base;
    let frame = item.transform(base, w, hh).frame;
    let sp = crate::preview_guides::spacers(&item, &frame, 0.0, (base.width, base.height), 1.0);
    // Haut, bas, droite ; la gauche sort du canevas.
    assert_eq!(sp.len(), 3);
    assert_eq!((sp[0].px, sp[2].px), (300, 1160));
    assert!(!sp[0].horizontal && !sp[1].horizontal && sp[2].horizontal);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
}

/// Un menu qui s'ouvre glisse en place : décalé vers le haut aux premières
/// images, à sa place ensuite.
#[test]
fn menus_qui_glissent_a_l_ouverture() {
    let dir = fixture();
    let mut h = harness_dt(&dir, 0.03);
    h.get_by_label("Édition").click();
    h.step();
    h.step();
    let offset = |h: &Harness<'static, App>| {
        let ctx = h.ctx.clone();
        let layers: Vec<egui::LayerId> = ctx.memory(|m| m.areas().visible_layer_ids().into_iter().collect());
        layers
            .into_iter()
            .filter(|l| l.order == egui::Order::Foreground)
            .filter_map(|l| ctx.layer_transform_to_global(l))
            .map(|t| t.translation.y)
            .fold(0.0_f32, f32::min)
    };
    let early = offset(&h);
    assert!(early < -0.5, "menu déjà en place : {early}");
    h.run_steps(12);
    assert_eq!(offset(&h), 0.0);
    assert!(h.query_by_label("Verrouiller la prévisualisation").is_some());
}

/// Paramètres > Accessibilité : couleurs d'OBS (préréglage Daltoniens,
/// une couleur choisie) et « Réduire les animations ».
#[test]
fn page_accessibilite() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(prof.join("basic.ini"), "[General]\nName=Essai\n").unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1500.0, 1200.0));
    assert_eq!(crate::a11y::colors(), crate::a11y::Colors::theme());
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Accessibilité").click();
    h.run_steps(3);
    h.get_by_label("Utiliser des couleurs différentes").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Préréglage des couleurs").click();
    h.run_steps(2);
    h.get_by_label("Daltoniens").click();
    h.run_steps(2);
    // Une couleur choisie : le préréglage passe à « Personnalisé ».
    h.get_by_label("Sélectionner : Bordure de la source (survol)").click();
    h.run_steps(3);
    h.get_by_label("Code de la couleur").type_text("");
    h.get_by_label("Code de la couleur").focus();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_label("Code de la couleur").type_text("#12ab34");
    h.run_steps(2);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        std::thread::sleep(std::time::Duration::from_millis(300));
        h.run_steps(2);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("OK").click();
    h.run_steps(2);
    h.get_by_label("Réduire les animations").click();
    h.run_steps(2);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let u = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert!(u.get_bool("Accessibility", "OverrideColors"));
    assert_eq!(u.get_int("Accessibility", "ColorPreset"), 99);
    assert_eq!(u.get_int("Accessibility", "SelectRed"), 0x3349F9);
    assert_eq!(u.get_int("Accessibility", "SelectBlue"), 0xFF34AB12);
    let c = crate::a11y::colors();
    assert_eq!(c.selection, crate::a11y::rgb(0x3349F9));
    assert_eq!(c.hover, egui::Color32::from_rgb(0x12, 0xab, 0x34));
    assert!(crate::theme::reduced_motion());
    assert_eq!(h.ctx.global_style().animation_time, 0.0);
    // Un menu s'ouvre directement à sa place.
    h.state_mut().page = crate::Page::Editor;
    h.run_steps(3);
    h.get_by_label("Édition").click();
    h.step();
    h.step();
    let ctx = h.ctx.clone();
    let layers: Vec<egui::LayerId> = ctx.memory(|m| m.areas().visible_layer_ids().into_iter().collect());
    let moved = layers
        .into_iter()
        .filter(|l| l.order == egui::Order::Foreground)
        .filter_map(|l| ctx.layer_transform_to_global(l))
        .any(|t| t.translation.y != 0.0);
    assert!(!moved);
    crate::theme::set_reduced_motion(&ctx, false);
}

/// Nouveaux messages du chat et nouvel événement : ils glissent en place,
/// l'événement reste mis en valeur quelques secondes.
#[test]
fn chat_et_activite_animes() {
    use obs_chat::{Event, EventKind, Item, Message, Part, Platform};
    let dir = fixture();
    let mut h = harness(&dir);
    let now = std::time::SystemTime::now();
    let msg = |id: &str, user: &str, text: &str| {
        Item::Message(Message {
            platform: Platform::Twitch,
            channel: "chaine".into(),
            id: id.into(),
            user_id: id.into(),
            user: user.into(),
            color: None,
            badges: Vec::new(),
            parts: vec![Part::Text(text.into())],
            bits: 0,
            time: now,
        })
    };
    {
        let chat = &mut h.state_mut().chat;
        chat.follow_offline("chaine");
        chat.apply(msg("1", "Alice", "bonjour tout le monde"));
        chat.apply(msg("2", "Bruno", "salut !"));
        chat.apply(Item::Event(Event {
            platform: Platform::Twitch,
            channel: "chaine".into(),
            user: "Chloé".into(),
            kind: EventKind::Resub { tier: 1, months: 14 },
            message: "merci pour les lives".into(),
            time: now,
        }));
    }
    h.run_steps(2);
    assert!(h.query_by_label_contains("bonjour tout le monde").is_some());
    assert!(h.query_by_label_contains("Réabonnement · 14 mois").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        std::thread::sleep(std::time::Duration::from_millis(400));
        h.run_steps(2);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
}

/// Chat de toutes les plateformes, événements de chacune, fenêtre « Follows
/// et dons ».
#[test]
fn chat_toutes_plateformes() {
    use obs_chat::{Event, EventKind, Item, Message, Part, Platform, Status};
    let dir = fixture();
    let mut h = harness(&dir);
    let now = std::time::SystemTime::now();
    {
        let chat = &mut h.state_mut().chat;
        for (p, user) in [(Platform::Twitch, "Alice"), (Platform::YouTube, "Bruno"), (Platform::TikTok, "Chloé")] {
            chat.settings.channels.push(obs_chat::Channel { platform: p, name: "moi".into() });
            chat.apply(Item::Status { platform: p, channel: "moi".into(), status: Status::Connected });
            chat.apply(Item::Stats {
                platform: p,
                channel: "moi".into(),
                viewers: Some(400),
                likes: None,
                followers: None,
            });
            chat.apply(Item::Message(Message {
                platform: p,
                channel: "moi".into(),
                id: user.into(),
                user_id: user.into(),
                user: user.into(),
                color: None,
                badges: Vec::new(),
                parts: vec![Part::Text(format!("bonjour de {user}"))],
                bits: 0,
                time: now,
            }));
        }
        for (p, user, kind) in [
            (Platform::Twitch, "Dan", EventKind::Follow),
            (Platform::YouTube, "Eve", EventKind::Tip { amount: "5,00 €".into() }),
            (Platform::StreamElements, "Fan", EventKind::Tip { amount: "2,50 €".into() }),
            (Platform::TikTok, "Gus", EventKind::Present { name: "Rose".into(), count: 7, coins: 7 }),
            (Platform::YouTube, "Hugo", EventKind::Sub { tier: 1 }),
        ] {
            chat.apply(Item::Event(Event {
                platform: p,
                channel: "moi".into(),
                user: user.into(),
                kind,
                message: String::new(),
                time: now,
            }));
        }
        chat.services_open = true;
    }
    h.run_steps(4);
    for t in [
        "bonjour de Bruno",
        "Nouveau follow",
        "Super Chat · 5,00 €",
        "Don · 2,50 €",
        "7 × Rose · 7 pièces",
        "Nouveau membre",
        "1\u{a0}200",
        "JWT Token",
    ] {
        assert!(h.query_all_by_label_contains(t).next().is_some(), "{t}");
    }
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Une page qui attend une réponse : bandeau et bouton.
    h.state_mut().chat.services_open = false;
    h.state_mut().chat.apply(Item::Status {
        platform: Platform::TikTok,
        channel: "moi".into(),
        status: Status::Refused("TikTok demande une vérification".into()),
    });
    h.run_steps(2);
    assert!(h.query_by_label_contains("Ouvrir la page").is_some());
}

/// Chaînes liées au compte : écrire dans le chat, refus du site affiché,
/// menu d'un message (bannir). Site d'essai local.
#[test]
fn ecrire_et_moderer() {
    use obs_chat::{Item, Message, Part, Platform};
    let site = crate::account::tests::FakeSite::start();
    let dir = fixture();
    let mut h = harness(&dir);
    {
        let app = h.state_mut();
        app.account.site_edit = site.url.clone();
        app.account.sign_in();
        app.chat.follow_offline("moi_tv");
        app.chat.follow_offline("quelqu_un");
        for (channel, text) in [("moi_tv", "chez moi"), ("quelqu_un", "chez un autre")] {
            app.chat.apply(Item::Message(Message {
                platform: Platform::Twitch,
                channel: channel.into(),
                id: "m1".into(),
                user_id: "42".into(),
                user: "Alice".into(),
                color: None,
                badges: Vec::new(),
                parts: vec![Part::Text(text.into())],
                bits: 0,
                time: std::time::SystemTime::now(),
            }));
        }
    }
    let wait = |h: &mut Harness<'static, App>, what: &str, ok: &dyn Fn(&Harness<'static, App>) -> bool| {
        let start = std::time::Instant::now();
        while !ok(h) {
            assert!(start.elapsed().as_secs() < 15, "{what}");
            h.run_steps(1);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let called = |c: &str| site.calls.lock().unwrap().iter().any(|x| x == c);
    wait(&mut h, "chaînes liées", &|h| h.state().chat.linked.len() == 2);
    h.run_steps(2);
    let write = |h: &mut Harness<'static, App>, text: &str| {
        h.get_by_label("Écrire dans le chat").click();
        h.run_steps(1);
        h.get_by_label("Écrire dans le chat").type_text(text);
        h.run_steps(1);
        h.get_by_label("Envoyer").click();
        h.run_steps(1);
    };
    write(&mut h, "salut");
    wait(&mut h, "message envoyé", &|_| {
        called("/api/v1/chat/twitch/messages message=salut") && called("/api/v1/chat/tiktok/messages message=salut")
    });
    write(&mut h, "refus");
    wait(&mut h, "refus affiché", &|h| {
        h.query_by_label_contains("Message non envoyé : refusé par la plateforme").is_some()
    });
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("chez un autre").click_secondary();
    h.run_steps(3);
    assert!(h.query_by_label("Copier le message").is_some());
    assert!(h.query_by_label("Bannir").is_none(), "jamais chez quelqu'un d'autre");
    h.get_by_label("Copier le pseudo").click();
    h.run_steps(3);
    h.get_by_label("chez moi").click_secondary();
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Bannir").click();
    h.run_steps(1);
    wait(&mut h, "bannissement", &|_| called("/api/v1/chat/twitch/bans user_id=42"));
    h.run_steps(2);
    assert!(h.query_by_label("Bannir").is_none(), "menu fermé");
}

/// Bot de chat : il répond à l'écran sans compte, dans le chat avec ; la
/// fenêtre et ses onglets ; une musique passe par la file et la page.
#[test]
fn bot_de_chat() {
    use egui::accesskit::Role;
    use obs_chat::{Item, Message, Part, Platform};
    let dir = fixture();
    let mut h = harness(&dir);
    let say = |h: &mut Harness<'static, App>, user: &str, badge: &str, text: &str| {
        h.state_mut().chat.apply(Item::Message(Message {
            platform: Platform::Twitch,
            channel: "moi".into(),
            id: user.into(),
            user_id: user.into(),
            user: user.into(),
            color: None,
            badges: vec![badge.into()],
            parts: vec![Part::Text(text.into())],
            bits: 0,
            time: std::time::SystemTime::now(),
        }));
        h.run_steps(3);
    };
    {
        let app = h.state_mut();
        app.chat.follow_offline("moi");
        app.alerts_ui.server = Some(crate::overlay::Server::start(0, Default::default()).unwrap());
        let s = &mut app.bot.settings;
        s.enabled = true;
        s.points = true;
        s.music.enabled = true;
        s.commands.push(crate::bot::Command {
            name: "!discord".into(),
            reply: "Rejoins-nous, {nom}".into(),
            ..Default::default()
        });
    }
    h.run_steps(2);
    say(&mut h, "Léa", "", "!discord");
    assert!(h.query_by_label("Rejoins-nous, Léa").is_some());
    assert!(h.query_by_label_contains("Bot:").is_some());
    say(&mut h, "Léa", "", "!sr pas une adresse");
    assert!(h.query_by_label_contains("il faut l'adresse d'une vidéo YouTube").is_some());
    // Lié : la réponse part dans la file d'envoi, rien n'est affiché ici.
    h.state_mut().chat.linked = vec![obs_chat::Channel { platform: Platform::Twitch, name: "moi".into() }];
    let chan = h.state().chat.linked[0].clone();
    assert!(h.state().chat.owns(Platform::Twitch, &chan.name));
    h.state_mut().chat.linked.clear();
    h.state_mut().bot.open = true;
    h.run_steps(3);
    for t in ["Minuteurs", "Points", "Musique", "Commandes"] {
        h.get_by_role_and_label(Role::Tab, &format!("Onglet {t}")).click();
        h.run_steps(3);
        if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
            let p = std::path::PathBuf::from(p).join(format!("bot_{t}.png"));
            h.render().expect("rendu wgpu").save(p).unwrap();
        }
    }
    h.get_by_label_contains("Ajouter une commande").click();
    h.run_steps(2);
    assert_eq!(h.state().bot.settings.commands.len(), 2);
}

/// De vraies fenêtres Windows : ouvertes au-dessus de la principale, une
/// boîte de dialogue bloque les autres, la croix les referme.
/// `OBS_RS_TEST_SHOT` : dossier des captures.
#[cfg(windows)]
#[test]
#[ignore = "ouvre de vraies fenêtres à l'écran"]
fn fenetres_reelles() {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use winit::platform::windows::EventLoopBuilderExtWindows;
    #[derive(Default)]
    struct Seen {
        windows: Vec<(String, isize)>,
        blocked: Vec<String>,
        after: Vec<String>,
        bot_closed: bool,
        modal_closed: bool,
        settings: bool,
        asked: bool,
        kept: bool,
        refused: bool,
    }
    struct Essai {
        app: App,
        start: Instant,
        step: u32,
        seen: Arc<Mutex<Seen>>,
    }
    fn disabled() -> Vec<String> {
        obs_platform::system::own_windows()
            .into_iter()
            .filter(|h| !obs_platform::system::window_enabled(*h))
            .map(obs_platform::system::window_text)
            .collect()
    }
    fn named(start: &str) -> Option<isize> {
        obs_platform::system::own_windows()
            .into_iter()
            .find(|h| obs_platform::system::window_text(*h).starts_with(start))
    }
    /// Fenêtres ouvertes, pour les captures.
    fn list(windows: &[(String, isize)]) {
        if let Some(dir) = std::env::var_os("OBS_RS_TEST_SHOT") {
            let list: Vec<String> = windows.iter().map(|(t, h)| format!("{h}\t{t}")).collect();
            std::fs::write(std::path::Path::new(&dir).join("fenetres.txt"), list.join("\n")).unwrap();
        }
    }
    impl eframe::App for Essai {
        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            let t = self.start.elapsed().as_secs_f32();
            let mut seen = self.seen.lock().unwrap();
            let app = &mut self.app;
            match self.step {
                0 if t > 1.5 => {
                    app.bot.open = true;
                    app.about = Some(crate::help::AboutTab::Authors);
                    app.open_properties("00000000-0000-4000-8000-0000000000c1");
                    self.step = 1;
                }
                1 if t > 4.5 => {
                    seen.windows = obs_platform::system::own_windows()
                        .into_iter()
                        .map(|h| (obs_platform::system::window_text(h), h))
                        .collect();
                    list(&seen.windows);
                    self.step = 2;
                }
                2 if t > 9.0 => {
                    app.rec_ui.error =
                        Some(("Essai de question".into(), "Une boîte de dialogue, comme celles d'OBS.".into()));
                    self.step = 3;
                }
                3 if t > 12.0 => {
                    seen.blocked = disabled();
                    let modal = obs_platform::system::own_windows()
                        .into_iter()
                        .find(|h| obs_platform::system::window_text(*h).starts_with("Essai de question"));
                    if let Some(h) = modal {
                        seen.windows.push((obs_platform::system::window_text(h), h));
                        list(&seen.windows);
                    }
                    self.step = 4;
                }
                4 if t > 16.0 => {
                    let find = |p: &str| {
                        seen.windows.iter().filter(|(t, _)| t.starts_with(p)).map(|(_, h)| *h).collect::<Vec<_>>()
                    };
                    obs_platform::close_windows(&find("Essai de question"));
                    self.step = 5;
                }
                5 if t > 17.5 => {
                    seen.modal_closed = app.rec_ui.error.is_none();
                    seen.after = disabled();
                    let bot: Vec<isize> =
                        seen.windows.iter().filter(|(t, _)| t == "Bot de chat").map(|(_, h)| *h).collect();
                    obs_platform::close_windows(&bot);
                    self.step = 6;
                }
                6 if t > 19.0 => {
                    seen.bot_closed = !app.bot.open;
                    // « Paramètres » : sa propre fenêtre, page de retour gardée.
                    app.page = crate::Page::Settings;
                    self.step = 7;
                }
                7 if t > 23.0 => {
                    seen.settings = app.settings_open && app.page == crate::Page::Editor;
                    if let Some(h) = named("Paramètres") {
                        seen.windows.push(("Paramètres".into(), h));
                        list(&seen.windows);
                    }
                    self.step = 8;
                }
                8 if t > 27.0 => {
                    // Une valeur changée, puis la croix : la question d'OBS.
                    if let Some(s) = app.settings.as_mut() {
                        s.general.now.snapping = !s.general.now.snapping;
                    }
                    obs_platform::close_windows(&named("Paramètres").into_iter().collect::<Vec<_>>());
                    self.step = 9;
                }
                9 if t > 30.0 => {
                    seen.asked = app.settings_ask;
                    if let Some(h) = named("Valider les modifications") {
                        seen.windows.push(("Valider les modifications".into(), h));
                        list(&seen.windows);
                        seen.kept = !obs_platform::system::window_enabled(named("Paramètres").unwrap_or(0));
                        obs_platform::close_windows(&[h]);
                    }
                    self.step = 10;
                }
                10 if t > 33.0 => {
                    // « Annuler » : la fenêtre reste, les réglages aussi.
                    seen.refused = app.settings_open && !app.settings_ask;
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    self.step = 11;
                }
                _ => {}
            }
            drop(seen);
            app.ui(ui, frame);
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
    }
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(prof.join("basic.ini"), "[General]\nName=Essai\n").unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s2 = seen.clone();
    let options = eframe::NativeOptions {
        viewport: crate::fenetre::builder("Essai des fenêtres").with_inner_size([1300.0, 820.0]),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: crate::wgpu_options(),
        event_loop_builder: Some(Box::new(|b| {
            b.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "obs-rs-essai",
        options,
        Box::new(move |cc| {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let RawWindowHandle::Win32(w) = cc.window_handle().unwrap().as_raw() {
                crate::fenetre::set_main(w.hwnd.get());
            }
            let mut app = App::build(&cc.egui_ctx, Some(dir), true);
            app.video = crate::video::Video::new(cc.wgpu_render_state.clone());
            Ok(Box::new(Essai { app, start: Instant::now(), step: 0, seen: s2 }))
        }),
    )
    .unwrap();
    let s = seen.lock().unwrap();
    let titles: Vec<&str> = s.windows.iter().map(|(t, _)| t.as_str()).collect();
    println!("fenêtres : {titles:?}\nbloquées : {:?}\naprès : {:?}", s.blocked, s.after);
    for t in ["Essai des fenêtres", "Bot de chat", "À propos", "Propriétés pour « Fond »"] {
        assert!(titles.contains(&t), "{t}");
        assert!(s.blocked.iter().any(|b| b == t), "{t} bloquée par la question");
    }
    assert!(titles.iter().any(|t| t.starts_with("Essai de question")));
    assert!(s.modal_closed && s.bot_closed, "la croix referme");
    assert!(s.after.is_empty(), "tout est débloqué : {:?}", s.after);
    assert!(s.settings, "« Paramètres » a sa fenêtre");
    assert!(s.asked && s.kept, "la croix demande avant de perdre des réglages");
    assert!(s.refused, "« Annuler » garde la fenêtre");
}

/// L'interface dans d'autres langues : seul dans son processus, la langue
/// vaut pour tout le programme. `OBS_RS_TEST_SHOT` : dossier des captures.
#[test]
#[ignore = "change la langue de tout le programme : à lancer seul"]
fn langues() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(prof.join("basic.ini"), "[General]\nName=Essai\n").unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    for tag in ["en-US", "de-DE", "ja-JP", "ar-SA", "he-IL"] {
        crate::langue::set(tag);
        let mut h = harness(&dir);
        if tag == "en-US" {
            assert!(h.query_all_by_label("Scenes").next().is_some());
            assert!(h.query_all_by_label("Scènes").next().is_none());
        }
        let shot = |h: &mut Harness<'static, App>, what: &str| {
            if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
                let p = std::path::PathBuf::from(p).join(format!("{tag}_{what}.png"));
                h.render().expect("rendu wgpu").save(p).unwrap();
            }
        };
        shot(&mut h, "fenetre");
        h.state_mut().page = crate::Page::Settings;
        h.run_steps(16);
        shot(&mut h, "parametres");
        h.state_mut().page = crate::Page::Editor;
        h.state_mut().bot.open = true;
        h.run_steps(6);
        shot(&mut h, "bot");
    }
    crate::langue::set("fr-FR");
}

/// Une vraie vidéo YouTube (Internet, volume à zéro) jouée par la page
/// « Musique » dans une source Navigateur : la page annonce sa durée, la
/// pause arrête l'image, « Passer » vide la page.
#[test]
#[ignore = "demande Internet et WebView2"]
fn musique_youtube_reelle() {
    use obs_platform::screen::Pixels;
    let dir = fixture();
    let mut h = harness(&dir);
    {
        let app = h.state_mut();
        app.video = Some(crate::video::Video::new(None).expect("GPU"));
        app.alerts_ui.server = Some(crate::overlay::Server::start(0, Default::default()).unwrap());
        app.bot.settings.music.volume = 0;
        app.music.add_source = true;
    }
    h.run_steps(3);
    let url = h.state().alerts_ui.server.as_ref().unwrap().url("musique");
    let doc = h.state().doc.as_ref().unwrap();
    let uuid = doc.coll.sources().into_iter().find(|s| s.settings.get_string("url") == url).unwrap().uuid.clone();
    let s = h.state().bot.settings.music.clone();
    h.state_mut().music.request(&s, "https://youtu.be/aqz-KE-bpKQ", "Vous", None).unwrap();
    let start = std::time::Instant::now();
    let wait = |h: &mut Harness<'static, App>, what: &str, ok: &dyn Fn(&Harness<'static, App>) -> bool| {
        while !ok(h) {
            assert!(start.elapsed().as_secs() < 60, "{what}");
            h.run_steps(1);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    wait(&mut h, "durée annoncée", &|h| h.state().music.current.as_ref().is_some_and(|c| c.secs > 600));
    println!("{:?}", h.state().music.current);
    let end = std::time::Instant::now();
    while end.elapsed().as_secs() < 6 {
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let f = h.state().video.as_ref().unwrap().browser_frame(&uuid).unwrap();
    let Pixels::Rgba8(px) = &f.pixels else { panic!() };
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        image::save_buffer(p, px, f.width, f.height, image::ColorType::Rgba8).unwrap();
    }
    h.state_mut().music.skip();
    h.run_steps(5);
    assert!(h.state().music.current.is_none());
}

/// Listes animées : la sélection glisse de A à C, une scène ajoutée entre
/// en fondu ; au repos tout est en place.
#[test]
fn listes_animees() {
    let dir = fixture();
    let mut h = harness_dt(&dir, 0.03);
    h.get_by_role_and_label(egui::accesskit::Role::ListItem, "C").click();
    h.step();
    h.step();
    h.step();
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.run_steps(12);
    assert_eq!(h.state().scene, "C");
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Animations réduites : rien ne bouge, la liste reste utilisable.
    crate::theme::set_reduced_motion(&h.ctx.clone(), true);
    h.get_by_role_and_label(egui::accesskit::Role::ListItem, "B").click();
    h.run_steps(2);
    assert_eq!(h.state().scene, "B");
    crate::theme::set_reduced_motion(&h.ctx.clone(), false);
}

/// Fichier > Convertir des enregistrements : un fichier ajouté, sa cible
/// proposée, puis la conversion réelle avec le FFmpeg d'OBS quand une vidéo
/// d'essai est fournie (`OBS_RS_REMUX_IN`).
#[test]
fn convertir_des_enregistrements() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1400.0, 900.0));
    h.run_steps(2);
    h.get_by_label("Fichier").click();
    h.run_steps(3);
    h.get_by_label_contains("Convertir des enregistrements").click();
    h.run_steps(4);
    assert!(h.state().remux.is_some());
    let video = std::env::var_os("OBS_RS_REMUX_IN").map(std::path::PathBuf::from);
    let input = match &video {
        Some(v) => {
            let p = dir.join("essai.mkv");
            std::fs::copy(v, &p).unwrap();
            p
        }
        None => {
            let p = dir.join("essai.mkv");
            std::fs::write(&p, b"x").unwrap();
            p
        }
    };
    h.state_mut().remux.as_mut().unwrap().drop_paths(std::slice::from_ref(&input));
    h.run_steps(3);
    let target = h.state().remux.as_ref().unwrap().queue[0].target.clone();
    assert!(target.ends_with("essai.mp4"), "{target}");
    assert!(h.query_by_label("Fichier cible 1").is_some());
    if video.is_none() {
        return;
    }
    h.get_by_label("Convertir").click();
    let t = std::time::Instant::now();
    while h.query_by_label("Conversion terminée").is_none() && t.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.run_steps(1);
    }
    assert!(h.query_by_label("L'enregistrement a été converti").is_some());
    assert!(std::fs::metadata(&target).unwrap().len() > 1000);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("OK").click();
    h.run_steps(3);
    h.get_by_label("Fermer").click();
    h.run_steps(3);
    assert!(h.state().remux.is_none());
}

/// Menus Fichier et Aide : enregistrements, dossiers, journal actuel dans
/// sa visionneuse, envoi du journal (faux service local) et « À propos ».
#[test]
fn menus_fichier_et_aide() {
    let dir = fixture();
    let base = dir.join("donnees-app");
    let logs = base.join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(
        logs.join("2026-12-01 10-00-00.txt"),
        "ancien journal
",
    )
    .unwrap();
    let journal: String = (0..200)
        .map(|i| {
            format!(
                "10:00:{:02}.{i:03}: ligne {i} du journal
",
                i % 60
            )
        })
        .collect();
    std::fs::write(
        logs.join("2026-12-04 21-15-02.txt"),
        format!(
            "{journal}fin du journal
"
        ),
    )
    .unwrap();
    let mut h = harness(&dir);
    h.state_mut().journal = Some(crate::journal::Journal {
        base: base.clone(),
        current: Some("2026-12-04 21-15-02.txt".into()),
        last: Some("2026-12-01 10-00-00.txt".into()),
    });
    h.set_size(egui::vec2(1400.0, 900.0));
    h.run_steps(2);

    // Fichier : pas de profil, donc pas de dossier d'enregistrement.
    h.get_by_label("Fichier").click();
    h.run_steps(3);
    assert!(
        egui_kittest::kittest::NodeT::accesskit_node(&h.get_by_label_contains("Afficher les enregistrements"))
            .is_disabled()
    );
    assert!(h.query_by_label_contains("Afficher le dossier des paramètres").is_some());
    h.get_by_role_and_label(
        egui::accesskit::Role::Button,
        &format!("{}  Paramètres", egui_phosphor::regular::GEAR_SIX),
    )
    .click();
    h.run_steps(3);
    assert!(h.state().page == crate::Page::Settings);
    h.state_mut().page = crate::Page::Editor;
    h.run_steps(2);

    // Aide > Fichiers journaux > Voir le journal actuel.
    h.get_by_label("Aide").click();
    h.run_steps(3);
    for l in
        ["Portail d'aide", "Consulter le site Web", "Rejoindre le serveur Discord", "Rapports d'erreurs", "À propos"]
    {
        assert!(h.query_by_label_contains(l).is_some(), "{l}");
    }
    h.get_by_label_contains("Fichiers journaux").hover();
    h.run_steps(3);
    for l in [
        "Afficher les fichiers de log",
        "Mettre en ligne le fichier journal actuel",
        "Envoyer le fichier journal précédent",
    ] {
        assert!(h.query_by_label(l).is_some(), "{l}");
    }
    h.get_by_label("Voir le journal actuel").click();
    h.run_steps(4);
    let v = h.state().log_view.as_ref().expect("visionneuse ouverte");
    assert_eq!(v.path.file_name().unwrap(), "2026-12-04 21-15-02.txt");
    // Collée en bas : la fin du journal est visible.
    assert!(h.query_by_label("fin du journal").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT_LOG") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Fermer").click();
    h.run_steps(2);
    assert!(h.state().log_view.is_none());

    // Aide > Fichiers journaux > Envoyer le fichier journal précédent.
    h.get_by_label("Aide").click();
    h.run_steps(3);
    h.get_by_label_contains("Fichiers journaux").hover();
    h.run_steps(3);
    h.get_by_label("Envoyer le fichier journal précédent").click();
    h.run_steps(3);
    let (url, server) = crate::journal::fake_server();
    h.state_mut().log_upload.as_mut().expect("fenêtre d'envoi").set_endpoint(&url);
    assert!(h.query_by_label("politique de confidentialité").is_some());
    h.get_by_label("Téléverser").click();
    h.run_steps(2);
    let body = server.join().unwrap();
    assert!(body.contains("(Complete Log)") && body.contains("ancien journal"));
    for _ in 0..50 {
        h.run_steps(1);
        if h.state().log_upload.as_ref().and_then(|d| d.page_url()).is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.run_steps(2);
    assert_eq!(h.state().log_upload.as_ref().and_then(|d| d.page_url()), Some("https://obsproject.com/logs/abc123"));
    assert!(h.query_by_label("Analyser le fichier journal").is_none());
    assert!(h.query_by_label_contains("Analyser le fichier journal").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT_UPLOAD") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Fermer").click();
    h.run_steps(2);
    assert!(h.state().log_upload.is_none());

    // Aide > À propos : auteurs puis licence.
    h.get_by_label("Aide").click();
    h.run_steps(3);
    h.get_by_label_contains("À propos").click();
    h.run_steps(4);
    assert!(h.query_by_label("Original Author: Lain Bailey").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT_ABOUT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label_contains("Licence").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("GNU GENERAL PUBLIC LICENSE").is_some());
}

/// Fichiers manquants : la fenêtre s'ouvre au chargement, un nouveau
/// chemin saisi est « Trouvé », « Appliquer » l'écrit dans la collection
/// (annulable) ; le menu de la collection revérifie ensuite.
#[test]
fn fichiers_manquants() {
    let dir = fixture();
    let file = dir.join("basic/scenes/Essai.json");
    let json = std::fs::read_to_string(&file).unwrap().replace(
        r#""versioned_id": "text_gdiplus_v3", "settings": {}"#,
        r#""versioned_id": "text_gdiplus_v3", "settings": {"read_from_file": true, "file": "C:/parti/titre.txt"}, "filters": [{"name": "Masque", "id": "mask_filter", "versioned_id": "mask_filter_v2", "settings": {"image_path": "C:/parti/masque.png"}}]"#,
    );
    std::fs::write(&file, json).unwrap();
    let real = dir.join("titre.txt");
    std::fs::write(&real, "Bonjour").unwrap();
    let real = real.to_string_lossy().replace('\\', "/");
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1400.0, 900.0));
    h.run_steps(3);
    assert_eq!(h.state().missing.as_ref().map(|d| d.rows.len()), Some(2));
    assert!(h.query_by_label("Certains fichiers sont manquants depuis votre dernière utilisation d'OBS.").is_some());
    assert!(h.query_by_label("0 sur 2 trouvé(s)").is_some());
    assert_eq!(h.query_all_by_label("Manquant").count(), 2);

    let new_file = || {
        egui_kittest::kittest::By::new()
            .role(egui::accesskit::Role::TextInput)
            .predicate(|n| n.placeholder() == Some("Sélectionner un fichier..."))
    };
    h.get_all(new_file()).next().unwrap().focus();
    h.run_steps(1);
    h.get_all(new_file()).next().unwrap().type_text(&real);
    h.run_steps(2);
    let d = h.state().missing.as_ref().unwrap();
    assert_eq!((d.rows[0].new_path.as_str(), d.rows[0].state), (real.as_str(), crate::missing::State::Found));
    assert!(h.query_by_label("Trouvé").is_some());
    assert!(h.query_by_label("1 sur 2 trouvé(s)").is_some());
    h.get_by_label("Effacer : Masque").click();
    h.run_steps(2);
    assert!(h.query_by_label("Effacé").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    assert!(h.state().missing.is_none());
    let c = saved(&mut h, &dir);
    let titre = c.data.get_array("sources").unwrap().iter().find(|s| s.get_string("name") == "Titre").cloned().unwrap();
    assert_eq!(titre.get_obj("settings").unwrap().get_string("file"), real);
    let masque = titre.get_array("filters").unwrap().get(0).cloned().unwrap();
    assert_eq!(masque.get_obj("settings").unwrap().get_string("image_path"), "");
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), Some("Fichiers manquants"));

    // Plus rien ne manque : le menu le dit.
    h.get_by_label("Collection de scènes").click();
    h.run_steps(3);
    h.get_by_label_contains("Vérifier les fichiers manquants").click();
    h.run_steps(3);
    assert!(h.query_by_label("Aucun fichier ne semble manquer.").is_some());
    h.get_by_label("OK").click();
    h.run_steps(2);
    assert!(h.state().missing.is_none());
}

/// Importateur : première ouverture, recherche automatique acceptée, la
/// collection Streamlabs trouvée (non cochée) est cochée puis importée.
#[test]
fn importateur_de_collections() {
    let dir = fixture();
    let sl = dir.join("autres/roaming/slobs-client/SceneCollections");
    std::fs::create_dir_all(&sl).unwrap();
    std::fs::write(sl.join("manifest.json"), r#"{"collections": [{"id": "abc", "name": "Soirée SL"}]}"#).unwrap();
    std::fs::write(
        sl.join("abc.json"),
        r#"{"nodeType": "RootNode", "sources": {"items": []},
            "scenes": {"items": [{"id": "s", "name": "Jeu", "settings": {}, "sceneItems": {"items": []}}]},
            "transitions": {"transitions": []}}"#,
    )
    .unwrap();
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1400.0, 900.0));
    h.run_steps(2);
    h.get_by_label("Collection de scènes").click();
    h.run_steps(3);
    h.get_by_label("Importer...").click();
    h.run_steps(3);
    assert!(h.query_by_label("Recherche automatique de collections de scènes").is_some());
    h.get_by_label("Oui").click();
    h.run_steps(3);
    let ini = std::fs::read_to_string(dir.join("user.ini")).unwrap();
    assert!(ini.contains("AutomaticCollectionSearch=true") && ini.contains("AutoSearchPrompt=true"), "{ini}");
    assert!(h.query_by_label("Streamlabs").is_some());
    assert!(h.query_all_by_value("Soirée SL").next().is_some());
    h.get_by_label("Importer : abc.json").click();
    h.run_steps(2);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Importer").click();
    h.run_steps(3);
    // Nom de fichier sûr (`GetFileSafeName`) : on prend le nouveau fichier.
    let out = std::fs::read_dir(dir.join("basic/scenes"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "json") && !p.ends_with("Essai.json"))
        .expect("collection importée");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(v["name"], "Soirée SL");
    assert_eq!(v["current_scene"], "Jeu");
    assert_eq!(v["sources"][0]["id"], "scene");
}

/// Barre d'outils Sources : sans source, puis texte (champ, couleur) et
/// couleur ; chaque changement est une étape « Changement de propriété ».
#[test]
fn barre_d_outils_sources() {
    use egui::accesskit::Role;
    let dir = fixture();
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1400.0, 900.0));
    h.run_steps(2);
    assert!(h.query_by_label("Aucune source sélectionnée").is_some());
    h.get_by_role_and_label(Role::ListItem, "Titre").click();
    h.run_steps(3);
    assert!(h.query_by_label("Sélectionner la police").is_some());
    h.get_by_label("Texte de la source").focus();
    h.run_steps(1);
    h.get_by_label("Texte de la source").type_text("Salut");
    h.run_steps(3);
    let titre = |h: &mut Harness<'static, App>| {
        let c = saved(h, &dir);
        c.data.get_array("sources").unwrap().iter().find(|s| s.get_string("name") == "Titre").cloned().unwrap()
    };
    assert_eq!(titre(&mut h).get_obj("settings").unwrap().get_string("text"), "Salut");
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), Some("Changement de propriété sur « Titre »"));
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Couleur du texte : code tapé puis OK.
    h.get_by_label("Sélectionner une couleur").click();
    h.run_steps(3);
    h.get_by_label("Code de la couleur").focus();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_label("Code de la couleur").type_text("#ff0000");
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(3);
    let color = titre(&mut h).get_obj("settings").unwrap().get_int("color") as u32;
    assert_eq!(color & 0x00ff_ffff, 0x0000_00ff, "{color:08x}");
    // Source Couleur : aperçu et bouton.
    h.get_by_role_and_label(Role::ListItem, "Fond").click();
    h.run_steps(3);
    assert!(h.query_by_label("Sélectionner une couleur").is_some());
    assert!(h.query_by_label("Texte de la source").is_none());
}

/// Fenêtre Filtres d'OBS sur une source vidéo : ajouter (nom demandé),
/// régler, monter, masquer, renommer, supprimer, copier puis coller sur une
/// autre source ; tout est écrit dans la collection, chaque fois avec son
/// étape d'annulation.
#[test]
fn fenetre_filtres() {
    use egui::accesskit::Role;
    use egui_phosphor::regular as ic;
    let dir = fixture();
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1400.0, 900.0));
    h.run_steps(2);
    h.get_by_role_and_label(Role::ListItem, "Fond").click();
    h.run_steps(3);
    h.get_by_label(&format!("{}  Filtres", ic::FUNNEL)).click();
    h.run_steps(4);
    assert!(h.query_by_label("Filtres pour « Fond »").is_some());
    assert!(h.query_by_label("Filtres d'effets").is_some());
    assert!(h.query_by_label("Filtres audio/vidéo").is_none(), "couleur : ni audio ni vidéo asynchrone");
    let fond = |h: &mut Harness<'static, App>| {
        let c = saved(h, &dir);
        c.data.get_array("sources").unwrap().iter().find(|s| s.get_string("name") == "Fond").cloned().unwrap()
    };
    let names = |d: &obs_data::Data| -> Vec<String> {
        d.get_array("filters").map(|a| a.iter().map(|f| f.get_string("name").to_owned()).collect()).unwrap_or_default()
    };
    let label = |h: &Harness<'static, App>| h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned);

    // Ajouter > Rogner / Encadrer, nom proposé gardé.
    let add = |h: &mut Harness<'static, App>, what: &str| {
        h.get_by_label("Ajouter").click();
        h.run_steps(3);
        h.get_by_label(what).click();
        h.run_steps(3);
        assert!(h.query_by_label("Veuillez préciser le nom du filtre").is_some());
        h.get_by_label("OK").click();
        h.run_steps(4);
    };
    add(&mut h, "Rogner / Encadrer");
    let f = fond(&mut h);
    let crop = f.get_array("filters").unwrap().iter().next().cloned().unwrap();
    assert_eq!(crop.get_string("name"), "Rogner / Encadrer");
    assert_eq!((crop.get_string("id"), crop.get_string("versioned_id")), ("crop_filter", "crop_filter"));
    assert!(crop.get_bool("enabled"));
    assert_eq!(label(&h).as_deref(), Some("Ajouter « Rogner / Encadrer »"));

    // Ses propriétés : « Relatif » décoché, X et Y à la place de gauche/haut.
    assert!(h.query_all_by_label("À gauche").next().is_some());
    h.get_by_label("Relatif").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(egui::accesskit::Role::SpinButton, "X").is_some());
    assert!(h.query_by_role_and_label(egui::accesskit::Role::SpinButton, "Largeur").is_some());
    let f = fond(&mut h);
    assert!(!f.get_array("filters").unwrap().iter().next().unwrap().get_obj("settings").unwrap().get_bool("relative"));
    assert_eq!(label(&h).as_deref(), Some("les modifications du filtre pour « Rogner / Encadrer »"));

    // Un deuxième, monté au-dessus du premier.
    add(&mut h, "Accentuer");
    h.get_by_label("Déplacer vers le haut").click();
    h.run_steps(3);
    assert_eq!(names(&fond(&mut h)), vec!["Accentuer", "Rogner / Encadrer"]);
    assert_eq!(label(&h).as_deref(), Some("Monter « Accentuer » d'un cran dans « Fond »"));

    // Masquer avec l'œil.
    h.get_by_label("Visible : Rogner / Encadrer").click();
    h.run_steps(3);
    let f = fond(&mut h);
    assert!(!f.get_array("filters").unwrap().iter().nth(1).unwrap().get_bool("enabled"));
    assert_eq!(label(&h).as_deref(), Some("Masquer « Rogner / Encadrer » dans « Fond »"));
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }

    // Renommer depuis le clic droit.
    // La liste des sources montre aussi les filtres : la ligne de la fenêtre
    // est la plus haute.
    fn row<'a>(h: &'a Harness<'static, App>, name: &'a str) -> egui_kittest::Node<'a> {
        h.get_all_by_role_and_label(Role::ListItem, name)
            .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
            .unwrap()
    }
    row(&h, "Rogner / Encadrer").click_secondary();
    h.run_steps(3);
    h.get_by_label(&format!("{}  Renommer F2", ic::PENCIL_SIMPLE)).click();
    h.run_steps(3);
    // Le champ a le focus, son texte est sélectionné : la saisie le remplace.
    h.event(egui::Event::Text("Recadrage".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(names(&fond(&mut h)), vec!["Accentuer", "Recadrage"]);
    assert_eq!(label(&h).as_deref(), Some("Renommer « Recadrage »"));

    // Supprimer « Accentuer » (confirmation d'OBS).
    row(&h, "Accentuer").click();
    h.run_steps(2);
    h.get_by_label("Supprimer").click();
    h.run_steps(3);
    assert!(h.query_by_label("Êtes-vous sûr de vouloir supprimer « Accentuer » ?").is_some());
    h.get_by_label("Oui").click();
    h.run_steps(3);
    assert_eq!(names(&fond(&mut h)), vec!["Recadrage"]);
    assert_eq!(label(&h).as_deref(), Some("Supprimer « Accentuer »"));

    // Copier, fermer, puis coller dans les filtres de « Titre ».
    row(&h, "Recadrage").click_secondary();
    h.run_steps(3);
    h.get_by_label(&format!("{}  Copier", ic::COPY_SIMPLE)).click();
    h.run_steps(2);
    h.get_by_label("Fermer").click();
    h.run_steps(3);
    assert!(h.query_by_label("Filtres pour « Fond »").is_none());
    h.state_mut().open_filters("00000000-0000-4000-8000-0000000000c2");
    h.run_steps(4);
    let title = h.get_by_label("Filtres d'effets").rect();
    let at = egui::pos2(title.center().x, title.bottom() + 60.0);
    h.hover_at(at);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_steps(3);
    h.get_by_label(&format!("{}  Coller", ic::CLIPBOARD_TEXT)).click();
    h.run_steps(3);
    let c = saved(&mut h, &dir);
    let titre = c.data.get_array("sources").unwrap().iter().find(|s| s.get_string("name") == "Titre").cloned().unwrap();
    let pasted = titre.get_array("filters").unwrap().iter().next().cloned().unwrap();
    assert_eq!(pasted.get_string("name"), "Recadrage");
    assert!(!pasted.get_bool("enabled"), "l'état du modèle suit");
    assert!(!pasted.get_obj("settings").unwrap().get_bool("relative"));
    assert_eq!(label(&h).as_deref(), Some("Copier le filtre de « Recadrage » vers « Titre »"));
    // Annuler retire le filtre collé.
    h.state_mut().doc.as_mut().unwrap().undo();
    let c = saved(&mut h, &dir);
    let titre = c.data.get_array("sources").unwrap().iter().find(|s| s.get_string("name") == "Titre").cloned().unwrap();
    assert!(titre.get_array("filters").is_none_or(|a| a.is_empty()));

    // Filtres d'une scène : même fenêtre, liste d'effets seule.
    h.state_mut().open_filters("00000000-0000-4000-8000-00000000000a");
    h.run_steps(4);
    assert!(h.query_by_label("Filtres pour « A »").is_some());
    h.get_all_by_label("Ajouter").last().unwrap().click();
    h.run_steps(3);
    h.get_by_label("Incrustation par chrominance (Chroma Key)").click();
    h.run_steps(3);
    h.get_by_label("OK").click();
    h.run_steps(4);
    let c = saved(&mut h, &dir);
    let a = c.data.get_array("sources").unwrap().iter().find(|s| s.get_string("name") == "A").cloned().unwrap();
    let f = a.get_array("filters").unwrap().iter().next().cloned().unwrap();
    assert_eq!(f.get_string("versioned_id"), "chroma_key_filter_v2");
    // Couleur-clé cachée tant que le type n'est pas « Couleur personnalisée ».
    assert!(h.query_all_by_label("Similitude (1-1000)").next().is_some() && h.query_by_label("Couleur-clé").is_none());
}

#[test]
fn parametres_sortie_appliques() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(prof.join("basic.ini"), "[General]\nName=Essai\n[Video]\nBaseCX=1920\nBaseCY=1080\n").unwrap();
    std::fs::write(prof.join("streamEncoder.json"), r#"{"bitrate":8000,"preset":"p5"}"#).unwrap();
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    std::fs::write(
        dir.join("logs/2026-12-05 10-00-00.txt"),
        "10:00:00.000: Available Encoders:\n10:00:00.000:   Video Encoders:\n\
         10:00:00.000: \t- obs_nvenc_h264_tex (NVIDIA NVENC H.264)\n10:00:00.000: \t- obs_x264 (x264)\n\
         10:00:00.000:   Audio Encoders:\n10:00:00.000: \t- ffmpeg_aac (FFmpeg AAC)\n\
         10:00:00.000: \t- ffmpeg_opus (FFmpeg Opus)\n10:00:01.000: ---\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.set_size(egui::vec2(1500.0, 1300.0));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Sortie").click();
    h.run_steps(3);
    // NVENC présent dans le journal : l'encodeur par défaut d'OBS.
    {
        let o = &h.state().settings.as_ref().unwrap().output;
        assert!(o.encoders.from_log);
        assert_eq!(o.now.simple.stream_enc, "nvenc");
        assert_eq!(o.now.simple.nvenc_preset, "p5");
    }
    // Sans perte : confirmation, refusée.
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Qualité d'enregistrement").click();
    h.run_steps(3);
    h.get_by_label("Qualité sans perte, énorme taille de fichier").click();
    h.run_steps(3);
    h.get_by_label("Non").click();
    h.run_steps(3);
    assert_eq!(h.state().settings.as_ref().unwrap().output.now.simple.quality, "Stream");
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Qualité d'enregistrement").click();
    h.run_steps(3);
    h.get_by_label("Haute qualité, taille de fichier moyenne").click();
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Mode avancé : NVENC pour la diffusion, nom de la piste 1.
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Mode de Sortie").click();
    h.run_steps(3);
    h.query_all_by_label("Avancé").last().expect("Avancé").click();
    h.run_steps(3);
    // Propriétés du x264 enregistré : le débit du fichier du profil.
    assert_eq!(h.state().settings.as_ref().unwrap().output.stream_props.data.get_int("bitrate"), 8000);
    assert!(h.query_by_role_and_label(egui::accesskit::Role::SpinButton, "Débit").is_some());
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Encodeur vidéo").click();
    h.run_steps(3);
    h.get_by_label("NVIDIA NVENC H.264").click();
    h.run_steps(3);
    // Propriétés de NVENC : QP constant, le débit laisse place au QP.
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Contrôle du débit").click();
    h.run_steps(3);
    h.get_by_label("QP Constant").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(egui::accesskit::Role::SpinButton, "Débit").is_none());
    assert!(h.query_by_role_and_label(egui::accesskit::Role::SpinButton, "QP Constant").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_role_and_label(egui::accesskit::Role::Tab, "Audio").click();
    h.run_steps(3);
    h.get_by_label("Nom de la piste 1").click();
    h.run_steps(2);
    h.get_by_label("Nom de la piste 1").type_text("Micro");
    h.run_steps(3);
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let c = obs_config::Config::open(prof.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(c.get_string("Output", "Mode"), Some("Advanced"));
    assert_eq!(c.get_string("AdvOut", "Encoder"), Some("obs_nvenc_h264_tex"));
    assert_eq!(c.get_string("AdvOut", "Track1Name"), Some("Micro"));
    assert_eq!(c.get_string("SimpleOutput", "RecQuality"), Some("Small"));
    assert_eq!(c.get_int("SimpleOutput", "RecTracks"), 1);
    // Valeurs non touchées : pas écrites.
    assert!(c.get_string("SimpleOutput", "VBitrate").is_none());
    // Nouvel encodeur : ses réglages repartent de zéro, seul le contrôle
    // du débit choisi est enregistré.
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(prof.join("streamEncoder.json")).unwrap()).unwrap();
    assert_eq!(json, serde_json::json!({ "rate_control": "CQP" }));
}

/// FFmpeg de test : deux formats et quatre encodeurs, comme la sonde les rend.
fn ff_fixture() -> &'static obs_platform::ffmpeg::FfInfo {
    use obs_platform::ffmpeg::{FfCodec, FfFormat, FfInfo};
    let c = |name: &str, long: &str, id: i32, video: bool| FfCodec {
        name: name.into(),
        long_name: Some(long.into()),
        id,
        video,
    };
    let encoders = vec![
        c("libx264", "libx264 H.264 / AVC", 27, true),
        c("aac", "AAC (Advanced Audio Coding)", 86018, false),
        c("libvorbis", "libvorbis", 86021, false),
        c("pcm_s16le", "PCM signed 16-bit little-endian", 65536, false),
    ];
    let mkv = FfFormat {
        name: "matroska".into(),
        long_name: Some("Matroska".into()),
        mime_type: Some("video/x-matroska".into()),
        extensions: Some("mkv".into()),
        audio_codec: 86021,
        video_codec: 27,
        compatible: vec![0, 1, 2, 3],
        default_audio: Some(encoders[2].clone()),
        default_video: Some(encoders[0].clone()),
    };
    let wav = FfFormat {
        name: "wav".into(),
        long_name: Some("WAV / WAVE (Waveform Audio)".into()),
        mime_type: None,
        extensions: Some("wav".into()),
        audio_codec: 65536,
        video_codec: 0,
        compatible: vec![3],
        default_audio: Some(encoders[3].clone()),
        default_video: None,
    };
    Box::leak(Box::new(FfInfo { formats: vec![wav, mkv], encoders }))
}

#[test]
fn sortie_ffmpeg_et_video_multipiste() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]\nName=Essai\n[Video]\nBaseCX=1920\nBaseCY=1080\n[Output]\nMode=Advanced\n\
         [AdvOut]\nRecType=FFmpeg\nFFFormat=inconnu\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.set_size(egui::vec2(1500.0, 1500.0));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Sortie").click();
    h.run_steps(3);
    {
        let o = &mut h.state_mut().settings.as_mut().unwrap().output;
        o.ff_info = Some(ff_fixture());
        o.adopt_ff();
        // Format inconnu : « Format par défaut », comme `SelectFormat`.
        assert!(o.now.ff.format.is_empty());
    }
    h.get_by_role_and_label(egui::accesskit::Role::Tab, "Enregistrement").click();
    h.run_steps(3);
    assert!(h.query_by_label("Codec audio/vidéo deviné à partir du chemin d'accès ou de l'URL").is_some());
    // Matroska : encodeurs par défaut du format.
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Format de conteneur").click();
    h.run_steps(3);
    h.get_by_label("matroska").click();
    h.run_steps(3);
    {
        let ff = &h.state().settings.as_ref().unwrap().output.now.ff;
        assert_eq!((ff.vencoder.as_str(), ff.vencoder_id), ("libx264", 27));
        assert_eq!((ff.aencoder.as_str(), ff.aencoder_id), ("libvorbis", 86021));
    }
    assert!(h.query_by_label("Matroska").is_some());
    // Vidéo désactivée : ses réglages sont grisés.
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Encodeur vidéo FFmpeg").click();
    h.run_steps(3);
    h.get_by_label("Désactiver l'encodeur").click();
    h.run_steps(3);
    let spin = h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Débit vidéo");
    assert!(egui_kittest::kittest::NodeT::accesskit_node(&spin).is_disabled());
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Encodeur audio FFmpeg").click();
    h.run_steps(3);
    h.get_by_label("aac - AAC (Advanced Audio Coding)").click();
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }

    // Vidéo multipiste cochée sur la page Stream : l'encodeur du stream
    // passe sous son contrôle.
    {
        let s = h.state_mut().settings.as_mut().unwrap();
        s.stream.now.kind = crate::settings_stream::Kind::Custom;
        s.stream.now.custom_server = "rtmp://exemple.invalid/live".into();
        s.stream.now.multitrack = true;
    }
    // La notice s'affiche au-dessus des onglets et les décale.
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Tab, "Streaming").click();
    h.run_steps(3);
    assert!(h.query_by_label("Personnalisé... Vidéo multipiste contrôle certains de vos paramètres de flux").is_some());
    // L'enregistrement reprend l'encodeur vidéo du stream : il reste actif ;
    // l'encodeur audio, propre à l'enregistrement, est grisé.
    let disabled = |h: &Harness<'static, App>, name: &str| {
        let n = h.get_by_role_and_label(egui::accesskit::Role::ComboBox, name);
        egui_kittest::kittest::NodeT::accesskit_node(&n).is_disabled()
    };
    assert!(!disabled(&h, "Encodeur vidéo"));
    assert!(disabled(&h, "Encodeur audio"));
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    {
        let s = h.state_mut().settings.as_mut().unwrap();
        s.stream.now = s.stream.original.clone();
    }
    h.run_steps(2);

    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let c = obs_config::Config::open(prof.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(c.get_string("AdvOut", "FFFormat"), Some("matroska"));
    assert_eq!(c.get_string("AdvOut", "FFFormatMimeType"), Some("video/x-matroska"));
    assert_eq!(c.get_string("AdvOut", "FFExtension"), Some("mkv"));
    assert_eq!(c.get_int("AdvOut", "FFVEncoderId"), 0);
    assert_eq!(c.get_string("AdvOut", "FFVEncoder"), Some(""));
    assert_eq!(c.get_int("AdvOut", "FFAEncoderId"), 86018);
    assert_eq!(c.get_string("AdvOut", "FFAEncoder"), Some("aac"));
}

/// Page Avancé : priorité, retard du stream, format du nom (caractères
/// interdits retirés), focus des raccourcis ; « Appliquer » écrit
/// global.ini (priorité et accélération toujours), user.ini et basic.ini
/// comme `SaveAdvancedSettings`, et le fil des raccourcis suit le focus.
#[test]
fn parametres_avances_appliques() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(prof.join("basic.ini"), "[General]\nName=Essai\n[Video]\nBaseCX=1920\nBaseCY=1080\n").unwrap();
    std::fs::write(dir.join("global.ini"), "[General]\nProcessPriority=High\n[Audio]\nDisableAudioDucking=false\n")
        .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.set_size(egui::vec2(1500.0, 2600.0));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Avancé").click();
    h.run_steps(3);
    {
        let a = &h.state().settings.as_ref().unwrap().advanced;
        assert_eq!(a.now.priority, "High");
        assert!(!a.now.ducking_off);
    }
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Priorité du processus").click();
    h.run_steps(3);
    h.get_by_label("Basse").click();
    h.run_steps(3);
    // Retard du stream : la durée n'est active qu'avec la case.
    let disabled = |h: &egui_kittest::Harness<'_, crate::App>| {
        egui_kittest::kittest::NodeT::accesskit_node(
            &h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Durée"),
        )
        .is_disabled()
    };
    assert!(disabled(&h));
    h.query_all_by_label("Activer").next().expect("case du retard").click();
    h.run_steps(3);
    assert!(!disabled(&h));
    assert!(h.query_by_label_contains("Utilisation estimée de la mémoire : ").is_some());
    let f = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Format du nom de fichier");
    f.focus();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Format du nom de fichier").type_text(" a:b?");
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Comportement selon le focus").click();
    h.run_steps(3);
    h.get_by_label("Désactiver les raccourcis clavier lorsque la fenêtre principale est au premier plan").click();
    h.run_steps(3);
    // Format de couleur hors NV12 : avertissement d'OBS.
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Format de couleur").click();
    h.run_steps(3);
    h.get_by_label("I444 (8-bit, 4:4:4, 3 niveaux)").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("principalement destinés à l'enregistrement").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Appliquer").click();
    h.run_steps(4);

    let app = obs_config::Config::open(dir.join("global.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(app.get_string("General", "ProcessPriority"), Some("Idle"));
    assert!(app.get_bool("General", "BrowserHWAccel"));
    assert!(!app.get_bool("Audio", "DisableAudioDucking"));
    assert!(!app.has_user_value("Video", "Renderer"));
    let user = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(user.get_string("General", "HotkeyFocusType"), Some("DisableHotkeysInFocus"));
    assert!(!user.has_user_value("General", "ConfirmOnExit"));
    let c = obs_config::Config::open(prof.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert!(c.get_bool("Output", "DelayEnable"));
    assert!(!c.has_user_value("Output", "DelaySec"));
    assert_eq!(c.get_string("Output", "FilenameFormatting"), Some("%CCYY-%MM-%DD %hh-%mm-%ss ab"));
    assert_eq!(c.get_string("Video", "ColorFormat"), Some("I444"));
    assert!(!c.has_user_value("Video", "ColorSpace"));
    assert_eq!(h.state().hotkey_focus, "DisableHotkeysInFocus");

    // Page Audio : groupe « Avancé » d'OBS (écoute, atténuation, tampon).
    h.get_by_label("Audio").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(egui::accesskit::Role::ComboBox, "Périphérique de Monitoring audio").is_some());
    assert!(h.query_by_label_contains("Désactiver l'atténuation audio de Windows").is_some());
    assert!(h.query_by_label_contains("Mode de mise en mémoire tampon audio faible").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT_AUDIO") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
}

/// Page Général : réglages d'OBS (statistiques, sorties, zone de
/// notification, multiview) ; cases dépendantes grisées comme dans OBS ;
/// « Appliquer » écrit basic.ini et user.ini.
#[test]
fn parametres_generaux_pour_obs() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(prof.join("basic.ini"), "[General]\nName=Essai\n[Video]\nBaseCX=1920\nBaseCY=1080\n").unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.set_size(egui::vec2(1500.0, 2600.0));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Général").click();
    h.run_steps(3);
    let disabled = |h: &egui_kittest::Harness<'_, crate::App>, name: &str| {
        egui_kittest::kittest::NodeT::accesskit_node(&h.get_by_label(name)).is_disabled()
    };
    // Pas de tampon de relecture : la case de relecture est grisée.
    assert!(disabled(&h, "Démarrer automatiquement le tampon de relecture lors d'un stream"));
    assert!(disabled(&h, "Continuer à enregistrer lorsque le stream s’arrête"));
    h.get_by_label("Enregistrer automatiquement lors d'un stream").click();
    h.run_steps(3);
    assert!(!disabled(&h, "Continuer à enregistrer lorsque le stream s’arrête"));
    h.get_by_label("Ouvrir la boîte de dialogue des statistiques au démarrage").click();
    h.get_by_label("Cacher le curseur sur les projecteurs").click();
    h.run_steps(3);
    // Zone de notification désactivée : ses options se grisent.
    assert!(!disabled(&h, "Réduire dans la zone de notification dès le démarrage"));
    h.query_all_by_label("Activer").last().expect("case de la zone de notification").click();
    h.run_steps(3);
    assert!(disabled(&h, "Réduire dans la zone de notification dès le démarrage"));
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Disposition du multiview").click();
    h.run_steps(3);
    h.get_by_label("Scènes seulement (9 Scènes)").click();
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Appliquer").click();
    h.run_steps(4);
    let c = obs_config::Config::open(prof.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert!(c.get_bool("General", "OpenStatsOnStartup"));
    let u = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert!(u.get_bool("BasicWindow", "RecordWhenStreaming"));
    assert!(u.get_bool("BasicWindow", "HideProjectorCursor"));
    assert_eq!(u.get_int("BasicWindow", "MultiviewLayout"), 7);
    assert!(!u.get_bool("BasicWindow", "WarnBeforeStartingStream"));
    assert!(!u.get_bool("BasicWindow", "SysTrayEnabled"));
    assert!(
        !dir.join("global.ini").exists() || {
            let a = obs_config::Config::open(dir.join("global.ini"), obs_config::OpenType::Existing).unwrap();
            !a.has_user_value("General", "UpdateBranch")
        }
    );
}

/// `LogScenes` : la collection chargée est décrite dans le journal comme
/// dans celui d'OBS.
#[test]
fn scenes_decrites_dans_le_journal() {
    let dir = fixture();
    let h = harness(&dir);
    let lines = h.state().loaded.as_ref().unwrap().log_scenes();
    assert_eq!(
        lines,
        [
            "------------------------------------------------",
            "Loaded scenes:",
            "- scene 'A':",
            "    - source: 'Fond' (color_source)",
            "    - source: 'Titre' (text_gdiplus)",
            "- scene 'B':",
            "- scene 'C':",
            "------------------------------------------------",
        ]
    );
}

/// Aide > Rechercher des mises à jour, contre un faux service de releases :
/// version proposée, téléchargement vérifié, programme remplacé ; puis
/// « Vérifier l'intégrité du fichier » sur le programme intact et
/// « Nouveautés » de la version.
#[test]
fn mise_a_jour_du_programme() {
    use sha2::Digest;
    let dir = fixture();
    let content = b"nouveau programme".to_vec();
    let sha: String = sha2::Sha256::digest(&content).iter().map(|b| format!("{b:02x}")).collect();
    let json = format!("[{}]", crate::updates::tests::release_json("rust-v9.0.0", "URL", &sha, false));
    // Le service donne l'adresse du programme, qui dépend de son port.
    let base = crate::updates::tests::serve_with(
        |base| {
            vec![
                ("/releases".to_owned(), json.replace("URL", &format!("{base}/obs.exe")).into_bytes()),
                ("/obs.exe".to_owned(), content.clone()),
            ]
        },
        8,
    );
    let exe_dir = dir.join("programme");
    std::fs::create_dir_all(&exe_dir).unwrap();
    let exe = exe_dir.join("obs-rs-studio.exe");
    std::fs::write(&exe, b"ancien").unwrap();

    let mut h = harness(&dir);
    h.state_mut().updater = crate::updates::Updater::new(None, &format!("{base}/releases"), Some(exe.clone()), false);
    h.set_size(egui::vec2(1400.0, 900.0));
    h.run_steps(2);
    let wait = |h: &mut Harness<'static, App>| {
        for _ in 0..100 {
            h.run_steps(1);
            if !h.state().updater.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        h.run_steps(2);
    };

    h.get_by_label("Aide").click();
    h.run_steps(3);
    h.get_by_label_contains("Rechercher des mises à jour").click();
    wait(&mut h);
    assert!(h.query_by_label("Nouvelle mise à jour disponible").is_some());
    assert!(h.query_by_label_contains("- Nouveauté A").is_some());
    // Recherche manuelle : pas d'« Ignorer la version ».
    assert!(h.query_by_label("Ignorer la version").is_none());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT_UPDATE") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Mettre à jour maintenant").click();
    h.run_steps(2);
    wait(&mut h);
    assert!(h.query_by_label("Mise à jour installée").is_some());
    assert_eq!(std::fs::read(&exe).unwrap(), content);
    assert_eq!(std::fs::read(crate::updates::old_path(&exe)).unwrap(), b"ancien");
    h.get_by_label("OK").click();
    h.run_steps(2);

    // Intégrité : ce programme est la version 9.0.0 publiée, intacte.
    h.state_mut().updater.set_version(semver::Version::new(9, 0, 0));
    h.get_by_label("Aide").click();
    h.run_steps(3);
    h.get_by_label_contains("Vérifier l'intégrité du fichier").click();
    wait(&mut h);
    assert!(h.query_by_label("Confirmer la vérification d'intégrité").is_some());
    h.get_by_label("Oui").click();
    h.run_steps(2);
    wait(&mut h);
    assert!(h.query_by_label("Aucun fichier endommagé : le programme est intact.").is_some());
    h.get_by_label("OK").click();
    h.run_steps(2);

    // Nouveautés de la version 9.0.0.
    h.get_by_label("Aide").click();
    h.run_steps(3);
    h.get_by_label_contains("Nouveautés").click();
    wait(&mut h);
    assert!(h.query_by_label("Version 9.0.0").is_some());
}

/// Bascule OBS ↔ ce programme : bandeau tant qu'OBS est ouvert, puis à sa
/// fermeture la collection qu'il a réécrite est reprise ; « Ouvrir dans
/// OBS » lance OBS au même endroit (ici sans le lancer vraiment).
#[test]
fn bascule_avec_obs() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1400.0, 900.0));
    h.run_steps(2);
    // OBS ouvert (la vérification des processus est retenue).
    h.state_mut().obs_open = true;
    h.state_mut().obs_check = Some(std::time::Instant::now());
    h.run_steps(2);
    assert!(h.query_by_label_contains("OBS est ouvert : il réécrira").is_some());
    h.get_by_label_contains("Fermer OBS et continuer ici").click();
    h.run_steps(2);
    assert!(h.state().closing_obs.is_some());
    assert!(h.query_by_label("Fermeture d'OBS…").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT_SWITCH") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // OBS se ferme en réécrivant sa collection : une scène de plus.
    let file = dir.join("basic").join("scenes").join("Essai.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let text = text.replacen(r#"{"name": "C"}]"#, r#"{"name": "C"}, {"name": "D"}]"#, 1).replacen(
        r#""sources": ["#,
        r#""sources": [
        {"name": "D", "uuid": "00000000-0000-4000-8000-00000000000d", "id": "scene", "versioned_id": "scene",
         "settings": {"id_counter": 0, "items": []}},"#,
        1,
    );
    std::fs::write(&file, text).unwrap();
    h.state_mut().obs_check = None;
    h.run_steps(3);
    assert!(!h.state().obs_open && h.state().closing_obs.is_none());
    assert!(h.query_by_label_contains("OBS est ouvert : il réécrira").is_none());
    let order = h.state().loaded.as_ref().unwrap().order.clone();
    assert_eq!(order, ["A", "B", "C", "D"]);
    assert!(h.query_by_label_contains("OBS est fermé : collection et profil repris ici.").is_some());

    // Fichier > Ouvrir dans OBS : même collection, même scène.
    h.get_by_label("Fichier").click();
    h.run_steps(3);
    h.get_by_label_contains("Ouvrir dans OBS").click();
    h.run_steps(2);
    assert_eq!(
        h.state().obs_launch.as_deref(),
        Some(&["--collection".to_owned(), "Essai".into(), "--scene".into(), "A".into()][..])
    );
}

/// Projecteurs (clic droit sur une scène > Ouvrir le projecteur de Scène >
/// Nouvelle fenêtre) et vue multiple : clic sur une scène = aperçu,
/// double-clic en mode studio = programme.
#[test]
fn projecteurs_et_vue_multiple() {
    use crate::projector::ProjKind;
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("B").click_secondary();
    h.run_steps(3);
    h.get_by_label(&format!("{}  Ouvrir le projecteur de Scène", egui_phosphor::regular::PROJECTOR_SCREEN)).click();
    h.run_steps(3);
    h.get_by_label("Nouvelle fenêtre").click();
    h.run_steps(4);
    let p = &h.state().projectors;
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].kind.clone(), p[0].monitor), (ProjKind::Scene("B".into()), None));
    assert!(h.query_by_label("Projecteur - Scène : B").is_some());

    // Afficher > Ouvrir la Vue Multiple > Nouvelle fenêtre.
    h.get_by_label("Afficher").click();
    h.run_steps(3);
    h.get_by_label(&format!("{}  Ouvrir la Vue Multiple", egui_phosphor::regular::PROJECTOR_SCREEN)).click();
    h.run_steps(3);
    h.get_by_label("Nouvelle fenêtre").click();
    h.run_steps(4);
    assert_eq!(h.state().projectors.len(), 2);
    assert!(h.query_by_label("Projecteur - Vue Multiple").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT_MULTIVIEW") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }

    // Disposition par défaut dans 960×540 : scènes A B C en bas à gauche.
    let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 540.0));
    let at_c = egui::pos2(2.5 * 240.0, 270.0 + 60.0);
    h.state_mut().set_studio(true);
    h.state_mut().mv_cfg.double_click = true;
    h.state_mut().multiview_click(area, at_c, false);
    assert_eq!((h.state().scene.as_str(), h.state().program.as_str()), ("C", "A"));
    h.state_mut().multiview_click(area, egui::pos2(1.5 * 240.0, 300.0), true);
    assert_eq!(h.state().program, "B");
    // Hors des cases de scènes (aperçu) : rien.
    h.state_mut().multiview_click(area, egui::pos2(100.0, 100.0), false);
    assert_eq!(h.state().scene, "C");
    // Projecteur retiré : sa fenêtre disparaît.
    h.state_mut().projectors.clear();
    h.run_steps(2);
    assert!(h.query_by_label("Projecteur - Vue Multiple").is_none());
}

/// `SaveProjectors` : les projecteurs ouverts sont rangés dans la
/// collection (`saved_projectors`, comme OBS) et rouverts au chargement ;
/// `CloseExistingProjectors` : un seul projecteur en plein écran par écran.
#[test]
fn projecteurs_ranges_dans_la_collection() {
    use crate::edit::Cmd;
    use crate::projector::ProjKind;
    let dir = fixture();
    let ini = dir.join("user.ini");
    let text = std::fs::read_to_string(&ini).unwrap();
    std::fs::write(&ini, format!("{text}[BasicWindow]\nSaveProjectors=true\nCloseExistingProjectors=true\n")).unwrap();
    let mut h = harness(&dir);
    h.state_mut().run(Cmd::OpenProjector(ProjKind::Scene("B".into()), None));
    h.state_mut().run(Cmd::OpenProjector(ProjKind::Multiview, None));
    // Écran inexistant (`monitor > 9`) : rien.
    h.state_mut().run(Cmd::OpenProjector(ProjKind::Preview, Some(10)));
    h.run_steps(3);
    assert_eq!(h.state().projectors.len(), 2);
    let c = saved(&mut h, &dir);
    let list: Vec<_> = c.data.get_array("saved_projectors").unwrap().iter().cloned().collect();
    assert_eq!(list.len(), 2);
    assert_eq!((list[0].get_string("name"), list[0].get_int("type"), list[0].get_int("monitor")), ("B", 1, -1));
    assert_eq!((list[1].get_int("type"), list[1].get_bool("alwaysOnTopOverridden")), (4, false));
    let g = crate::projector::QtGeometry::from_base64(list[0].get_string("geometry")).unwrap();
    assert!(g.frame[2] > 0 && g.geometry.is_some_and(|r| r[2] > 0));

    // Collection rechargée : les deux projecteurs reviennent.
    let path = h.state().collection.clone().unwrap();
    h.state_mut().open(path);
    h.run_steps(3);
    let kinds: Vec<_> = h.state().projectors.iter().map(|p| p.kind.clone()).collect();
    assert_eq!(kinds, [ProjKind::Scene("B".into()), ProjKind::Multiview]);
    assert!(h.query_by_label("Projecteur - Vue Multiple").is_some());

    // Deux projecteurs demandés en plein écran sur le premier écran : le
    // second remplace le premier (fenêtres intégrées au harnais de test).
    if !crate::projector::screens().is_empty() {
        h.state_mut().run(Cmd::OpenProjector(ProjKind::Preview, Some(0)));
        h.state_mut().run(Cmd::OpenProjector(ProjKind::Program, Some(0)));
        let on_first: Vec<_> =
            h.state().projectors.iter().filter(|p| p.monitor == Some(0)).map(|p| p.kind.clone()).collect();
        assert_eq!(on_first, [ProjKind::Program]);
        h.state_mut().projectors.retain(|p| p.monitor.is_none());
    }

    // Tous fermés : la liste rangée se vide.
    h.state_mut().projectors.clear();
    h.run_steps(2);
    let c = saved(&mut h, &dir);
    assert_eq!(c.data.get_array("saved_projectors").map(|a| a.len()), Some(0));
}

/// Docks > Docks Internet personnalisés... : une ligne remplie puis Fermer
/// crée le dock (fenêtre à part, comme le dock flottant d'OBS) et l'écrit
/// dans `ExtraBrowserDocks` de user.ini ; la corbeille le retire.
#[test]
fn docks_internet_personnalises() {
    use crate::layout::Dock;
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Docks").click();
    h.run_steps(3);
    h.get_by_label(&format!("{}  Docks Internet personnalisés...", egui_phosphor::regular::GLOBE)).click();
    h.run_steps(3);
    assert!(h.query_by_label("Docks Internet personnalisés").is_some());
    h.get_by_label("Nom du nouveau dock").click();
    h.run_steps(1);
    h.get_by_label("Nom du nouveau dock").type_text("Tableau de bord");
    h.get_by_label("URL du nouveau dock").click();
    h.run_steps(1);
    h.get_by_label("URL du nouveau dock").type_text("https://www.twitch.tv/popout/moi/dashboard/live/chat");
    h.run_steps(2);
    h.get_by_label("Fermer").click();
    h.run_steps(4);
    assert!(h.state().browser_dialog.is_none());
    let docks = h.state().browser_docks.clone();
    assert_eq!(docks.len(), 1);
    assert_eq!(docks[0].title, "Tableau de bord");
    let id = docks[0].id();
    assert!(h.state().layout.detached.iter().any(|d| d.dock == Dock::Browser(id)));
    assert!(h.query_by_label_contains("Tableau de bord — OBS Studio").is_some());
    let ini = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    let saved = crate::browser_docks::parse(ini.get_string("BasicWindow", "ExtraBrowserDocks").unwrap());
    assert_eq!(saved, docks);

    // La corbeille puis Appliquer : le dock disparaît.
    h.state_mut().open_browser_dialog();
    h.run_steps(3);
    h.get_by_label(egui_phosphor::regular::TRASH).click();
    h.run_steps(2);
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    assert!(h.state().browser_docks.is_empty());
    assert!(!h.state().layout.is_shown(Dock::Browser(id)));
    let ini = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(ini.get_string("BasicWindow", "ExtraBrowserDocks"), Some("[]"));
}

/// Le dock du plugin « Multichat » d'OBS (page de son serveur local, qui
/// ne tourne que dans OBS) n'est pas affiché : le bloc « Chat » le
/// remplace. Il reste dans user.ini pour OBS.
#[test]
fn dock_multichat_remplace_par_le_chat() {
    use crate::layout::Dock;
    let dir = fixture();
    let ini = std::fs::read_to_string(dir.join("user.ini")).unwrap();
    let docks = r#"[{"title":"Multichat","url":"http://127.0.0.1:21213/","uuid":"11111111111111111111111111111111"},{"title":"Autre","url":"https://exemple.org","uuid":"22222222222222222222222222222222"}]"#;
    std::fs::write(
        dir.join("user.ini"),
        format!(
            "{ini}[BasicWindow]
ExtraBrowserDocks={docks}
"
        ),
    )
    .unwrap();
    let mut h = harness(&dir);
    let list = h.state().browser_docks.clone();
    assert_eq!(list.len(), 2);
    assert!(list[0].replaced_by_chat() && !list[1].replaced_by_chat());
    assert!(!h.state().layout.is_shown(Dock::Browser(list[0].id())));
    assert!(h.state().layout.is_shown(Dock::Browser(list[1].id())));
    assert!(h.state().layout.is_shown(Dock::Chat));
    // Menu Docks : pas d'entrée « Multichat ».
    h.get_by_label("Docks").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Multichat").is_none());
    assert!(h.query_all_by_label_contains("Autre").next().is_some());
    // Appliquer le tableau d'OBS garde le dock du plugin dans user.ini.
    h.state_mut().open_browser_dialog();
    h.state_mut().apply_browser_dialog();
    let ini = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(crate::browser_docks::parse(ini.get_string("BasicWindow", "ExtraBrowserDocks").unwrap()), list);
}

/// Outils > Commutateur de scène automatique : une règle ajoutée, le
/// commutateur démarré puis Fermer ; réglages rangés dans `modules` de la
/// collection comme OBS, et la fenêtre active choisit la scène.
#[test]
fn commutateur_de_scene_automatique() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Outils").click();
    h.run_steps(3);
    h.get_by_label("Commutateur de scène automatique").click();
    h.run_steps(3);
    let b = h.state().loaded.as_ref().unwrap().scene("B").unwrap().0.uuid.clone();
    h.state_mut().switcher_dialog.as_mut().unwrap().scene = b.clone();
    h.get_by_label("Fenêtre").click();
    h.run_steps(1);
    h.get_by_label("Fenêtre").type_text("Bloc-notes.*");
    h.run_steps(2);
    h.get_by_label(egui_phosphor::regular::PLUS).click();
    h.run_steps(2);
    assert!(h.query_by_label("[B]: Bloc-notes.*").is_some());
    h.get_by_label("Démarrer").click();
    h.run_steps(2);
    assert!(h.query_by_label("Actif").is_some());
    h.get_by_label("Fermer").click();
    h.run_steps(3);
    assert!(h.state().switcher_dialog.is_none());
    let c = saved(&mut h, &dir);
    let m = c.data.get_obj("modules").unwrap().get_obj("auto-scene-switcher").unwrap();
    assert_eq!((m.get_int("interval"), m.get_bool("active")), (300, true));
    let first = m.get_array("switches").unwrap().iter().next().unwrap().clone();
    assert_eq!((first.get_string("scene"), first.get_string("window_title")), ("B", "Bloc-notes.*"));

    // Fenêtre active « Bloc-notes - sans titre » : scène B.
    h.state_mut().apply_window_title("Bloc-notes - sans titre");
    assert_eq!(h.state().scene, "B");
    // Collection rechargée : réglages relus.
    let path = h.state().collection.clone().unwrap();
    h.state_mut().open(path);
    assert!(h.state().switcher.settings.active);
    assert_eq!(h.state().switcher.settings.switches[0].scene, b);
}

/// Outils > Sous-titres (expérimental) : le dialogue d'OBS, la case
/// « Activer » qui se décoche faute de source, réglages rangés dans la
/// collection (`modules` > `captions`).
#[test]
fn sous_titres_par_le_menu() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Outils").click();
    h.run_steps(3);
    h.get_by_label("Sous-titres (expérimental)").click();
    h.run_steps(3);
    assert!(h.state().captions_dialog.is_some());
    for l in ["Source audio", "Langue", "Fournisseur"] {
        assert!(h.query_by_label(l).is_some(), "{l}");
    }
    let shown = |h: &egui_kittest::Harness<'_, crate::App>, t: &str| {
        h.query_by_label(t).is_some() || h.query_all_by_value(t).next().is_some()
    };
    assert!(shown(&h, "Microsoft Speech-to-Text"));
    let def = obs_platform::speech::user_default_ui_language();
    let usable = !h.state().captions_dialog.as_ref().unwrap().locales.is_empty();
    if obs_platform::speech::valid_lang(def) {
        let name = obs_platform::speech::valid_locales().into_iter().find(|l| l.system).unwrap().name;
        assert!(shown(&h, &format!("Langue du système actuelle ({name})")));
    }
    if usable {
        // Aucune source choisie : rien ne démarre, la case reste décochée.
        h.get_by_label("Activer").click();
        h.run_steps(3);
        assert!(!h.state().captions.started());
        assert!(h.state().captions_error.is_none());
    }
    // Capture de contrôle à la demande (rendu wgpu de kittest).
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Ok").click();
    h.run_steps(3);
    assert!(h.state().captions_dialog.is_none());
    let c = saved(&mut h, &dir);
    let m = c.data.get_obj("modules").unwrap().get_obj("captions").unwrap();
    assert_eq!((m.get_string("source"), m.get_bool("enabled"), m.get_string("provider")), ("", false, "mssapi"));
    assert_eq!(m.get_int("lang_id"), i64::from(h.state().captions.lang_id));
}

/// Client obs-websocket de test : connexion avec le sous-protocole JSON.
type WsClient = tungstenite::WebSocket<std::net::TcpStream>;

fn ws_connect(port: u16) -> WsClient {
    use tungstenite::client::IntoClientRequest;
    let mut req = format!("ws://127.0.0.1:{port}").into_client_request().unwrap();
    req.headers_mut().insert("Sec-WebSocket-Protocol", "obswebsocket.json".parse().unwrap());
    let stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
    let (ws, resp) = tungstenite::client::client(req, stream).unwrap();
    assert_eq!(resp.headers().get("Sec-WebSocket-Protocol").unwrap(), "obswebsocket.json");
    ws
}

fn ws_read(ws: &mut WsClient) -> serde_json::Value {
    loop {
        match ws.read().unwrap() {
            tungstenite::Message::Text(t) => return serde_json::from_str(t.as_str()).unwrap(),
            tungstenite::Message::Close(f) => panic!("fermé : {f:?}"),
            _ => {}
        }
    }
}

fn ws_send(ws: &mut WsClient, v: serde_json::Value) {
    ws.send(tungstenite::Message::text(v.to_string())).unwrap();
}

/// Lit jusqu'au message d'opcode `op` (les événements passent).
fn ws_until(ws: &mut WsClient, op: u64, seen: &mut Vec<serde_json::Value>) -> serde_json::Value {
    loop {
        let m = ws_read(ws);
        if m["op"] == op {
            return m;
        }
        seen.push(m);
    }
}

/// Serveur obs-websocket de l'app, piloté par un vrai client : Hello et
/// authentification, requêtes, événement, lot, mauvais mot de passe.
#[test]
fn serveur_websocket_avec_un_vrai_client() {
    use crate::ws_server as ws;
    use serde_json::json;
    let dir = fixture();
    let mut h = harness(&dir);
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let cfg = ws::Config {
        server_enabled: true,
        server_port: port,
        auth_required: true,
        server_password: "motdepasse-essai".into(),
        ipv4_only: true,
        ..ws::Config::default()
    };
    let server = ws::Server::start(&cfg, None).unwrap();
    server.set_ready(true);
    h.state_mut().ws = Some(server);

    let client = std::thread::spawn(move || {
        let mut c = ws_connect(port);
        let hello = ws_read(&mut c);
        assert_eq!(hello["op"], 0);
        assert_eq!(hello["d"]["obsWebSocketVersion"], "5.7.6");
        assert_eq!(hello["d"]["rpcVersion"], 1);
        let salt = hello["d"]["authentication"]["salt"].as_str().unwrap().to_owned();
        let challenge = hello["d"]["authentication"]["challenge"].as_str().unwrap().to_owned();
        let auth = ws::generate_secret(&ws::generate_secret("motdepasse-essai", &salt), &challenge);
        ws_send(&mut c, json!({"op": 1, "d": {"rpcVersion": 1, "authentication": auth}}));
        let mut seen = Vec::new();
        let ident = ws_until(&mut c, 2, &mut seen);
        assert_eq!(ident["d"]["negotiatedRpcVersion"], 1);

        ws_send(&mut c, json!({"op": 6, "d": {"requestType": "GetSceneList", "requestId": "liste"}}));
        let r = ws_until(&mut c, 7, &mut seen);
        assert_eq!(r["d"]["requestId"], "liste");
        assert_eq!(r["d"]["requestStatus"], json!({"result": true, "code": 100}));
        assert_eq!(r["d"]["responseData"]["currentProgramSceneName"], "A");
        let names: Vec<&str> = r["d"]["responseData"]["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["sceneName"].as_str().unwrap())
            .collect();
        // Liste inversée, comme obs-websocket (index 0 en bas).
        assert_eq!(names, vec!["C", "B", "A"]);

        // Requête inconnue et champ manquant.
        ws_send(&mut c, json!({"op": 6, "d": {"requestType": "Inexistante", "requestId": "x"}}));
        assert_eq!(ws_until(&mut c, 7, &mut seen)["d"]["requestStatus"]["code"], 204);
        // Sorties arrêtées : codes d'état d'obs-websocket.
        for (req, code) in [("StopStream", 501), ("StopRecord", 501), ("ResumeRecord", 503), ("SplitRecordFile", 501)] {
            ws_send(&mut c, json!({"op": 6, "d": {"requestType": req, "requestId": req}}));
            assert_eq!(ws_until(&mut c, 7, &mut seen)["d"]["requestStatus"]["code"], code, "{req}");
        }
        ws_send(&mut c, json!({"op": 6, "d": {"requestType": "GetStreamStatus", "requestId": "s"}}));
        let r = ws_until(&mut c, 7, &mut seen);
        assert_eq!(r["d"]["responseData"]["outputActive"], false);
        assert_eq!(r["d"]["responseData"]["outputTimecode"], "00:00:00.000");
        ws_send(
            &mut c,
            json!({"op": 6, "d": {"requestType": "SetCurrentProgramScene", "requestId": "y", "requestData": {}}}),
        );
        let r = ws_until(&mut c, 7, &mut seen);
        assert_eq!(r["d"]["requestStatus"]["code"], 300);
        assert_eq!(
            r["d"]["requestStatus"]["comment"],
            "Your request must contain at least one of the following fields: `sceneName` with optional `canvasUuid` or `sceneUuid`."
        );

        ws_send(
            &mut c,
            json!({"op": 6, "d": {"requestType": "SetCurrentProgramScene", "requestId": "b", "requestData": {"sceneName": "B"}}}),
        );
        // Comme les signaux d'OBS, l'événement part avant la réponse.
        seen.clear();
        assert_eq!(ws_until(&mut c, 7, &mut seen)["d"]["requestStatus"]["result"], true);
        let event = seen
            .iter()
            .find(|m| m["op"] == 5 && m["d"]["eventType"] == "CurrentProgramSceneChanged")
            .expect("événement avant la réponse")
            .clone();
        assert_eq!(event["d"]["eventData"]["sceneName"], "B");
        assert_eq!(event["d"]["eventIntent"], 1 << 2);

        // Lot en série, avec une variable de sortie.
        ws_send(
            &mut c,
            json!({"op": 8, "d": {"requestId": "lot", "executionType": 0, "requests": [
                {"requestType": "SetCurrentProgramScene", "requestData": {"sceneName": "C"}},
                {"requestType": "Sleep", "requestData": {"sleepMillis": 10}},
                {"requestType": "GetCurrentProgramScene", "outputVariables": {"nom": "sceneName"}},
                {"requestType": "SetCurrentPreviewScene", "requestData": {"sceneName": "A"}}
            ]}}),
        );
        let lot = ws_until(&mut c, 9, &mut seen);
        let res = lot["d"]["results"].as_array().unwrap();
        assert_eq!(res.len(), 4);
        assert_eq!(res[2]["responseData"]["sceneName"], "C");
        // Sans mode studio, pas d'aperçu séparé.
        assert_eq!(res[3]["requestStatus"]["code"], 506);
        c.close(None).ok();

        // Mauvais mot de passe : fermeture 4009.
        let mut c = ws_connect(port);
        let _ = ws_read(&mut c);
        ws_send(&mut c, json!({"op": 1, "d": {"rpcVersion": 1, "authentication": "faux"}}));
        let code = loop {
            match c.read() {
                Ok(tungstenite::Message::Close(Some(f))) => break u16::from(f.code),
                Ok(_) => {}
                Err(e) => panic!("{e}"),
            }
        };
        assert_eq!(code, 4009);
    });
    let start = std::time::Instant::now();
    while !client.is_finished() {
        assert!(start.elapsed().as_secs() < 60, "délai dépassé");
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    client.join().unwrap();
    assert_eq!(h.state().program, "C");
    h.state_mut().ws.take().unwrap().stop();
}

/// Outils > Paramètres du serveur WebSocket : mot de passe trop court
/// refusé, mot de passe saisi à la main confirmé, puis enregistré comme
/// obs-websocket ; « Générer » donne seize caractères.
#[test]
fn reglages_du_serveur_websocket() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Outils").click();
    h.run_steps(3);
    h.get_by_label("Paramètres du serveur WebSocket").click();
    h.run_steps(3);
    // Authentification activée par défaut, comme obs-websocket ; décocher
    // puis recocher passe par la vraie case.
    assert!(h.state().ws_dialog.as_ref().unwrap().auth);
    h.get_by_label("Utiliser l'authentification").click();
    h.run_steps(2);
    assert!(!h.state().ws_dialog.as_ref().unwrap().auth);
    h.get_by_label("Utiliser l'authentification").click();
    h.run_steps(2);
    assert!(h.state().ws_dialog.as_ref().unwrap().auth);
    h.get_by_label("Générer un mot de passe").click();
    h.run_steps(2);
    let generated = h.state().ws_dialog.as_ref().unwrap().password.clone();
    assert_eq!(generated.len(), 16);
    assert!(generated.chars().all(|c| c.is_ascii_alphanumeric()));
    {
        let d = h.state_mut().ws_dialog.as_mut().unwrap();
        d.password = "abc".into();
        d.edited = true;
    }
    h.get_by_label("OK").click();
    h.run_steps(3);
    h.get_by_label("Vous devez utiliser un mot de passe de 6 caractères ou plus.");
    // Le bouton OK de la boîte de message (dessinée par-dessus).
    h.get_all_by_label("OK").last().unwrap().click();
    h.run_steps(3);
    h.state_mut().ws_dialog.as_mut().unwrap().password = "mon-mot-de-passe".into();
    h.get_by_label("OK").click();
    h.run_steps(3);
    h.get_by_label("Êtes-vous sûr(e) de vouloir utiliser votre propre mot de passe ?");
    h.get_by_label("Oui").click();
    h.run_steps(3);
    assert!(h.state().ws_dialog.is_none());
    let cfg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("plugin_config/obs-websocket/config.json")).unwrap())
            .unwrap();
    assert_eq!(cfg["server_password"], "mon-mot-de-passe");
    assert_eq!(cfg["auth_required"], true);
    assert_eq!(cfg["server_port"], 4455);
}

/// Moteur vidéo branché sur l'aperçu : la source couleur de la scène A
/// (gris D1 par défaut de `color_source_v3`) est rendue sur le GPU ; une
/// fois rognée de moitié à droite, la moitié droite du canevas est vide.
#[test]
fn rendu_des_scenes_par_le_moteur_video() {
    let dir = fixture();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    // Hors mode studio, l'aperçu montre la sortie du programme (scène A).
    let out = crate::video::Video::OUTPUT;
    let (w, hh, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
    let px = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    assert_eq!((w, hh), (1920, 1080));
    assert_eq!(px(960, 540), [0xD1, 0xD1, 0xD1, 255]);
    // Rognage de 960 pixels à droite : texture intermédiaire de 960 × 1080.
    let fond = h.state().loaded.as_ref().unwrap().scene("A").unwrap().1.items[0].id;
    h.state_mut().doc.as_mut().unwrap().edit_scene_quiet("A", |sc| {
        sc.items.iter_mut().find(|i| i.id == fond).unwrap().crop.right = 960;
    });
    h.state_mut().refresh();
    h.run_steps(2);
    let (_, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
    let px = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    assert_eq!(px(100, 540), [0xD1, 0xD1, 0xD1, 255]);
    assert_eq!(px(1500, 540), [0, 0, 0, 0]);

    // Texte GDI+ (blanc, Arial 256 par défaut) au-dessus, en haut à gauche
    // de la moitié vide : des pixels blancs opaques apparaissent.
    h.state_mut().doc.as_mut().unwrap().edit_source_quiet("00000000-0000-4000-8000-0000000000c2", |src| {
        src.settings.set_string("text", "OBS");
    });
    h.state_mut().doc.as_mut().unwrap().edit_scene_quiet("A", |sc| {
        let t = sc.items.iter_mut().find(|i| i.name == "Titre").unwrap();
        let c = obs_scene::Canvas { width: 1920, height: 1080 };
        t.pos = obs_scene::item::pos_from_absolute(obs_data::Vec2::new(1000.0, 0.0), c);
    });
    h.state_mut().refresh();
    h.run_steps(2);
    let (_, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
    let white = (0..300)
        .flat_map(|y| (1000..1600).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let i = ((y * w + x) * 4) as usize;
            img[i..i + 4] == [255, 255, 255, 255]
        })
        .count();
    assert!(white > 1000, "{white}");
}

/// Transition de scène (Fondu) et transition d'affichage d'un élément,
/// rendues par le moteur vidéo et relues à mi-course.
#[test]
fn transitions_rendues_par_le_moteur_video() {
    let dir = fixture();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let read = |h: &Harness<'static, App>, x: u32, y: u32| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    assert_eq!(read(&h, 960, 540), [0xD1, 0xD1, 0xD1, 255]);

    // Transition d'affichage (Fondu, 10 s) du fond : masqué puis réaffiché.
    let fond = h.state().loaded.as_ref().unwrap().scene("A").unwrap().1.items[0].id;
    let set_visible = |h: &mut Harness<'static, App>, visible: bool| {
        h.state_mut().doc.as_mut().unwrap().edit_scene_quiet("A", |sc| {
            let it = sc.items.iter_mut().find(|i| i.id == fond).unwrap();
            it.visible = visible;
            it.show_transition = obs_scene::ItemTransition {
                transition: Some(obs_scene::TransitionRef {
                    id: "fade_transition".into(),
                    versioned_id: "fade_transition".into(),
                    name: "Fondu".into(),
                    settings: obs_data::Data::new(),
                }),
                duration: 10_000,
            };
        });
        h.state_mut().refresh();
        h.run_steps(1);
    };
    set_visible(&mut h, false);
    assert_eq!(read(&h, 960, 540), [0, 0, 0, 0]);
    set_visible(&mut h, true);
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(5));
    h.run_steps(1);
    // FadeSingle à 0,5 : D1 linéarisé × 0,5, prémultiplié (le temps réel
    // écoulé entre les pas, plus long sous charge, décale un peu t).
    let half = read(&h, 960, 540);
    assert!(half.iter().zip([153u8, 153, 153, 128]).all(|(a, b)| a.abs_diff(b) <= 6), "{half:?}");
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(6));
    h.run_steps(1);
    assert_eq!(read(&h, 960, 540), [0xD1, 0xD1, 0xD1, 255]);

    // Fondu de A vers B (vide), 10 s : à mi-course, mélange des valeurs
    // sRGB (non linéaire) avec le transparent.
    h.state_mut().doc.as_mut().unwrap().set_transition("Fondu", 10_000);
    h.state_mut().refresh();
    h.state_mut().pick_scene("B".into());
    h.run_steps(1);
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(5));
    h.run_steps(1);
    // (Quelques dizaines de millisecondes réelles s'écoulent entre les pas.)
    let mid = read(&h, 960, 540);
    assert!(mid.iter().zip([105u8, 105, 105, 128]).all(|(a, b)| a.abs_diff(b) <= 6), "{mid:?}");
    // Finie : B seule.
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(6));
    h.run_steps(1);
    assert_eq!(read(&h, 960, 540), [0, 0, 0, 0]);

    // Coupure : bascule immédiate vers A.
    h.state_mut().doc.as_mut().unwrap().set_transition("Coupure", 10_000);
    h.state_mut().refresh();
    h.state_mut().pick_scene("A".into());
    h.run_steps(2);
    assert_eq!(read(&h, 960, 540), [0xD1, 0xD1, 0xD1, 255]);
}

/// Dock des transitions : ajouter un glissement (nom proposé, fenêtre de
/// propriétés avec l'aperçu A/B), le prévisualiser, le renommer, le
/// supprimer.
#[test]
fn dock_des_transitions_ajouter_renommer_supprimer() {
    let dir = fixture();
    let mut h = harness(&dir);
    let gpu = crate::video::Video::new(None);
    let has_gpu = gpu.is_some();
    h.state_mut().video = gpu;
    h.get_by_label("Ajouter une transition").click();
    h.run_steps(2);
    h.get_by_label("Glissement").click();
    h.run_steps(2);
    assert!(h.query_by_label("Veuillez entrer le nom de la transition").is_some());
    h.get_by_label("OK").click();
    h.run_steps(3);
    let c = saved(&mut h, &dir);
    assert_eq!(c.current_transition(), "Glissement");
    let tr: Vec<(String, String)> = c
        .data
        .get_array("transitions")
        .into_iter()
        .flatten()
        .map(|d| (d.get_string("name").to_owned(), d.get_string("id").to_owned()))
        .collect();
    assert_eq!(tr, vec![("Glissement".to_owned(), "slide_transition".to_owned())]);
    // La fenêtre de propriétés s'ouvre, avec l'aperçu et sa direction.
    assert!(h.query_by_label_contains("Propriétés pour « Glissement »").is_some());
    assert!(h.query_all_by_label("Direction").next().is_some());
    if has_gpu {
        let corner = |h: &Harness<'static, App>| {
            let (w, _, img) = h.state().video.as_ref().unwrap().read("\u{0}apercu-transition").unwrap();
            let i = ((10 * w + 10) * 4) as usize;
            [img[i], img[i + 1], img[i + 2], img[i + 3]]
        };
        // Scène A : 0xFFB26F52 (ABGR).
        assert_eq!(corner(&h), [0x52, 0x6F, 0xB2, 255]);
        h.get_by_label_contains("Prévisualiser la transition").click();
        h.run_steps(2);
        std::thread::sleep(std::time::Duration::from_millis(350));
        h.run_steps(2);
        // Arrivée sur B : 0xFF6FB252.
        assert_eq!(corner(&h), [0x52, 0xB2, 0x6F, 255]);
    }
    h.get_by_label("OK").click();
    h.run_steps(2);

    // Renommer (bouton Propriétés du dock).
    h.get_by_label("Propriétés de la transition").click();
    h.run_steps(2);
    h.get_by_label("Renommer").click();
    h.run_steps(2);
    // Nom pris : refusé, la fenêtre reste ouverte.
    if let Some(crate::transitions_dock::TrAsk::Name { text, .. }) = h.state_mut().tr_ask.as_mut() {
        *text = "Fondu".into();
    }
    h.run_steps(1);
    h.get_by_label("OK").click();
    h.run_steps(2);
    assert!(h.query_by_label_contains("Ce nom existe déjà").is_some());
    if let Some(crate::transitions_dock::TrAsk::Name { text, .. }) = h.state_mut().tr_ask.as_mut() {
        *text = "Mon glissement".into();
    }
    h.run_steps(1);
    h.get_by_label("OK").click();
    h.run_steps(3);
    let c = saved(&mut h, &dir);
    assert_eq!(c.current_transition(), "Mon glissement");

    // Supprimer : confirmation, puis la dernière de la liste (Fondu).
    h.get_by_label("Supprimer la transition").click();
    h.run_steps(2);
    assert!(h.query_by_label("Êtes-vous sûr de vouloir supprimer 'Mon glissement' ?").is_some());
    h.get_by_label("Oui").click();
    h.run_steps(3);
    let c = saved(&mut h, &dir);
    assert_eq!(c.current_transition(), "Fondu");
    assert_eq!(c.data.get_array("transitions").map_or(0, |a| a.len()), 0);
}

/// Mode studio : barre en T (transition manuelle annulée puis finie,
/// échange des scènes), transition rapide « Fondu au noir » aller-retour,
/// copie privée de la scène au programme.
#[test]
fn mode_studio_barre_en_t_et_fondu_au_noir() {
    let dir = fixture();
    // Les trois transitions rapides d'une collection neuve d'OBS.
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["quick_transitions"] = serde_json::json!([
        {"name": "Coupure", "duration": 300, "hotkeys": [], "id": 1, "fade_to_black": false},
        {"name": "Fondu", "duration": 300, "hotkeys": [], "id": 2, "fade_to_black": false},
        {"name": "Fondu", "duration": 300, "hotkeys": [], "id": 3, "fade_to_black": true}
    ]);
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.state_mut().set_studio(true);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let center = |h: &Harness<'static, App>| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = ((540 * w + 960) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    let rewind = |h: &mut Harness<'static, App>, ms: u64| {
        h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_millis(ms));
        h.run_steps(1);
    };
    assert_eq!(center(&h), [0xD1, 0xD1, 0xD1, 255]);
    // Panneau du mode studio : transitions rapides par défaut.
    assert!(h.query_by_label("Coupure").is_some());
    assert!(h.query_by_label("Fondu (300ms)").is_some());
    assert!(h.query_by_label("Fondu au noir (300ms)").is_some());
    assert!(h.query_by_label("Barre en T").is_some());

    // B à l'aperçu, barre en T à mi-course puis relâchée près du début :
    // annulée, A reste.
    h.state_mut().pick_scene("B".into());
    h.run_steps(1);
    h.state_mut().tbar_changed(600);
    rewind(&mut h, 2000);
    let mid = center(&h);
    assert!(mid[3] > 60 && mid[3] < 200, "{mid:?}");
    assert_eq!(h.state().program, "B");
    h.state_mut().tbar = 50;
    h.state_mut().tbar_changed(50);
    h.state_mut().tbar_released();
    h.run_steps(2);
    assert_eq!(h.state().program, "A");
    assert_eq!(center(&h), [0xD1, 0xD1, 0xD1, 255]);

    // Jusqu'au bout : B au programme, puis A revient à l'aperçu (échange).
    h.state_mut().pick_scene("B".into());
    h.run_steps(1);
    h.state_mut().tbar_changed(1000);
    h.state_mut().tbar = 1023;
    h.state_mut().tbar_released();
    rewind(&mut h, 2000);
    h.run_steps(2);
    assert_eq!(h.state().program, "B");
    assert_eq!(center(&h), [0, 0, 0, 0]);
    assert_eq!(h.state().scene, "A");

    // Transition (bouton) : A au programme, avec sa copie privée : masquer
    // le fond dans l'aperçu ne change pas le programme.
    h.state_mut().transition();
    h.run_steps(1);
    rewind(&mut h, 2000);
    h.run_steps(1);
    assert_eq!(h.state().program, "A");
    assert_eq!(center(&h), [0xD1, 0xD1, 0xD1, 255]);
    let fond = h.state().loaded.as_ref().unwrap().scene("A").unwrap().1.items[0].id;
    h.state_mut().doc.as_mut().unwrap().edit_scene_quiet("A", |sc| {
        sc.items.iter_mut().find(|i| i.id == fond).unwrap().visible = false;
    });
    h.state_mut().refresh();
    h.run_steps(2);
    assert_eq!(center(&h), [0xD1, 0xD1, 0xD1, 255]);
    h.state_mut().doc.as_mut().unwrap().edit_scene_quiet("A", |sc| {
        sc.items.iter_mut().find(|i| i.id == fond).unwrap().visible = true;
    });
    h.state_mut().refresh();
    h.run_steps(1);

    // Fondu au noir, puis retour vers la scène qui était à l'aperçu au
    // moment du fondu (`prevFTBSource` d'OBS) : A, remise à l'aperçu.
    assert_eq!(h.state().scene, "B");
    h.state_mut().pick_scene("A".into());
    h.run_steps(1);
    h.state_mut().trigger_quick(3);
    h.run_steps(1);
    rewind(&mut h, 1000);
    h.run_steps(1);
    assert_eq!(center(&h), [0, 0, 0, 0]);
    assert!(h.state().ftb.is_some());
    h.state_mut().trigger_quick(3);
    h.run_steps(1);
    rewind(&mut h, 1000);
    h.run_steps(1);
    assert!(h.state().ftb.is_none());
    assert_eq!(h.state().program, "A");
    assert_eq!(center(&h), [0xD1, 0xD1, 0xD1, 255]);
}

/// Raccourcis des transitions rapides (`AddQuickTransitionHotkey`) : touches
/// lues dans « quick_transitions » de la collection, nom « Transition
/// rapide : … » dans la page Raccourcis, la touche lance la transition en
/// mode studio, et les touches changées retournent dans la collection.
#[test]
fn raccourcis_des_transitions_rapides() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["quick_transitions"] = serde_json::json!([
        {"name": "Coupure", "duration": 300, "hotkeys": [], "id": 4, "fade_to_black": false},
        {"name": "Fondu", "duration": 500, "hotkeys": [{"key": "OBS_KEY_F4"}], "id": 7, "fade_to_black": false}
    ]);
    std::fs::write(&path, json.to_string()).unwrap();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]
Name=Essai
",
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]
SceneCollection=Essai
SceneCollectionFile=Essai
Profile=Essai
ProfileDir=Essai
",
    )
    .unwrap();
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1500.0, 1500.0));
    let hk = h.state().hotkeys.clone();
    let desc: Vec<String> = h
        .state()
        .frontend_hk
        .as_ref()
        .unwrap()
        .ids()
        .iter()
        .map(|&i| hk.info(i).unwrap().description.to_string())
        .collect();
    assert_eq!(desc[desc.len() - 2..], ["Transition rapide : Coupure", "Transition rapide : Fondu (500ms)"]);
    assert!(hk.bindings().iter().any(|b| b.key.key == obs_hotkey::Key::F4));
    // Hors mode studio : rien. En mode studio : l'aperçu passe au programme.
    let press = |k: obs_hotkey::Key| {
        hk.query(|_| false);
        hk.query(|x| x == k);
        hk.query(|_| false);
    };
    press(obs_hotkey::Key::F4);
    h.run_steps(2);
    assert_eq!(h.state().program, "A");
    h.state_mut().set_studio(true);
    h.state_mut().pick_scene("B".into());
    h.run_steps(1);
    press(obs_hotkey::Key::F4);
    h.run_steps(2);
    assert_eq!(h.state().program, "B");
    // Page Raccourcis : la ligne existe, une touche changée est écrite
    // dans la collection et dans [Hotkeys].
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Raccourcis clavier").click();
    h.run_steps(30);
    h.get_by_label("Touches de « Transition rapide : Coupure »").click();
    h.run_steps(2);
    h.key_press(egui::Key::F8);
    h.run_steps(2);
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let c = saved(&mut h, &dir);
    let q = c.data.get_array("quick_transitions").unwrap();
    let keys = |id: i64| {
        q.iter()
            .find(|d| d.get_int("id") == id)
            .unwrap()
            .get_array("hotkeys")
            .unwrap()
            .iter()
            .map(|b| b.get_string("key").to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(4), ["OBS_KEY_F8"]);
    assert_eq!(keys(7), ["OBS_KEY_F4"]);
    let ini = obs_config::Config::open(prof.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(ini.get_string("Hotkeys", "OBSBasic.QuickTransition.4"), Some(r#"{"bindings":[{"key":"OBS_KEY_F8"}]}"#));
    // Transition rapide retirée : son raccourci aussi.
    let n = hk.hotkeys().len();
    h.state_mut().quick.retain(|q| q.id != 4);
    h.state_mut().save_quick();
    assert_eq!(hk.hotkeys().len(), n - 1);
}

/// Diaporama rendu par le moteur vidéo : diapositive cadrée dans 200×100
/// (aspect gardé, centrée), fondu vers la suivante à la fin de sa durée,
/// raccourci « Arrêter » qui la fait disparaître, raccourcis de la source
/// dans la page Raccourcis.
#[test]
fn diaporama_rendu_et_raccourcis() {
    let dir = fixture();
    let img = |name: &str, c: [u8; 4]| {
        let p = dir.join(name);
        image::RgbaImage::from_pixel(2, 2, image::Rgba(c)).save(&p).unwrap();
        p.to_string_lossy().replace('\\', "/")
    };
    let (rouge, bleu) = (img("rouge.png", [255, 0, 0, 255]), img("bleu.png", [0, 0, 255, 255]));
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Diapos", "uuid": "00000000-0000-4000-8000-0000000000c9", "id": "slideshow",
        "versioned_id": "slideshow_v2",
        "settings": {"files": [{"value": rouge}, {"value": bleu}], "slide_time": 5000,
                     "transition_speed": 2000, "use_custom_size": "200x100"},
        "hotkeys": {"SlideShow.Stop": [{"key": "OBS_KEY_F7"}]}
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Diapos", "source_uuid": "00000000-0000-4000-8000-0000000000c9", "id": 3, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let px = |h: &Harness<'static, App>, x: usize, y: usize| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = (y * w as usize + x) * 4;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    let rewind = |h: &mut Harness<'static, App>, ms: u64| {
        h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_millis(ms));
        h.run_steps(1);
    };
    // Fondu d'entrée fini : rouge, 100×100 au centre de 200×100.
    rewind(&mut h, 2100);
    h.run_steps(1);
    assert_eq!(px(&h, 100, 50), [255, 0, 0, 255]);
    assert_eq!(px(&h, 20, 50), [0xD1, 0xD1, 0xD1, 255], "hors de la diapositive : le fond");
    assert_eq!(px(&h, 300, 50), [0xD1, 0xD1, 0xD1, 255]);
    // 5000 + 2000 ms plus tard : fondu vers le bleu, puis bleu.
    rewind(&mut h, 5000);
    rewind(&mut h, 1000);
    let mid = px(&h, 100, 50);
    // En plein fondu : ni tout rouge ni tout bleu.
    assert!(mid[0] > 0 && mid[0] < 255 && mid[2] > 0 && mid[2] < 255, "{mid:?}");
    rewind(&mut h, 1500);
    h.run_steps(1);
    assert_eq!(px(&h, 100, 50), [0, 0, 255, 255]);
    // Raccourci « Arrêter » (F7, lu dans la source) : la diapositive part.
    let hk = h.state().hotkeys.clone();
    let names: Vec<String> =
        h.state().source_hk[0].ids.iter().map(|&i| hk.info(i).unwrap().description.to_string()).collect();
    assert_eq!(names, ["Lecture/Pause", "Relancer", "Arrêter", "Diapo suivante", "Diapo précédente"]);
    hk.query(|_| false);
    hk.query(|k| k == obs_hotkey::Key::F7);
    hk.query(|_| false);
    h.run_steps(1);
    rewind(&mut h, 2100);
    h.run_steps(1);
    assert_eq!(px(&h, 100, 50), [0xD1, 0xD1, 0xD1, 255]);
    // Lecture/Pause : reprend au début (rouge).
    h.state().hk_queue.lock().unwrap().push(crate::scene_hotkeys::Action::Media {
        uuid: "00000000-0000-4000-8000-0000000000c9".into(),
        op: crate::scene_hotkeys::MediaOp::PlayPause,
    });
    h.run_steps(1);
    rewind(&mut h, 2100);
    h.run_steps(1);
    assert_eq!(px(&h, 100, 50), [255, 0, 0, 255]);
}

const CLIP: &str = "00000000-0000-4000-8000-0000000000c8";

/// Une seconde en x264 + AAC : 15 images rouges puis 15 bleues, un son de
/// 440 Hz ; ajoutée à la scène A sous le nom « Clip » (`uuid`). `None` sans les DLL
/// FFmpeg d'OBS.
fn media_fixture(uuid: &str, settings: serde_json::Value) -> Option<PathBuf> {
    use obs_platform::encode::{AudioSpec, ColorSpace, Spec, VideoSpec, Writer};
    let bin = crate::encoder_props::obs_bin_dir()?;
    let dir = fixture();
    let clip = dir.join("clip.mkv");
    let spec = Spec {
        url: clip.to_string_lossy().into_owned(),
        format: None,
        muxer: String::new(),
        video: Some(VideoSpec {
            codec: "libx264".into(),
            width: 64,
            height: 48,
            fps: (30, 1),
            options: vec![("preset".into(), "veryfast".into())],
            color: ColorSpace::Bt709,
            full_range: false,
            pix_fmt: "yuv420p".into(),
        }),
        audio: vec![AudioSpec {
            codec: "aac".into(),
            sample_rate: 48000,
            channels: 2,
            bitrate: 160,
            title: String::new(),
            options: Vec::new(),
        }],
    };
    let mut w = Writer::open(&bin, &spec).ok()?;
    for f in 0..30 {
        let c = if f < 15 { [255u8, 0, 0, 255] } else { [0, 0, 255, 255] };
        w.video(&c.repeat(64 * 48), 64, 48, f).unwrap();
    }
    let tone: Vec<f32> = (0..48000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 0.5).collect();
    for k in 0..10 {
        let part = &tone[k * 4800..(k + 1) * 4800];
        w.audio(0, &[part, part], (k * 4800) as i64).unwrap();
    }
    w.finish().unwrap();
    let mut settings = settings;
    settings["local_file"] = clip.to_string_lossy().replace('\\', "/").into();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Clip", "uuid": uuid, "id": "ffmpeg_source", "versioned_id": "ffmpeg_source",
        "settings": settings, "mixers": 1,
        "hotkeys": {"MediaSource.Pause": [{"key": "OBS_KEY_F8"}]}
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Clip", "source_uuid": uuid, "id": 3, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    Some(dir)
}

/// Avance l'interface jusqu'à ce que `f` soit vrai (5 s au plus).
fn wait_for(h: &mut Harness<'static, App>, what: &str, f: impl Fn(&Harness<'static, App>) -> bool) {
    let start = std::time::Instant::now();
    while !f(h) {
        assert!(start.elapsed().as_secs() < 5, "attendu : {what}");
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Capture d'écran pour de vrai (duplication DXGI de l'écran principal) :
/// la source prend la taille de l'écran et le programme montre ses pixels
/// tels quels, opaques, coin haut gauche à 1:1.
#[test]
fn capture_d_ecran_reelle() {
    screen_capture_check(1);
}

/// Même chose par Windows.Graphics.Capture (méthode « Moderne »).
#[test]
fn capture_d_ecran_wgc_reelle() {
    if !obs_platform::screen::wgc_supported() {
        eprintln!("WGC absent : test sauté");
        return;
    }
    screen_capture_check(2);
}

fn screen_capture_check(method: i64) {
    let Some(m) = obs_platform::capture::monitors().into_iter().find(|m| m.primary) else {
        eprintln!("pas d'écran : test sauté");
        return;
    };
    // L'application l'est par winit ; le processus de test non.
    obs_platform::screen::per_monitor_dpi();
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let uuid = "00000000-0000-4000-8000-0000000000d1";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Écran", "uuid": uuid, "id": "monitor_capture", "versioned_id": "monitor_capture",
        "settings": {"monitor_id": m.id, "capture_cursor": false, "method": method}
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Écran", "source_uuid": uuid, "id": 3, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let start = std::time::Instant::now();
    loop {
        if h.state().video.as_ref().unwrap().screen_frame(uuid).is_some() {
            break;
        }
        if start.elapsed().as_secs() >= 5 {
            eprintln!("duplication refusée (session sans bureau ?) : test sauté");
            return;
        }
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // Une image de plus : la source est rendue avec sa taille.
    h.run_steps(1);
    let v = h.state().video.as_ref().unwrap();
    let (frame, size) = v.screen_frame(uuid).unwrap();
    assert_eq!(size, (m.width as u32, m.height as u32), "taille de l'écran");
    let obs_platform::screen::Pixels::Rgba8(px) = &frame.pixels else {
        eprintln!("bureau en HDR : comparaison au pixel près sautée");
        return;
    };
    let (w, hgt, img) = v.read(crate::video::Video::OUTPUT).unwrap();
    let (cw, ch) = (w.min(frame.width), hgt.min(frame.height));
    let mut checked = 0;
    for &(fx, fy) in &[(0.1, 0.1), (0.5, 0.5), (0.9, 0.2), (0.3, 0.8), (0.75, 0.75), (0.02, 0.97)] {
        let (x, y) = ((cw as f32 * fx) as usize, (ch as f32 * fy) as usize);
        let o = (y * w as usize + x) * 4;
        let f = (y * frame.width as usize + x) * 4;
        for c in 0..3 {
            assert!(
                img[o + c].abs_diff(px[f + c]) <= 1,
                "pixel ({x}, {y}) canal {c} : programme {}, écran {}",
                img[o + c],
                px[f + c]
            );
        }
        // DXGI : alpha forcé ; WGC : celui du bureau, opaque.
        assert_eq!(img[o + 3], 255, "opaque");
        checked += 1;
    }
    assert_eq!(checked, 6);
}

/// Processus enfant des captures de fenêtre : ouvre la fenêtre d'essai.
#[test]
fn fenetre_d_essai_enfant() {
    obs_platform::wincap::test_window::run_child();
}

/// Capture de fenêtre pour de vrai, en BitBlt : une fenêtre d'un autre
/// processus, retrouvée par ses chaînes, montrée au programme à 1:1.
#[test]
fn capture_de_fenetre_reelle() {
    window_capture_check(1);
}

/// Même chose par Windows.Graphics.Capture (zone cliente).
#[test]
fn capture_de_fenetre_wgc_reelle() {
    if !obs_platform::screen::wgc_supported() {
        eprintln!("WGC absent : test sauté");
        return;
    }
    window_capture_check(2);
}

/// « Capturer l'audio » d'une capture de fenêtre pour de vrai : le son du
/// processus de la fenêtre (440 Hz à −66 dB) arrive dans la tranche de la
/// source, au format du mixage, et le vumètre le mesure.
#[test]
fn son_de_la_capture_de_fenetre_reel() {
    use obs_platform::wincap::test_window;
    if std::env::var(test_window::ENV).is_ok() {
        return;
    }
    let title = format!("obs-rs essai son de fenêtre {}", std::process::id());
    let Ok(mut child) = test_window::spawn_with_tone("ui_tests::fenetre_d_essai_enfant", &title, 0x405060, 440) else {
        eprintln!("processus enfant impossible : test sauté");
        return;
    };
    let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    let info = obs_platform::capture::WindowInfo { title, class: test_window::CLASS.into(), exe };
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let uuid = "00000000-0000-4000-8000-0000000000d3";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Fenêtre", "uuid": uuid, "id": "window_capture", "versioned_id": "window_capture",
        "settings": {"window": info.encoded(), "capture_audio": true, "priority": 1}
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Fenêtre", "source_uuid": uuid, "id": 3, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let t0 = std::time::Instant::now();
    let heard = loop {
        h.run_steps(1);
        let s = h.state().strips.iter().find(|s| s.uuid == uuid).expect("tranche de la capture de fenêtre");
        if matches!(s.capture, crate::audio::Capture::Live { .. }) && s.display.peak[0] > -90.0 {
            break true;
        }
        if t0.elapsed().as_secs() >= 12 {
            break false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let s = h.state().strips.iter().find(|s| s.uuid == uuid).unwrap();
    let (capture, peak) = (format!("{:?}", s.capture), s.display.peak[0]);
    let _ = child.kill();
    if !heard && capture.contains("Waiting") {
        eprintln!("pas de sortie audio ou boucle de processus refusée : test sauté");
        return;
    }
    assert!(heard, "son reçu : {capture}, crête {peak}");
    assert_eq!(capture, format!("{:?}", crate::audio::Capture::Live { rate: 48000, channels: 2 }));
    // −66 dBFS joués, mesurés par le vumètre de la tranche.
    assert!((-70.0..-62.0).contains(&peak), "crête {peak} dB");
}

fn window_capture_check(method: i64) {
    use obs_platform::wincap::{Method, test_window};
    if std::env::var(test_window::ENV).is_ok() {
        return;
    }
    obs_platform::screen::per_monitor_dpi();
    let title = format!("obs-rs essai fenêtre {method} {}", std::process::id());
    // Titre (priorité 1) et couleur propres à chaque test : d'autres tests
    // ouvrent en même temps des fenêtres de même classe.
    let rgb: u32 = if method == 2 { 0x1EC850 } else { 0xC8501E };
    let Ok(mut child) = test_window::spawn("ui_tests::fenetre_d_essai_enfant", &title, rgb) else {
        eprintln!("processus enfant impossible : test sauté");
        return;
    };
    let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    let info = obs_platform::capture::WindowInfo { title, class: test_window::CLASS.into(), exe };
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let uuid = "00000000-0000-4000-8000-0000000000d2";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Fenêtre", "uuid": uuid, "id": "window_capture", "versioned_id": "window_capture",
        "settings": {"window": info.encoded(), "cursor": false, "method": method, "priority": 1}
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Fenêtre", "source_uuid": uuid, "id": 3, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        let _ = child.kill();
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    // La fenêtre est cherchée chaque seconde ; puis peinte et copiée.
    let start = std::time::Instant::now();
    let [_, r, g, b] = rgb.to_be_bytes();
    let green =
        |px: &[u8], i: usize| px[i].abs_diff(r) <= 1 && px[i + 1].abs_diff(g) <= 1 && px[i + 2].abs_diff(b) <= 1;
    loop {
        h.run_steps(1);
        let ready = h.state().video.as_ref().unwrap().window_frame(uuid).is_some_and(|(f, _, _)| {
            let obs_platform::screen::Pixels::Rgba8(px) = &f.pixels else { return false };
            green(px, ((f.height / 2 * f.width + f.width / 2) * 4) as usize)
        });
        if ready {
            break;
        }
        if start.elapsed().as_secs() >= 10 {
            let _ = child.kill();
            panic!("fenêtre d'essai jamais capturée");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // Une image de plus : la source est rendue avec sa taille.
    h.run_steps(1);
    let v = h.state().video.as_ref().unwrap();
    let (frame, size, chosen) = v.window_frame(uuid).unwrap();
    let _ = child.kill();
    assert_eq!(chosen, if method == 2 { Method::Wgc } else { Method::BitBlt });
    assert_eq!(size, (frame.width, frame.height), "taille de la zone cliente");
    let obs_platform::screen::Pixels::Rgba8(px) = &frame.pixels else { panic!("image 8 bits attendue") };
    let (w, hgt, img) = v.read(crate::video::Video::OUTPUT).unwrap();
    let (cw, ch) = (w.min(frame.width), hgt.min(frame.height));
    for &(fx, fy) in &[(0.1, 0.1), (0.5, 0.5), (0.9, 0.2), (0.3, 0.8)] {
        let (x, y) = ((cw as f32 * fx) as usize, (ch as f32 * fy) as usize);
        let o = (y * w as usize + x) * 4;
        let f = (y * frame.width as usize + x) * 4;
        assert!(green(px, f), "fond de la fenêtre en ({x}, {y})");
        for c in 0..3 {
            assert!(img[o + c].abs_diff(px[f + c]) <= 1, "pixel ({x}, {y}) canal {c}");
        }
        assert_eq!(img[o + 3], 255, "opaque");
    }
}

/// Source média lue pour de vrai : activée au programme, images rouges
/// puis bleues à leur heure, son dans sa tranche, fin qui efface l'image,
/// Relancer, Pause par sa touche, Arrêter ; raccourcis de la source.
#[test]
fn source_media_lecture_reelle() {
    let Some(dir) = media_fixture(CLIP, serde_json::json!({})) else {
        eprintln!("DLL FFmpeg d'OBS absentes : test sauté");
        return;
    };
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let px = |h: &Harness<'static, App>| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = (24 * w as usize + 32) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    let red = |c: [u8; 3]| c[0] > 200 && c[1] < 50 && c[2] < 50;
    let blue = |c: [u8; 3]| c[0] < 50 && c[1] < 50 && c[2] > 200;
    let state = |h: &Harness<'static, App>| h.state().video.as_ref().unwrap().media_state(CLIP).unwrap();
    use crate::media::MediaState;
    let t0 = std::time::Instant::now();
    wait_for(&mut h, "image rouge", |h| red(px(h)));
    assert_eq!(state(&h), MediaState::Playing);
    let (_, duration) = h.state().video.as_ref().unwrap().media_times(CLIP);
    assert!((990..=1100).contains(&duration), "durée {duration}");
    wait_for(&mut h, "image bleue", |h| blue(px(h)));
    // À sa vitesse : la moitié rouge dure environ une demi-seconde.
    assert!(t0.elapsed().as_millis() >= 350, "{:?}", t0.elapsed());
    // Fin : rien d'affiché (« Ne rien afficher lorsque la lecture se
    // termine »), le fond réapparaît.
    wait_for(&mut h, "fin du média", |h| state(h) == MediaState::Ended);
    wait_for(&mut h, "image effacée", |h| px(h) == [0xD1, 0xD1, 0xD1]);
    // Le son est passé par la tranche du mixeur.
    let strip = h.state().strips.iter().find(|s| s.uuid == CLIP).expect("tranche du média");
    assert!(matches!(strip.capture, crate::audio::Capture::Live { rate: 48000, channels: 2 }), "{:?}", strip.capture);
    // Raccourcis de la source, dans l'ordre d'OBS.
    let hk = h.state().hotkeys.clone();
    let ids = h.state().source_hk.iter().find(|s| s.uuid == CLIP).unwrap().ids.clone();
    let names: Vec<String> = ids.iter().map(|&i| hk.info(i).unwrap().description.to_string()).collect();
    assert_eq!(names, ["Relancer", "Lecture", "Pause", "Arrêter"]);
    // Relancer : rejoue depuis le début.
    h.state()
        .hk_queue
        .lock()
        .unwrap()
        .push(crate::scene_hotkeys::Action::Media { uuid: CLIP.into(), op: crate::scene_hotkeys::MediaOp::Restart });
    wait_for(&mut h, "rouge après Relancer", |h| red(px(h)));
    assert_eq!(state(&h), MediaState::Playing);
    // Pause (F8, lue dans la source) : l'image et la position restent.
    hk.query(|_| false);
    hk.query(|k| k == obs_hotkey::Key::F8);
    hk.query(|_| false);
    wait_for(&mut h, "pause", |h| state(h) == MediaState::Paused);
    let (t1, _) = h.state().video.as_ref().unwrap().media_times(CLIP);
    let c1 = px(&h);
    std::thread::sleep(std::time::Duration::from_millis(600));
    h.run_steps(2);
    assert_eq!(h.state().video.as_ref().unwrap().media_times(CLIP).0, t1);
    assert_eq!(px(&h), c1);
    // Contrôles de la barre de contexte (`MediaControls`) de la source
    // choisie : pas de liste de lecture pour un média, durée affichée.
    h.state_mut().selected = Some(CLIP.into());
    h.run_steps(2);
    assert!(h.query_by_label("Lire le média").is_some());
    assert!(h.query_by_label("Précédent dans la playlist").is_none());
    assert!(h.query_by_label("Widget de Navigation dans le Média").is_some());
    assert!(h.query_by_label("00:00:01").is_some(), "durée affichée");
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Arrêter : rien d'affiché, le bouton devient « Redémarrer ».
    h.get_by_label("Arrêter les médias").click();
    wait_for(&mut h, "arrêt", |h| state(h) == MediaState::Stopped && px(h) == [0xD1, 0xD1, 0xD1]);
    assert_eq!(h.query_all_by_label("--:--:--").count(), 2, "temps et durée effacés");
    h.get_by_label("Redémarrer le média").click();
    wait_for(&mut h, "rouge après Redémarrer", |h| red(px(h)));
    assert!(matches!(state(&h), MediaState::Playing | MediaState::Ended));
    // Arrêter par le raccourci.
    h.state()
        .hk_queue
        .lock()
        .unwrap()
        .push(crate::scene_hotkeys::Action::Media { uuid: CLIP.into(), op: crate::scene_hotkeys::MediaOp::Stop });
    wait_for(&mut h, "arrêt", |h| state(h) == MediaState::Stopped && px(h) == [0xD1, 0xD1, 0xD1]);
}

/// Vidéo de stinger d'une seconde (30 images) en FFV1 avec alpha et un son
/// AAC ; `pixel(x, y)` donne chaque point. `None` sans les DLL FFmpeg.
fn stinger_clip(dir: &Path, name: &str, size: (u32, u32), pixel: impl Fn(u32, u32) -> [u8; 4]) -> Option<String> {
    use obs_platform::encode::{AudioSpec, ColorSpace, Spec, VideoSpec, Writer};
    let bin = crate::encoder_props::obs_bin_dir()?;
    let clip = dir.join(name);
    let spec = Spec {
        url: clip.to_string_lossy().into_owned(),
        format: None,
        muxer: String::new(),
        video: Some(VideoSpec {
            codec: "ffv1".into(),
            width: size.0,
            height: size.1,
            fps: (30, 1),
            options: Vec::new(),
            color: ColorSpace::Bt709,
            full_range: false,
            pix_fmt: "yuva420p".into(),
        }),
        audio: vec![AudioSpec {
            codec: "aac".into(),
            sample_rate: 48000,
            channels: 2,
            bitrate: 160,
            title: String::new(),
            options: Vec::new(),
        }],
    };
    let mut w = Writer::open(&bin, &spec).expect("FFV1 + AAC");
    let mut img = Vec::with_capacity((size.0 * size.1 * 4) as usize);
    for y in 0..size.1 {
        for x in 0..size.0 {
            img.extend_from_slice(&pixel(x, y));
        }
    }
    for f in 0..30 {
        w.video(&img, size.0, size.1, f).unwrap();
    }
    let tone: Vec<f32> = (0..48000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 0.5).collect();
    for k in 0..10 {
        let part = &tone[k * 4800..(k + 1) * 4800];
        w.audio(0, &[part, part], (k * 4800) as i64).unwrap();
    }
    w.finish().unwrap();
    Some(clip.to_string_lossy().replace('\\', "/"))
}

/// Stinger joué pour de vrai : sa vidéo par-dessus le programme, A puis B
/// sous la partie transparente au point de transition (500 ms d'une vidéo
/// d'une seconde : 40 % de 1 250 ms), durée fixe de la vidéo plus 250 ms,
/// son de la vidéo vers les pistes ; puis un cache de piste côte à côte
/// (moitié blanche : la scène d'arrivée, moitié noire : celle de départ).
#[test]
fn stinger_reel() {
    let dir = fixture();
    let green_top = |_: u32, y: u32| if y < 24 { [0u8, 255, 0, 255] } else { [0, 0, 0, 0] };
    let Some(clip) = stinger_clip(&dir, "stinger.mkv", (64, 48), green_top) else {
        eprintln!("DLL FFmpeg d'OBS absentes : test sauté");
        return;
    };
    // Gauche : stinger transparent ; droite : cache blanc en haut, noir en bas.
    let matte = |x: u32, y: u32| {
        if x < 64 {
            [0u8, 0, 0, 0]
        } else if y < 24 {
            [255, 255, 255, 255]
        } else {
            [0, 0, 0, 255]
        }
    };
    let matte_clip = stinger_clip(&dir, "cache.mkv", (128, 48), matte).unwrap();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Bleu", "uuid": "00000000-0000-4000-8000-0000000000b1", "id": "color_source",
        "versioned_id": "color_source_v3", "settings": {"color": 0xFFFF0000u32}
    }));
    json["sources"][1]["settings"]["items"] = serde_json::json!([
        {"name": "Bleu", "source_uuid": "00000000-0000-4000-8000-0000000000b1", "id": 1, "visible": true, "locked": false}
    ]);
    json["transitions"] = serde_json::json!([
        {"name": "Stinger", "id": "obs_stinger_transition", "settings": {"path": clip, "transition_point": 500}},
        {"name": "Cache", "id": "obs_stinger_transition", "settings": {"path": matte_clip, "transition_point": 500,
         "track_matte_enabled": true, "track_matte_layout": 0, "preload": true}}
    ]);
    json["current_transition"] = "Stinger".into();
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let at = |h: &Harness<'static, App>, y: usize| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = (y * w as usize + 960) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    let gray = |c: [u8; 3]| c.iter().all(|&v| v.abs_diff(0xD1) <= 2);
    let green = |c: [u8; 3]| c[0] < 40 && c[1] > 200 && c[2] < 40;
    let blue = |c: [u8; 3]| c[0] < 40 && c[1] < 40 && c[2] > 200;
    assert!(gray(at(&h, 200)) && gray(at(&h, 900)));
    // Vidéos ouvertes au chargement, image d'attente prête (comme OBS).
    std::thread::sleep(std::time::Duration::from_millis(300));
    h.run_steps(1);
    let t0 = std::time::Instant::now();
    h.state_mut().pick_scene("B".into());
    wait_for(&mut h, "vidéo du stinger", |h| green(at(h, 200)));
    assert!(gray(at(&h, 900)), "A sous la vidéo avant le point : {:?}", at(&h, 900));
    wait_for(&mut h, "B au point de transition", |h| blue(at(h, 900)));
    let switch = t0.elapsed().as_millis();
    assert!((380..=900).contains(&switch), "point de transition à {switch} ms");
    assert!(green(at(&h, 200)), "vidéo toujours là : {:?}", at(&h, 200));
    // Son du programme, fondu sortant puis entrant : A s'est tue au point.
    let pa = h.state().video.as_ref().unwrap().program_audio().unwrap();
    let (_, ma, mb) = pa.b.expect("transition en cours");
    assert_eq!(ma, 0.0);
    assert!((0.0..=1.0).contains(&mb), "{mb}");
    // Son de la vidéo dans sa voie vers les pistes.
    let audio = h.state().video.as_ref().unwrap().stinger_audio();
    assert_eq!(audio.len(), 2, "un stinger par transition de la collection");
    let (uuid, _, playing) = audio.iter().find(|a| a.2).cloned().expect("stinger en cours");
    assert!(playing);
    wait_for(&mut h, "son du stinger", |_| crate::audio::feed_format(&uuid) == Some((48000, 2)));
    // Vidéo finie (image effacée) : B ; la transition dure encore jusqu'à
    // 1 250 ms (vidéo + 250 ms).
    wait_for(&mut h, "fin de la vidéo", |h| blue(at(h, 200)));
    wait_for(&mut h, "fin du stinger", |h| !h.state().video.as_ref().unwrap().program_transitioning());
    let total = t0.elapsed().as_millis();
    assert!((1200..=2500).contains(&total), "durée {total} ms");

    // Cache de piste, vidéo préchargée en RAM : de B (bleu) vers A (gris).
    h.state_mut().doc.as_mut().unwrap().set_transition("Cache", 300);
    h.state_mut().refresh();
    h.run_steps(2);
    std::thread::sleep(std::time::Duration::from_millis(300));
    h.run_steps(1);
    h.state_mut().pick_scene("A".into());
    wait_for(&mut h, "cache : arrivée en haut", |h| gray(at(h, 200)));
    assert!(blue(at(&h, 900)), "départ en bas : {:?}", at(&h, 900));
    // Vidéo finie : B directement (`matte_rendered`), puis fin.
    wait_for(&mut h, "fin du cache", |h| gray(at(h, 900)));
    wait_for(&mut h, "fin de la transition", |h| !h.state().video.as_ref().unwrap().program_transitioning());
    assert!(gray(at(&h, 200)) && gray(at(&h, 900)));
}

/// Entrées média par obs-websocket : état, position, actions refusées ou
/// faites, événements de lecture et d'action.
#[test]
fn source_media_par_websocket() {
    use crate::ws_server as ws;
    use serde_json::json;
    // Un autre uuid : les tests tournent en parallèle et l'entrée du son
    // d'une source est rangée par uuid.
    const CLIP2: &str = "00000000-0000-4000-8000-0000000000c7";
    let Some(dir) = media_fixture(CLIP2, json!({"looping": true})) else {
        eprintln!("DLL FFmpeg d'OBS absentes : test sauté");
        return;
    };
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let cfg = ws::Config {
        server_enabled: true,
        server_port: port,
        auth_required: false,
        ipv4_only: true,
        ..ws::Config::default()
    };
    let server = ws::Server::start(&cfg, None).unwrap();
    server.set_ready(true);
    h.state_mut().ws = Some(server);
    let client = std::thread::spawn(move || {
        let mut c = ws_connect(port);
        let _hello = ws_read(&mut c);
        ws_send(&mut c, json!({"op": 1, "d": {"rpcVersion": 1}}));
        let mut seen = Vec::new();
        ws_until(&mut c, 2, &mut seen);
        let req = |c: &mut WsClient, kind: &str, data: serde_json::Value, seen: &mut Vec<serde_json::Value>| {
            seen.clear();
            ws_send(c, json!({"op": 6, "d": {"requestType": kind, "requestId": kind, "requestData": data}}));
            ws_until(c, 7, seen)["d"].clone()
        };
        let input = json!({"inputName": "Clip"});
        let mut status = req(&mut c, "GetMediaInputStatus", input.clone(), &mut seen);
        while status["responseData"]["mediaState"] != "OBS_MEDIA_STATE_PLAYING" {
            std::thread::sleep(std::time::Duration::from_millis(20));
            status = req(&mut c, "GetMediaInputStatus", input.clone(), &mut seen);
        }
        let d = &status["responseData"];
        assert!(d["mediaDuration"].as_i64().is_some_and(|v| (990..=1100).contains(&v)), "{d}");
        assert!(d["mediaCursor"].as_i64().is_some(), "{d}");
        let with = |extra: serde_json::Value| {
            let mut v = input.clone();
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            v
        };
        let r = req(
            &mut c,
            "TriggerMediaInputAction",
            with(json!({"mediaAction": "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_NONE"})),
            &mut seen,
        );
        assert_eq!(r["requestStatus"]["code"], 400);
        let r = req(
            &mut c,
            "TriggerMediaInputAction",
            with(json!({"mediaAction": "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PAUSE"})),
            &mut seen,
        );
        assert_eq!(r["requestStatus"]["code"], 100);
        let e = seen.iter().find(|m| m["op"] == 5 && m["d"]["eventType"] == "MediaInputActionTriggered").cloned();
        let e = e.expect("événement d'action");
        assert_eq!(e["d"]["eventIntent"], 1 << 8);
        assert_eq!(
            e["d"]["eventData"],
            json!({"inputName": "Clip", "inputUuid": CLIP2, "mediaAction": "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PAUSE"})
        );
        let s = req(&mut c, "GetMediaInputStatus", input.clone(), &mut seen);
        assert_eq!(s["responseData"]["mediaState"], "OBS_MEDIA_STATE_PAUSED");
        let r = req(&mut c, "SetMediaInputCursor", with(json!({"mediaCursor": -1})), &mut seen);
        assert_eq!(r["requestStatus"]["code"], 402, "{r}");
        let r = req(&mut c, "SetMediaInputCursor", with(json!({"mediaCursor": 500})), &mut seen);
        assert_eq!(r["requestStatus"]["code"], 100);
        let r = req(&mut c, "OffsetMediaInputCursor", with(json!({"mediaCursorOffset": -10000})), &mut seen);
        assert_eq!(r["requestStatus"]["code"], 100);
        let r = req(
            &mut c,
            "TriggerMediaInputAction",
            with(json!({"mediaAction": "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP"})),
            &mut seen,
        );
        assert_eq!(r["requestStatus"]["code"], 100);
        let s = req(&mut c, "GetMediaInputStatus", input.clone(), &mut seen);
        assert_eq!(
            s["responseData"],
            json!({"mediaState": "OBS_MEDIA_STATE_STOPPED", "mediaDuration": null, "mediaCursor": null})
        );
        let r = req(&mut c, "SetMediaInputCursor", with(json!({"mediaCursor": 0})), &mut seen);
        assert_eq!(r["requestStatus"]["code"], 604);
        // Relancer : `media_restart` puis `media_started`.
        let r = req(
            &mut c,
            "TriggerMediaInputAction",
            with(json!({"mediaAction": "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_RESTART"})),
            &mut seen,
        );
        assert_eq!(r["requestStatus"]["code"], 100);
        let kinds: Vec<String> =
            seen.iter().filter(|m| m["op"] == 5).map(|m| m["d"]["eventType"].as_str().unwrap().to_owned()).collect();
        assert!(kinds.contains(&"MediaInputPlaybackStarted".to_owned()), "{kinds:?}");
        assert!(kinds.contains(&"MediaInputActionTriggered".to_owned()), "{kinds:?}");
        // Une entrée qui n'est pas un média : état « aucun ».
        let s = req(&mut c, "GetMediaInputStatus", json!({"inputName": "Fond"}), &mut seen);
        assert_eq!(s["responseData"]["mediaState"], "OBS_MEDIA_STATE_NONE");
        c.close(None).ok();
    });
    let start = std::time::Instant::now();
    while !client.is_finished() {
        assert!(start.elapsed().as_secs() < 30, "client bloqué");
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    client.join().unwrap();
}

/// Filtres vidéo dans le rendu : rognage puis correction des couleurs
/// (couleur ajoutée), un défilement désactivé ignoré ; même rendu dans
/// l'aperçu de la fenêtre des filtres, taille filtrée pour la sélection.
#[test]
fn filtres_video_dans_le_rendu() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let uuid = "00000000-0000-4000-8000-0000000000ca";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Carré", "uuid": uuid, "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100},
        "filters": [
            {"name": "Rogner", "uuid": "00000000-0000-4000-8000-0000000000cb", "id": "crop_filter",
             "versioned_id": "crop_filter", "settings": {"left": 50}},
            {"name": "Couleur", "uuid": "00000000-0000-4000-8000-0000000000cc", "id": "color_filter",
             "versioned_id": "color_filter_v2", "settings": {"color_add": 0x00FF_0000}},
            {"name": "Défilement", "uuid": "00000000-0000-4000-8000-0000000000cd", "id": "scroll_filter",
             "versioned_id": "scroll_filter", "enabled": false, "settings": {"speed_x": 500.0}}
        ]
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Carré", "source_uuid": uuid, "id": 4, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(3);
    let px = |h: &Harness<'static, App>, key: &str, x: usize, y: usize| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(key).unwrap();
        let i = (y * w as usize + x) * 4;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    let out = crate::video::Video::OUTPUT;
    // Moitié droite du carré rouge, dessinée sur 50 × 100, plus du bleu.
    assert_eq!(px(&h, out, 25, 50), [255, 0, 255, 255]);
    assert_eq!(px(&h, out, 49, 99), [255, 0, 255, 255]);
    assert_eq!(px(&h, out, 75, 50), [0xD1, 0xD1, 0xD1, 255], "rogné : le fond");
    assert_eq!(h.state().video.as_ref().unwrap().sizes().get(uuid), Some(&(50, 100)));
    // Fenêtre des filtres : la source filtrée en aperçu.
    h.state_mut().open_filters(uuid);
    h.run_steps(2);
    let key = format!("source:{uuid}");
    let (w, hh, _) = h.state().video.as_ref().unwrap().read(&key).expect("aperçu rendu");
    assert_eq!((w, hh), (50, 100));
    assert_eq!(px(&h, &key, 10, 10), [255, 0, 255, 255]);
}

/// Filtre « User-defined shader » (obs-shaderfilter) rendu : un shader
/// écrit dans les réglages qui inverse les couleurs, puis, avec les
/// exemples livrés avec le plugin, coins arrondis et ombre portée dans des
/// marges ajoutées (`expand_right`, `expand_bottom`).
#[test]
fn filtre_shader_reel() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let examples = crate::shader_filter::data_dir().map(|d| d.join("examples").to_string_lossy().replace('\\', "/"));
    let invert = "float4 mainImage(VertData v_in) : TARGET\n{\n\tfloat4 c = image.Sample(textureSampler, v_in.uv);\n\treturn float4(1.0 - c.rgb, c.a);\n}\n";
    let a = "00000000-0000-4000-8000-0000000005a1";
    let b = "00000000-0000-4000-8000-0000000005b1";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Inversé", "uuid": a, "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 50},
        "filters": [
            {"name": "Inverser", "uuid": "00000000-0000-4000-8000-0000000005a2", "id": "shader_filter",
             "versioned_id": "shader_filter", "settings": {"shader_text": invert}}
        ]
    }));
    let mut filters = Vec::new();
    if let Some(ex) = &examples {
        filters.push(serde_json::json!(
            {"name": "Coins", "uuid": "00000000-0000-4000-8000-0000000005b2", "id": "shader_filter",
             "versioned_id": "shader_filter", "settings": {"from_file": true,
             "shader_file_name": format!("{ex}/rounded_rect_per_corner.shader"),
             "corner_radius_tl": 40, "corner_radius_tr": 40, "corner_radius_br": 40, "corner_radius_bl": 40}}));
        filters.push(serde_json::json!(
            {"name": "Ombre", "uuid": "00000000-0000-4000-8000-0000000005b3", "id": "shader_filter",
             "versioned_id": "shader_filter", "settings": {"from_file": true,
             "shader_file_name": format!("{ex}/drop_shadow.shader"), "expand_right": 20, "expand_bottom": 20,
             "shadow_offset_x": 10, "shadow_offset_y": 10, "shadow_blur_size": 0, "shadow_color": 0xFF00_0000u32}}));
    }
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Carte", "uuid": b, "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 200, "height": 100},
        "filters": filters
    }));
    let items = json["sources"][0]["settings"]["items"].as_array_mut().unwrap();
    items.push(serde_json::json!({"name": "Inversé", "source_uuid": a, "id": 7, "visible": true, "locked": false,
        "pos": {"x": 300.0, "y": 0.0}}));
    items.push(serde_json::json!({"name": "Carte", "source_uuid": b, "id": 8, "visible": true, "locked": false,
        "pos": {"x": 0.0, "y": 200.0}}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(4);
    let (w, hh, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
    let px = |x: usize, y: usize| {
        let i = (y * w as usize + x) * 4;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        image::RgbaImage::from_raw(w, hh, img.clone()).unwrap().save(p).unwrap();
    }
    // Rouge inversé : cyan.
    assert_eq!(px(310, 10), [0, 255, 255, 255]);
    assert_eq!(px(399, 49), [0, 255, 255, 255]);
    let Some(_) = examples else { return };
    let sizes = h.state().video.as_ref().unwrap().sizes().clone();
    assert_eq!(sizes.get(b), Some(&(220, 120)), "marges de l'ombre");
    // Coin arrondi : le fond ; centre : rouge ; ombre noire décalée de
    // 10 pixels sous le bord bas.
    assert_eq!(px(2, 202), [0xD1, 0xD1, 0xD1, 255], "coin arrondi");
    assert_eq!(px(100, 250), [255, 0, 0, 255]);
    assert_eq!(px(150, 305), [0, 0, 0, 255], "ombre");
    assert_eq!(px(5, 305), [0xD1, 0xD1, 0xD1, 255], "pas d'ombre à gauche du décalage");
    // Fenêtre des filtres : réglages tirés des annotations du shader.
    h.state_mut().open_filters(b);
    h.run_steps(3);
    for l in ["Corner radius top left", "Border thickness", "alpha cut off", "Reload effect", "Shader text file"] {
        assert!(h.query_all_by_label_contains(l).next().is_some(), "{l}");
    }
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
}

/// Transition « User-defined shader » (obs-shaderfilter) au programme : le
/// shader par défaut (mélange de A et B, puis `convert_linear`), puis un
/// shader écrit dans les réglages qui balaie de gauche à droite avec
/// `transition_time`, `image_a` et `image_b`.
#[test]
fn transition_shader_reelle() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let wipe = "uniform texture2d image_a;\nuniform texture2d image_b;\nuniform float transition_time = 0.5;\n\
        uniform bool convert_linear = true;\n\
        float4 mainImage(VertData v_in) : TARGET\n{\n\
        \tfloat4 rgba = v_in.uv.x < transition_time ? image_b.Sample(textureSampler, v_in.uv) : image_a.Sample(textureSampler, v_in.uv);\n\
        \tif (convert_linear)\n\t\trgba.rgb = srgb_nonlinear_to_linear(rgba.rgb);\n\treturn rgba;\n}\n";
    json["transitions"] = serde_json::json!([
        {"name": "Shader", "id": "shader_transition", "settings": {}},
        {"name": "Balayage", "id": "shader_transition", "settings": {"shader_text": wipe}}
    ]);
    json["current_transition"] = "Shader".into();
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let read = |h: &Harness<'static, App>, x: u32, y: u32| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    assert_eq!(read(&h, 960, 540), [0xD1, 0xD1, 0xD1, 255]);
    // Shader par défaut, A (gris) vers B (vide) : à mi-course, mélange des
    // valeurs sRGB avec le transparent, comme le fondu d'OBS.
    h.state_mut().doc.as_mut().unwrap().set_transition("Shader", 10_000);
    h.state_mut().refresh();
    h.state_mut().pick_scene("B".into());
    h.run_steps(1);
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(5));
    h.run_steps(1);
    let mid = read(&h, 960, 540);
    assert!(mid.iter().zip([105u8, 105, 105, 128]).all(|(a, b)| a.abs_diff(b) <= 6), "{mid:?}");
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(6));
    h.run_steps(1);
    assert_eq!(read(&h, 960, 540), [0, 0, 0, 0]);
    // Balayage de B (vide) vers A (gris) : la partie gauche montre déjà A
    // (`uv.x < transition_time`), la droite encore B.
    h.state_mut().doc.as_mut().unwrap().set_transition("Balayage", 10_000);
    h.state_mut().refresh();
    h.state_mut().pick_scene("A".into());
    h.run_steps(1);
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(5));
    h.run_steps(1);
    assert_eq!(read(&h, 100, 540), [0xD1, 0xD1, 0xD1, 255], "gauche : A");
    assert_eq!(read(&h, 1800, 540), [0, 0, 0, 0], "droite : encore B");
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        let (w, hh, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        image::RgbaImage::from_raw(w, hh, img).unwrap().save(p).unwrap();
    }
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(6));
    h.run_steps(1);
    assert_eq!(read(&h, 1800, 540), [0xD1, 0xD1, 0xD1, 255]);
    // Réglages : ceux du filtre sans les marges ni les paramètres que la
    // transition pose elle-même.
    let mut s = obs_data::Data::new();
    crate::props_transitions::defaults("shader_transition", &mut s);
    let p = crate::props_transitions::properties("shader_transition", &s).unwrap();
    assert!(p.get("shader_text").is_some() && p.get("from_file").is_some());
    assert!(p.get("expand_left").is_none() && p.get("transition_time").is_none() && p.get("image_a").is_none());
    assert!(crate::props_transitions::configurable("shader_transition"));
}

/// Filtre shader qui lit l'image précédente : `previous_output` (le rouge
/// monte de 0,25 par image jusqu'au plein) et `previous_image` (l'entrée
/// de l'image précédente).
#[test]
fn filtre_shader_image_precedente() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let trace = "uniform texture2d previous_output;\nfloat4 mainImage(VertData v_in) : TARGET\n{\n\
        \tfloat4 p = previous_output.Sample(textureSampler, v_in.uv);\n\
        \treturn float4(min(p.r + 0.25, 1.0), 0.0, 0.0, 1.0);\n}\n";
    let delayed = "uniform texture2d previous_image;\nfloat4 mainImage(VertData v_in) : TARGET\n{\n\
        \treturn previous_image.Sample(textureSampler, v_in.uv);\n}\n";
    for (k, (name, shader, color, x)) in
        [("Trace", trace, 0xFF00_00FFu32, 600.0), ("Retard", delayed, 0xFF00_FF00, 800.0)].into_iter().enumerate()
    {
        let uuid = format!("00000000-0000-4000-8000-0000000006{k}1");
        json["sources"].as_array_mut().unwrap().push(serde_json::json!({
            "name": name, "uuid": uuid, "id": "color_source", "versioned_id": "color_source_v3",
            "settings": {"color": color, "width": 100, "height": 50},
            "filters": [{"name": "Shader", "uuid": format!("00000000-0000-4000-8000-0000000006{k}2"),
                "id": "shader_filter", "versioned_id": "shader_filter", "settings": {"shader_text": shader}}]
        }));
        json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!({
            "name": name, "source_uuid": uuid, "id": 20 + k, "visible": true, "locked": false,
            "pos": {"x": x, "y": 0.0}}));
    }
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    let out = crate::video::Video::OUTPUT;
    let read = |h: &Harness<'static, App>, x: u32, y: u32| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    h.run_steps(1);
    let first = read(&h, 650, 25);
    let steps = [64u8, 128, 191, 255];
    assert!(steps.iter().any(|s| s.abs_diff(first[0]) <= 1) && first[1..] == [0, 0, 255], "{first:?}");
    h.run_steps(1);
    let second = read(&h, 650, 25);
    assert!(second[0] > first[0] || second[0] == 255, "{first:?} puis {second:?}");
    h.run_steps(6);
    assert_eq!(read(&h, 650, 25), [255, 0, 0, 255], "plein après quatre images");
    assert_eq!(read(&h, 850, 25), [0, 255, 0, 255], "entrée de l'image précédente");
}

/// Filtre « Move Source » sur la scène A : son raccourci « Glisser »
/// (inscrit sur la scène, avec « Glisser Hold ») fait glisser Carré de
/// (100, 700) à (500, 700) en 10 s ; le filtre est activé pendant le
/// mouvement puis désactivé, sans étape d'annulation.
#[test]
fn filtre_move_source_reel() {
    const F: &str = "00000000-0000-4000-8000-000000000911";
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Carré", "uuid": "00000000-0000-4000-8000-000000000901", "id": "color_source",
        "versioned_id": "color_source_v3", "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100}
    }));
    let sc = json["sources"].as_array_mut().unwrap().iter_mut().find(|s| s["name"] == "A").unwrap();
    sc["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Carré", "source_uuid": "00000000-0000-4000-8000-000000000901", "id": 3, "visible": true,
        "locked": false, "pos": {"x": 100.0, "y": 700.0}}));
    sc["settings"]["id_counter"] = 3.into();
    sc["filters"] = serde_json::json!([{
        "name": "Glisser", "uuid": F, "id": "move_source_filter", "versioned_id": "move_source_filter",
        "enabled": false, "settings": {"source": "Carré", "duration": 10000, "easing_match": 0,
        "pos": {"x": 500.0, "x_sign": " ", "y": 700.0, "y_sign": " "},
        "scale": {"x": 1.0, "x_sign": " ", "y": 1.0, "y_sign": " "}}
    }]);
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let read = |h: &Harness<'static, App>, x: u32, y: u32| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    let enabled = |h: &Harness<'static, App>| {
        let l = h.state().loaded.as_ref().unwrap();
        l.sources.iter().find(|s| s.name == "A").unwrap().filters[0].enabled
    };
    const RED: [u8; 4] = [255, 0, 0, 255];
    // Fond de la scène A, sous Carré.
    const GREY: [u8; 4] = [0xD1, 0xD1, 0xD1, 255];
    assert_eq!(read(&h, 150, 750), RED);
    assert!(!enabled(&h));
    // Le texte de la transformation est écrit au chargement.
    let text = h.state().loaded.as_ref().unwrap().sources.iter().find(|s| s.name == "A").unwrap().filters[0]
        .settings
        .get_string("transform_text")
        .to_owned();
    assert!(text.starts_with("pos: x 500.0 y 700.0"), "{text}");
    let hk = h.state().hotkeys.clone();
    let names: Vec<String> = hk.hotkeys().iter().map(|i| i.name.to_string()).collect();
    assert!(names.iter().any(|n| n == "Glisser") && names.iter().any(|n| n == "Glisser Hold"), "{names:?}");
    let undo = h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned);
    let id = hk.hotkeys().iter().find(|i| i.name == "Glisser").unwrap().id;
    hk.trigger_routed_callback(id, true);
    h.run_steps(2);
    assert!(enabled(&h), "activé pendant le mouvement");
    h.state_mut().move_filters_tick(5.0);
    h.run_steps(1);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        let (w, hh, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        image::RgbaImage::from_raw(w, hh, img).unwrap().save(p).unwrap();
    }
    // Un peu plus de la moitié (les images du test comptent aussi) :
    // Carré entre (300, 700) et (330, 700).
    assert_eq!(read(&h, 360, 750), RED, "Carré à mi-chemin");
    assert_eq!(read(&h, 150, 750), GREY, "Carré a quitté sa place");
    assert_eq!(read(&h, 470, 750), GREY);
    h.state_mut().move_filters_tick(6.0);
    h.run_steps(1);
    assert_eq!(read(&h, 550, 750), RED, "arrivé");
    assert_eq!(read(&h, 360, 750), GREY);
    assert!(!enabled(&h), "désactivé à la fin");
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned), undo, "sans étape d'annulation");
}

/// Filtre « Move Value » posé sur Carré (une source couleur, pas une
/// scène) : son raccourci « Teinte », inscrit sur Carré, fait passer sa
/// couleur du rouge au vert en 10 s, mélangée en lumière linéaire ; le
/// filtre est activé pendant le mouvement, sans étape d'annulation.
#[test]
fn filtre_move_value_reel() {
    const F: &str = "00000000-0000-4000-8000-000000000912";
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Carré", "uuid": "00000000-0000-4000-8000-000000000901", "id": "color_source",
        "versioned_id": "color_source_v3", "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100},
        "filters": [{
            "name": "Teinte", "uuid": F, "id": "move_value_filter", "versioned_id": "move_value_filter",
            "enabled": false, "settings": {"setting_name": "color", "value_type": 5,
            "setting_color_alpha": 0xFF00_FF00u32, "duration": 10000, "easing_match": 0}
        }]
    }));
    let sc = json["sources"].as_array_mut().unwrap().iter_mut().find(|s| s["name"] == "A").unwrap();
    sc["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Carré", "source_uuid": "00000000-0000-4000-8000-000000000901", "id": 3, "visible": true,
        "locked": false, "pos": {"x": 100.0, "y": 700.0}}));
    sc["settings"]["id_counter"] = 3.into();
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let read = |h: &Harness<'static, App>, x: u32, y: u32| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    let carre = |h: &Harness<'static, App>| {
        let l = h.state().loaded.as_ref().unwrap();
        l.sources.iter().find(|s| s.name == "Carré").unwrap().clone()
    };
    assert_eq!(read(&h, 150, 750), [255, 0, 0, 255]);
    // Raccourcis inscrits sur Carré, rangés avec ses autres raccourcis.
    let hk = h.state().hotkeys.clone();
    let names: Vec<String> = hk.hotkeys().iter().map(|i| i.name.to_string()).collect();
    assert!(names.iter().any(|n| n == "Teinte") && names.iter().any(|n| n == "Teinte Hold"), "{names:?}");
    assert!(h.state().source_hk.iter().any(|s| s.name == "Carré" && s.ids.len() == 2));
    let undo = h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned);
    let id = hk.hotkeys().iter().find(|i| i.name == "Teinte").unwrap().id;
    hk.trigger_routed_callback(id, true);
    h.run_steps(2);
    assert!(carre(&h).filters[0].enabled, "activé pendant le mouvement");
    h.state_mut().move_filters_tick(5.0);
    h.run_steps(1);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        let (w, hh, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        image::RgbaImage::from_raw(w, hh, img).unwrap().save(p).unwrap();
    }
    // Un peu plus de la moitié : rouge et vert à mi-course en lumière
    // linéaire (0xBC en sRGB), sans bleu.
    let [r, g, b, a] = read(&h, 150, 750);
    assert!((170..=200).contains(&r) && (180..=205).contains(&g) && b == 0 && a == 255, "{r} {g} {b} {a}");
    h.state_mut().move_filters_tick(6.0);
    h.run_steps(1);
    assert_eq!(read(&h, 150, 750), [0, 255, 0, 255], "arrivé au vert");
    assert_eq!(carre(&h).settings.get_int("color"), 0xFF00_FF00);
    assert!(!carre(&h).filters[0].enabled, "désactivé à la fin");
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned), undo, "sans étape d'annulation");
}

/// Filtres « Move Action » sur la scène A. « Action », lancé par son
/// raccourci, met Carré au vert au départ et prend une capture d'écran de
/// la sortie à la fin (PNG dans le dossier des enregistrements, message
/// et dernière capture). « Cacher », lancé par une vraie touche (routée
/// comme dans OBS), cache Carré. Rien ne crée d'étape d'annulation.
#[test]
fn filtre_move_action_reel() {
    use obs_hotkey::{Key, KeyCombination};
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    let shots = dir.join("captures");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::create_dir_all(&shots).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        format!(
            "[General]
Name=Essai

[Output]
Mode=Simple
FilenameFormatting=Sortie

[SimpleOutput]
FilePath={}
",
            shots.to_string_lossy().replace('\\', "/")
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]
SceneCollection=Essai
SceneCollectionFile=Essai
Profile=Essai
ProfileDir=Essai
",
    )
    .unwrap();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Carré", "uuid": "00000000-0000-4000-8000-000000000901", "id": "color_source",
        "versioned_id": "color_source_v3", "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100}
    }));
    let sc = json["sources"].as_array_mut().unwrap().iter_mut().find(|s| s["name"] == "A").unwrap();
    sc["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Carré", "source_uuid": "00000000-0000-4000-8000-000000000901", "id": 3, "visible": true,
        "locked": false, "pos": {"x": 100.0, "y": 700.0}}));
    sc["settings"]["id_counter"] = 3.into();
    sc["filters"] = serde_json::json!([
        {"name": "Action", "uuid": "00000000-0000-4000-8000-000000000a01", "id": "move_action_filter",
         "versioned_id": "move_action_filter", "enabled": false, "settings": {
            "duration": 1000, "action": 8, "source": "Carré", "setting": "color", "setting_type": 7,
            "value_color": 0xFF00_FF00u32, "end_action": 1, "end_frontend_action": 14}},
        {"name": "Cacher", "uuid": "00000000-0000-4000-8000-000000000a02", "id": "move_action_filter",
         "versioned_id": "move_action_filter", "enabled": false, "settings": {
            "duration": 0, "action": 3, "scene": "A", "sceneitem": "Carré", "enable": 1}}
    ]);
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let read = |h: &Harness<'static, App>, x: u32, y: u32| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    assert_eq!(read(&h, 150, 750), [255, 0, 0, 255]);
    let undo = h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned);
    let hk = h.state().hotkeys.clone();
    let id = |n: &str| hk.hotkeys().iter().find(|i| i.name == n).unwrap().id;
    hk.trigger_routed_callback(id("Action"), true);
    h.run_steps(2);
    assert_eq!(read(&h, 150, 750), [0, 255, 0, 255], "vert dès le départ");
    assert!(h.state().move_filters.list.iter().any(|f| f.base.filter_name == "Action" && f.base.moving));
    h.state_mut().move_filters_tick(1.0);
    let shot = shots.join("Screenshot Sortie.png");
    for _ in 0..40 {
        if h.state().last_screenshot.is_some() {
            break;
        }
        h.run_steps(1);
    }
    assert_eq!(h.state().last_screenshot.as_deref().map(std::path::Path::new), Some(shot.as_path()));
    let img = image::open(&shot).unwrap().to_rgb8();
    assert_eq!((img.width(), img.height()), (1920, 1080));
    assert_eq!(img.get_pixel(150, 750).0, [0, 255, 0], "la capture montre le programme");
    // « Cacher » : sa touche passe par le fil des raccourcis, routée vers
    // l'interface (`HotkeyTriggered`, `ProcessHotkey`).
    let f13 = KeyCombination::new(0, Key::from_name("OBS_KEY_F13"));
    hk.load_bindings(id("Cacher"), &[f13]);
    hk.inject_event(f13, true);
    assert!(!h.state().hk_routed.lock().unwrap().is_empty(), "routé, pas appelé sur ce fil");
    h.run_steps(3);
    hk.inject_event(f13, false);
    let l = h.state().loaded.as_ref().unwrap();
    let a = l.scenes.iter().find(|(s, _)| s.name == "A").unwrap();
    assert!(!a.1.items.iter().find(|i| i.id == 3).unwrap().visible);
    assert_ne!(read(&h, 150, 750), [0, 255, 0, 255], "caché");
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        std::fs::copy(&shot, p).unwrap();
    }
    // « Capture d'écran de la source sélectionnée » : Carré seul, à sa
    // taille, même caché dans la scène ; puis la scène B par son menu.
    h.state_mut().selected = Some("00000000-0000-4000-8000-000000000901".into());
    hk.trigger_routed_callback(id("OBSBasic.SelectedSourceScreenshot"), true);
    let wait = |h: &mut Harness<'static, App>, before: &std::path::Path| {
        for _ in 0..40 {
            if h.state().last_screenshot.as_deref().is_some_and(|p| std::path::Path::new(p) != before) {
                break;
            }
            h.run_steps(1);
        }
        std::path::PathBuf::from(h.state().last_screenshot.clone().unwrap())
    };
    let source_shot = wait(&mut h, &shot);
    assert_ne!(source_shot, shot, "nouveau fichier, l'ancien n'est pas écrasé");
    let img = image::open(&source_shot).unwrap().to_rgb8();
    assert_eq!((img.width(), img.height()), (100, 100));
    assert_eq!(img.get_pixel(50, 50).0, [0, 255, 0]);
    let b = h.state().loaded.as_ref().unwrap().scenes.iter().find(|(s, _)| s.name == "B").unwrap().0.uuid.clone();
    h.state_mut().run(crate::edit::Cmd::Screenshot(Some(b)));
    let scene_shot = wait(&mut h, &source_shot);
    let img = image::open(&scene_shot).unwrap().to_rgb8();
    assert_eq!((img.width(), img.height()), (1920, 1080));
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned), undo, "sans étape d'annulation");
}

/// Transition Move (Exeldro) au programme, de A vers B : Carré, dans les
/// deux scènes, glisse de sa place dans A à sa place dans B ; Fond, seul
/// dans A, part vers le bord droit en rétrécissant. Puis Move en
/// transition d'affichage de Carré : il entre par la gauche de sa propre
/// boîte en grandissant.
#[test]
fn transition_move_reelle() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Carré", "uuid": "00000000-0000-4000-8000-000000000901", "id": "color_source",
        "versioned_id": "color_source_v3", "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100}
    }));
    for (scene, id, x, y) in [("A", 3, 100.0, 700.0), ("B", 1, 300.0, 900.0)] {
        let sc = json["sources"].as_array_mut().unwrap().iter_mut().find(|s| s["name"] == scene).unwrap();
        sc["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!({
            "name": "Carré", "source_uuid": "00000000-0000-4000-8000-000000000901", "id": id, "visible": true,
            "locked": false, "pos": {"x": x, "y": y}}));
        sc["settings"]["id_counter"] = id.into();
    }
    json["transitions"] = serde_json::json!([{"name": "Déplacement", "id": "move_transition", "settings": {}}]);
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let read = |h: &Harness<'static, App>, x: u32, y: u32| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    const RED: [u8; 4] = [255, 0, 0, 255];
    const NONE: [u8; 4] = [0, 0, 0, 0];
    assert_eq!(read(&h, 150, 750), RED);
    h.state_mut().doc.as_mut().unwrap().set_transition("Déplacement", 10_000);
    h.state_mut().refresh();
    h.state_mut().pick_scene("B".into());
    h.run_steps(1);
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(5));
    h.run_steps(1);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        let (w, hh, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        image::RgbaImage::from_raw(w, hh, img).unwrap().save(p).unwrap();
    }
    // Mi-course (accélération cubique : 50 %) : Carré en (200, 800),
    // Fond réduit de moitié en (960, 270).
    assert_eq!(read(&h, 250, 850), RED, "Carré à mi-chemin");
    assert_eq!(read(&h, 150, 750), NONE, "Carré a quitté sa place dans A");
    assert_eq!(read(&h, 1440, 540), [0xD1, 0xD1, 0xD1, 255], "Fond réduit");
    assert_eq!(read(&h, 500, 540), NONE, "Fond parti de la gauche");
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(6));
    h.run_steps(1);
    assert_eq!(read(&h, 350, 950), RED);
    assert_eq!(read(&h, 960, 540), NONE);

    // Move en transition d'affichage de Carré dans B (10 s).
    let set_visible = |h: &mut Harness<'static, App>, visible: bool| {
        h.state_mut().doc.as_mut().unwrap().edit_scene_quiet("B", |sc| {
            let it = sc.items.iter_mut().find(|i| i.id == 1).unwrap();
            it.visible = visible;
            it.show_transition = obs_scene::ItemTransition {
                transition: Some(obs_scene::TransitionRef {
                    id: "move_transition".into(),
                    versioned_id: "move_transition".into(),
                    name: "Move".into(),
                    settings: obs_data::Data::new(),
                }),
                duration: 10_000,
            };
        });
        h.state_mut().refresh();
        h.run_steps(1);
    };
    set_visible(&mut h, false);
    assert_eq!(read(&h, 350, 950), NONE);
    set_visible(&mut h, true);
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(5));
    h.run_steps(1);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        let (w, hh, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        image::RgbaImage::from_raw(w, hh, img).unwrap().save(p).unwrap();
    }
    // Depuis (0, 50) de sa boîte vers (0, 0), zoom de 0 à 1 : à
    // mi-course, 50 × 50 en (0, 25) de la boîte.
    assert_eq!(read(&h, 325, 950), RED);
    assert_eq!(read(&h, 375, 950), NONE);
    assert_eq!(read(&h, 325, 910), NONE);
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_secs(6));
    h.run_steps(1);
    assert_eq!(read(&h, 375, 950), RED);
}

/// Filtre shader écrit pour Direct3D : condition flottante, scalaire
/// rangé dans un vecteur, `float4 + float3` et `lerp(float3, float4, f)`
/// tronqués, `clamp` aux tailles mêlées, constante locale en taille de
/// tableau. Valeurs attendues calculées selon les règles de HLSL (le même
/// code passe `fxc` avec les avertissements de troncature).
#[test]
fn filtre_shader_conversions_hlsl() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let shader = "float4 mainImage(VertData v_in) : TARGET\n{\n\
        \tfloat4 c = image.Sample(textureSampler, v_in.uv);\n\
        \tfloat k = 0.5;\n\
        \tfloat4 x;\n\
        \tx = k * 0.5;\n\
        \tfloat3 light = float3(0.0, 0.5, 0.0);\n\
        \tfloat3 m = lerp(light, c, 0.5);\n\
        \tconst int n = 2;\n\
        \tfloat t[n];\n\
        \tt[0] = 0.0;\n\
        \tt[1] = m.r;\n\
        \tif (k) { x.b = t[1]; }\n\
        \tfloat2 u = clamp(float2(0.9, 0.1), float2(0.0, 0.2), 0.5);\n\
        \tfloat4 r = float4(c + light, 1.0);\n\
        \treturn float4(r.g * m.r, u.y + m.g, x.b - x.r, 1.0);\n}\n";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Conversions", "uuid": "00000000-0000-4000-8000-000000000801", "id": "color_source",
        "versioned_id": "color_source_v3", "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 50},
        "filters": [{"name": "Shader", "uuid": "00000000-0000-4000-8000-000000000802",
            "id": "shader_filter", "versioned_id": "shader_filter", "settings": {"shader_text": shader}}]
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Conversions", "source_uuid": "00000000-0000-4000-8000-000000000801", "id": 30, "visible": true,
        "locked": false, "pos": {"x": 600.0, "y": 0.0}}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
    let i = ((25 * w + 650) * 4) as usize;
    let px = [img[i], img[i + 1], img[i + 2], img[i + 3]];
    // (1·0,5 ; 0,2 + 0,25 ; 0,5 − 0,25 ; 1) = (0,25 ; 0,45 ; 0,25 ; 1).
    let want = [64u8, 115, 64, 255];
    assert!(px.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1), "{px:?} au lieu de {want:?}");
}

/// Filtre shader qui lit `audio_peak` et `audio_magnitude` : vumètre de la
/// source choisie dans « Audio source » (niveaux posés à -30 et -45 dB,
/// sans capter de vrai son), ramenés entre -60 dB et 0 comme le plugin.
#[test]
fn filtre_shader_audio() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let shader = "uniform float audio_peak;\nuniform float audio_magnitude;\n\
        float4 mainImage(VertData v_in) : TARGET\n{\n\treturn float4(audio_peak, audio_magnitude, 0.0, 1.0);\n}\n";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Son", "uuid": "00000000-0000-4000-8000-000000000701", "id": "ffmpeg_source",
        "versioned_id": "ffmpeg_source", "settings": {}
    }));
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Vu", "uuid": "00000000-0000-4000-8000-000000000702", "id": "color_source",
        "versioned_id": "color_source_v3", "settings": {"color": 0xFFFF_FFFFu32, "width": 100, "height": 50},
        "filters": [{"name": "Shader", "uuid": "00000000-0000-4000-8000-000000000703", "id": "shader_filter",
            "versioned_id": "shader_filter", "settings": {"shader_text": shader, "audio_source": "Son"}}]
    }));
    let items = json["sources"][0]["settings"]["items"].as_array_mut().unwrap();
    items.push(serde_json::json!({"name": "Son", "source_uuid": "00000000-0000-4000-8000-000000000701", "id": 30,
        "visible": true, "locked": false}));
    items.push(serde_json::json!({"name": "Vu", "source_uuid": "00000000-0000-4000-8000-000000000702", "id": 31,
        "visible": true, "locked": false, "pos": {"x": 1000.0, "y": 0.0}}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let read = |h: &Harness<'static, App>, x: u32, y: u32| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    // Rien reçu encore : 0.
    assert_eq!(read(&h, 1050, 25), [0, 0, 0, 255]);
    let ctl = h.state().audio_ctl.iter().find(|c| c.name == "Son").expect("vumètre de « Son »");
    let n = obs_audio::MAX_AUDIO_CHANNELS;
    let mut peak = vec![f32::NEG_INFINITY; n];
    let mut magnitude = vec![f32::NEG_INFINITY; n];
    peak[1] = -30.0;
    magnitude[0] = -45.0;
    ctl.meter.lock().unwrap().latest = Some(obs_audio::Levels {
        peak: peak.try_into().unwrap(),
        magnitude: magnitude.try_into().unwrap(),
        input_peak: [f32::NEG_INFINITY; obs_audio::MAX_AUDIO_CHANNELS],
    });
    h.run_steps(2);
    let px = read(&h, 1050, 25);
    assert!(px[0].abs_diff(128) <= 1 && px[1].abs_diff(64) <= 1 && px[2..] == [0, 255], "{px:?}");
    // « Audio source » : « None » puis les sources avec du son.
    let l = h.state().loaded.as_ref().unwrap();
    let mut s = obs_data::Data::new();
    s.set_string("shader_text", shader);
    crate::shader_filter::defaults(&mut s);
    let mut p = obs_properties::Properties::new();
    crate::shader_filter::properties(&mut p, &s, &crate::shader_filter::enum_sources(l));
    let list = p.get("audio_source").expect("liste « Audio source »");
    let names: Vec<String> =
        list.list().unwrap().items.iter().map(|i| i.name.as_deref().unwrap_or_default().to_owned()).collect();
    assert_eq!(names.first().map(String::as_str), Some("None"));
    assert!(names.iter().any(|n| n == "Son") && !names.iter().any(|n| n == "Vu"), "{names:?}");
}

/// Filtre shader avec un GIF animé en paramètre texture : l'image suit
/// l'animation (`gs_image_file_tick`), rouge puis bleu toutes les 100 ms.
#[test]
fn filtre_shader_gif_anime() {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Frame, RgbaImage};
    let dir = fixture();
    let gif = dir.join("anim.gif");
    {
        let mut enc = GifEncoder::new(std::fs::File::create(&gif).unwrap());
        enc.set_repeat(Repeat::Infinite).unwrap();
        for c in [[255u8, 0, 0, 255], [0, 0, 255, 255]] {
            let img = RgbaImage::from_pixel(8, 8, image::Rgba(c));
            enc.encode_frame(Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(100, 1))).unwrap();
        }
    }
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let shader = "uniform texture2d anim;\nfloat4 mainImage(VertData v_in) : TARGET\n{\n\
        \treturn anim.Sample(textureSampler, v_in.uv);\n}\n";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Gif", "uuid": "00000000-0000-4000-8000-000000000801", "id": "color_source",
        "versioned_id": "color_source_v3", "settings": {"color": 0xFFFF_FFFFu32, "width": 100, "height": 50},
        "filters": [{"name": "Shader", "uuid": "00000000-0000-4000-8000-000000000802", "id": "shader_filter",
            "versioned_id": "shader_filter",
            "settings": {"shader_text": shader, "anim": gif.to_string_lossy().replace('\\', "/")}}]
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Gif", "source_uuid": "00000000-0000-4000-8000-000000000801", "id": 40,
        "visible": true, "locked": false, "pos": {"x": 1200.0, "y": 0.0}}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    let out = crate::video::Video::OUTPUT;
    let read = |h: &Harness<'static, App>| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = ((25 * w + 1250) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    h.run_steps(1);
    assert_eq!(read(&h), [255, 0, 0, 255], "première image");
    // L'animation suit le temps réel : on attend la seconde image.
    let start = std::time::Instant::now();
    let mut seen_blue = false;
    while start.elapsed() < std::time::Duration::from_secs(2) {
        std::thread::sleep(std::time::Duration::from_millis(30));
        h.run_steps(1);
        if read(&h) == [0, 0, 255, 255] {
            seen_blue = true;
            break;
        }
    }
    assert!(seen_blue, "seconde image du GIF jamais affichée : {:?}", read(&h));
}

/// « SDR sur HDR » (600 nits sur un blanc SDR de 300 : ×2) : la correction
/// des couleurs v2 qui suit est sautée (espace étendu), le rognage dessine
/// dans l'élément sRGB avec `DrawTonemap` (Reinhard : blanc → 215).
#[test]
fn filtres_video_espace_etendu() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let uuid = "00000000-0000-4000-8000-0000000000da";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Blanc", "uuid": uuid, "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFFFF_FFFFu32, "width": 100, "height": 100},
        "filters": [
            {"name": "SDR", "uuid": "00000000-0000-4000-8000-0000000000db", "id": "sdr_on_hdr_filter",
             "versioned_id": "sdr_on_hdr_filter", "settings": {"sdr_white_level_nits": 600}},
            {"name": "Couleur", "uuid": "00000000-0000-4000-8000-0000000000dc", "id": "color_filter",
             "versioned_id": "color_filter_v2", "settings": {"color_multiply": 0x0000_00FF}},
            {"name": "Rogner", "uuid": "00000000-0000-4000-8000-0000000000dd", "id": "crop_filter",
             "versioned_id": "crop_filter", "settings": {"right": 50}}
        ]
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Blanc", "source_uuid": uuid, "id": 5, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(3);
    let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
    let px = |x: usize, y: usize| {
        let i = (y * w as usize + x) * 4;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    let p = px(25, 50);
    assert!((p[0] as i32 - 215).abs() <= 1 && p[0] == p[1] && p[1] == p[2] && p[3] == 255, "{p:?}");
    assert_eq!(px(75, 50), [0xD1, 0xD1, 0xD1, 255], "rogné : le fond");
}

/// Délai de rendu de 100 ms à 30 i/s : trois images gardées ; rien n'est
/// dessiné avant la troisième (comme les textures encore vides d'OBS).
#[test]
fn filtre_delai_de_rendu() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let uuid = "00000000-0000-4000-8000-0000000000ea";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Rouge", "uuid": uuid, "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100},
        "filters": [{"name": "Délai", "uuid": "00000000-0000-4000-8000-0000000000eb", "id": "gpu_delay",
                     "versioned_id": "gpu_delay", "settings": {"delay_ms": 100}}]
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Rouge", "source_uuid": uuid, "id": 6, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(mut v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    v.fps = (30, 1);
    h.state_mut().video = Some(v);
    let px = |h: &Harness<'static, App>| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (50 * w as usize + 50) * 4;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    h.run_steps(1);
    assert_eq!(px(&h), [0xD1, 0xD1, 0xD1, 255], "une image gardée sur trois : rien");
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(45));
        h.run_steps(1);
    }
    assert_eq!(px(&h), [255, 0, 0, 255]);
}

/// Enregistrement réel : profil en sortie simple (x264 « Petite taille »,
/// MKV), bouton « Démarrer l'enregistrement », une seconde de programme,
/// arrêt ; le fichier écrit par le FFmpeg d'OBS est relu.
#[test]
fn enregistrement_reel() {
    let Some(bin) = crate::outputs::bin_dir() else {
        eprintln!("OBS introuvable : test sauté");
        return;
    };
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    let rec = dir.join("videos");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::create_dir_all(&rec).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        format!(
            "[General]\nName=Essai\n\n[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=160\nOutputCY=90\nFPSCommon=30\n\
             AutoRemux=false\n\n[Output]\nMode=Simple\nFilenameFormatting=essai %CCYY\n\n[SimpleOutput]\n\
             FilePath={}\nRecQuality=Small\nRecEncoder=x264\nRecFormat2=mkv\nRecTracks=3\n",
            rec.to_string_lossy()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    h.get_by_label("Démarrer l'enregistrement").click();
    h.run_steps(1);
    assert!(h.state().recording_active(), "{:?}", h.state().rec_ui.error);
    // « Petite taille » se met en pause (encodeur à part).
    assert!(h.state().rec_ui.rec.as_ref().unwrap().plan.pausable);
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    assert!(h.query_by_label_contains("REC 00:00:0").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    let secs = h.state().rec_ui.rec.as_ref().unwrap().elapsed().as_secs_f64();
    h.get_by_label("Arrêter l'enregistrement").click();
    h.run_steps(1);
    assert!(!h.state().recording_active());
    assert!(h.state().rec_ui.error.is_none(), "{:?}", h.state().rec_ui.error);
    let year = chrono::Local::now().format("%Y").to_string();
    let file = rec.join(format!("essai {year}.mkv"));
    assert!(file.exists(), "{file:?}");
    let (name, streams) = obs_platform::encode::probe(&bin, &file.to_string_lossy()).expect("relu");
    assert!(name.contains("matroska"));
    assert_eq!(streams.len(), 3, "vidéo + pistes 1 et 2 : {streams:?}");
    assert_eq!(streams[0].0, "h264");
    // Une image par trentième de seconde enregistrée (horloge réelle ;
    // les échéances manquées sont des répétitions).
    let want = (secs * 30.0) as u64;
    assert!(streams[0].1.abs_diff(want) <= 3, "{streams:?} pour {secs} s");
    assert_eq!(streams[1].0, "aac");
    assert!(streams[1].1 > 10, "{streams:?}");
    assert!(h.state().save_state().is_some_and(|(_, t, _)| t.starts_with("Enregistrement sauvegardé dans")));
    // Image décodée : taille de sortie, gris du fond (0xD1) de la scène A,
    // converti en 709 limité puis relu.
    let (w, hh, img) = obs_platform::encode::first_frame(&bin, &file.to_string_lossy()).expect("image");
    assert_eq!((w, hh), (160, 90));
    let c = &img[(45 * 160 + 80) * 4..][..3];
    assert!(c.iter().all(|v| v.abs_diff(0xD1) <= 4), "{c:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Enregistrement NVENC sans relecture : le moteur partage sa carte avec
/// les encodeurs (`share_with_encoders`), le bouton démarre un
/// enregistrement NVENC H.264 dont l'encodeur prend ses images sur le GPU ;
/// le fichier a ses images (une par trentième de seconde) et le gris de
/// la scène.
#[test]
fn enregistrement_nvenc_sans_relecture() {
    let Some(bin) = crate::outputs::bin_dir() else {
        eprintln!("OBS introuvable : test sauté");
        return;
    };
    if obs_platform::encode::encoders_available(&bin, &["h264_nvenc"]).is_empty() {
        eprintln!("NVENC absent : test sauté");
        return;
    }
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    let rec = dir.join("videos");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::create_dir_all(&rec).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        format!(
            "[General]\nName=Essai\n\n[Video]\nBaseCX=1280\nBaseCY=720\nOutputCX=1280\nOutputCY=720\nFPSCommon=30\n\
             AutoRemux=false\n\n[Output]\nMode=Simple\nFilenameFormatting=gpu %CCYY\n\n[SimpleOutput]\n\
             FilePath={}\nRecQuality=Small\nRecEncoder=nvenc\nRecFormat2=mkv\nRecTracks=1\n",
            rec.to_string_lossy()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let _lock = crate::outputs::tests::GPU_DEVICE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = harness(&dir);
    let Some(mut v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    v.share_with_encoders();
    h.state_mut().video = Some(v);
    h.run_steps(2);
    h.get_by_label("Démarrer l'enregistrement").click();
    h.run_steps(1);
    assert!(h.state().recording_active(), "{:?}", h.state().rec_ui.error);
    let gpu = h.state().rec_ui.rec.as_ref().unwrap().gpu;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    let secs = h.state().rec_ui.rec.as_ref().unwrap().elapsed().as_secs_f64();
    h.get_by_label("Arrêter l'enregistrement").click();
    h.run_steps(1);
    obs_platform::encode::set_gpu_device(None);
    assert!(h.state().rec_ui.error.is_none(), "{:?}", h.state().rec_ui.error);
    let year = chrono::Local::now().format("%Y").to_string();
    let file = rec.join(format!("gpu {year}.mkv"));
    let (_, streams) = obs_platform::encode::probe(&bin, &file.to_string_lossy()).expect("relu");
    assert_eq!(streams[0].0, "h264");
    let want = (secs * 30.0) as u64;
    assert!(streams[0].1.abs_diff(want) <= 3, "{streams:?} pour {secs} s");
    let (w, hh, img) = obs_platform::encode::first_frame(&bin, &file.to_string_lossy()).expect("image");
    assert_eq!((w, hh), (1280, 720));
    let c = &img[(360 * 1280 + 640) * 4..][..3];
    assert!(c.iter().all(|v| v.abs_diff(0xD1) <= 4), "{c:?}");
    let _ = std::fs::remove_dir_all(&dir);
    // Sous DX12, l'encodeur a bien pris ses images sur le GPU.
    let dx12 = obs_video::Engine::headless().is_some_and(|mut e| e.shared_device().is_some());
    assert_eq!(gpu, dx12, "entrée GPU de l'encodeur");
}

/// Minuteur de sortie pour de vrai : réglages lus dans `modules` >
/// `output-timer` (1 s, « à chaque fois »), l'enregistrement s'arrête seul ;
/// puis la fenêtre (Outils > Minuteur de sortie) le démarre par son bouton,
/// montre le compte à rebours, et le minuteur l'arrête de nouveau ; les
/// réglages repartent dans la collection.
#[test]
fn minuteur_de_sortie_reel() {
    if crate::outputs::bin_dir().is_none() {
        eprintln!("OBS introuvable : test sauté");
        return;
    }
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    let rec = dir.join("videos");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::create_dir_all(&rec).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        format!(
            "[General]
Name=Essai

[Video]
BaseCX=320
BaseCY=180
OutputCX=160
OutputCY=90
FPSCommon=30
             AutoRemux=false

[Output]
Mode=Simple
FilenameFormatting=minuteur %CCYY

[SimpleOutput]
             FilePath={}
RecQuality=Small
RecEncoder=x264
RecFormat2=mkv
RecTracks=1
",
            rec.to_string_lossy()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]
SceneCollection=Essai
SceneCollectionFile=Essai
Profile=Essai
ProfileDir=Essai
",
    )
    .unwrap();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["modules"] = serde_json::json!({"output-timer": {
        "recordTimerHours": 0, "recordTimerMinutes": 0, "recordTimerSeconds": 1,
        "autoStartRecordTimer": true, "pauseRecordTimer": true
    }});
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let wait_stop = |h: &mut Harness<'static, App>| {
        let t0 = std::time::Instant::now();
        while h.state().recording_active() {
            assert!(t0.elapsed().as_secs() < 5, "enregistrement jamais arrêté");
            std::thread::sleep(std::time::Duration::from_millis(25));
            h.run_steps(1);
        }
        t0.elapsed()
    };
    h.get_by_label("Démarrer l'enregistrement").click();
    h.run_steps(1);
    assert!(h.state().recording_active(), "{:?}", h.state().rec_ui.error);
    let took = wait_stop(&mut h);
    assert!(took.as_millis() >= 800, "arrêté trop tôt : {took:?}");
    assert!(h.state().rec_ui.error.is_none(), "{:?}", h.state().rec_ui.error);
    // La fenêtre : le bouton démarre l'enregistrement, le minuteur part.
    h.get_by_label("Outils").click();
    h.run_steps(3);
    h.get_by_label("Minuteur de sortie").click();
    h.run_steps(3);
    assert!(h.query_by_label("Arrêt de l'enregistrement dans :").is_some());
    // Comme OBS : arrêté par le minuteur fenêtre fermée, `RecordTimerStop`
    // sort tôt et le bouton reste « Arrêter » ; sans enregistrement en
    // cours, il en démarre un.
    assert_eq!(h.query_all_by_label("Démarrer").count(), 1, "bouton de la diffusion");
    h.get_by_label("Arrêter").click();
    h.run_steps(2);
    assert!(h.state().recording_active(), "{:?}", h.state().rec_ui.error);
    assert!(h.query_by_label("Arrêter").is_some(), "bouton coché pendant le compte à rebours");
    assert!(h.query_by_label("00:00:01").is_some() || h.query_by_label("00:00:00").is_some());
    wait_stop(&mut h);
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("Démarrer").count(), 2, "bouton décoché à l'arrêt");
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Fermer").click();
    h.run_steps(1);
    let m = h.state().doc.as_ref().unwrap().coll.data.get_obj("modules").unwrap().get_obj("output-timer").cloned();
    let m = m.expect("réglages rangés dans la collection");
    assert_eq!((m.get_int("recordTimerSeconds"), m.get_bool("autoStartRecordTimer")), (1, true));
    let year = chrono::Local::now().format("%Y").to_string();
    assert!(rec.join(format!("minuteur {year}.mkv")).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Diffusion réelle : serveur RTMP local (le FFmpeg d'OBS en écoute),
/// service « Personnalisé... », confirmation `WarnBeforeStartingStream`,
/// bouton « Commencer le streaming », une seconde et demie en direct,
/// arrêt ; le serveur a reçu l'image H.264 et le son AAC.
#[test]
fn diffusion_reelle() {
    let Some(bin) = crate::outputs::bin_dir() else {
        eprintln!("OBS introuvable : test sauté");
        return;
    };
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]\nName=Essai\n\n[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=160\nOutputCY=90\nFPSCommon=30\n\n\
         [Output]\nMode=Simple\n\n[SimpleOutput]\nStreamEncoder=x264\nVBitrate=600\nABitrate=128\n",
    )
    .unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let server = format!("rtmp://127.0.0.1:{port}/live");
    std::fs::write(
        prof.join("service.json"),
        format!(r#"{{"type":"rtmp_custom","settings":{{"server":"{server}","key":"cle"}}}}"#),
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n\n\
         [BasicWindow]\nWarnBeforeStartingStream=true\n",
    )
    .unwrap();
    let listen = format!("{server}/cle");
    let b = bin.clone();
    let rx = std::thread::spawn(move || {
        obs_platform::encode::probe_with(&b, &listen, &[("listen", "1"), ("timeout", "20")])
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    h.get_by_label("Commencer le streaming").click();
    h.run_steps(1);
    if h.state().stream_ui.ask == Some(crate::streaming_ui::Ask::NoSources) {
        h.get_by_label("Oui").click();
        h.run_steps(1);
    }
    // Fenêtre « Passer en direct » (destinations du multistream).
    if h.state().golive.is_some() {
        h.run_steps(2);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Passer en direct").click();
        h.run_steps(1);
    }
    assert_eq!(h.state().stream_ui.ask, Some(crate::streaming_ui::Ask::Start));
    h.run_steps(2);
    assert!(h.query_by_label("Êtes-vous sûr de vouloir démarrer le stream ?").is_some());
    h.get_by_label("Oui").click();
    h.run_steps(1);
    // Préparation, puis connexion.
    let t0 = std::time::Instant::now();
    while !h.state().stream_ui.stream.as_ref().is_some_and(|s| s.stats.was_live.load(Ordering::Acquire)) {
        assert!(t0.elapsed().as_secs() < 15, "{:?}", h.state().stream_ui.error);
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    assert!(h.query_by_label_contains("kbps").is_some(), "débit affiché");
    assert!(h.query_by_label_contains("Paquets perdus (réseau) : 0 (0,0%)").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Arrêter le streaming").click();
    h.run_steps(1);
    let t0 = std::time::Instant::now();
    while h.state().streaming_active() {
        assert!(t0.elapsed().as_secs() < 15);
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    assert!(h.state().stream_ui.error.is_none(), "{:?}", h.state().stream_ui.error);
    let (fmt, got) = rx.join().unwrap().expect("réception");
    assert_eq!(fmt, "flv");
    let v = got.iter().find(|(n, _)| n == "h264").expect("vidéo reçue");
    assert!(v.1 >= 60, "{got:?}");
    assert!(got.iter().any(|(n, c)| n == "aac" && *c >= 60), "{got:?}");
    assert!(h.query_by_label("Commencer le streaming").is_some());
}

/// Tampon de relecture réel : profil simple (« Petite taille », MKV,
/// `RecRB`), bouton « Démarrer le tampon de relecture », deux secondes,
/// « Sauvegarder la relecture » : le fichier « Replay … .mkv » est relu
/// (image et son), puis converti en MP4 (`AutoRemux`).
#[test]
fn tampon_de_relecture_reel() {
    let Some(bin) = crate::outputs::bin_dir() else {
        eprintln!("OBS introuvable : test sauté");
        return;
    };
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    let rec = dir.join("videos");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::create_dir_all(&rec).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        format!(
            "[General]\nName=Essai\n\n[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=160\nOutputCY=90\nFPSCommon=30\n\n\
             [Output]\nMode=Simple\nFilenameFormatting=essai %CCYY\n\n[SimpleOutput]\nFilePath={}\n\
             RecQuality=Small\nRecEncoder=x264\nRecFormat2=mkv\nRecTracks=1\nRecRB=true\nRecRBTime=20\n",
            rec.to_string_lossy()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    h.get_by_label("Démarrer le tampon de relecture").click();
    h.run_steps(1);
    assert!(h.state().replay_active(), "{:?}", h.state().replay_ui.error);
    for _ in 0..80 {
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Arrêter le tampon de relecture");
    h.state_mut().save_replay();
    let t0 = std::time::Instant::now();
    while h.state().replay_ui.last.is_none() {
        assert!(t0.elapsed().as_secs() < 10, "aucune relecture écrite");
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    let year = chrono::Local::now().format("%Y").to_string();
    let file = h.state().replay_ui.last.clone().unwrap();
    assert!(file.replace(std::path::MAIN_SEPARATOR, "/").ends_with(&format!("/Replay essai {year}.mkv")), "{file}");
    assert!(h.query_by_label_contains("Tampon de relecture sauvegardé dans").is_some());
    let (name, streams) = obs_platform::encode::probe(&bin, &file).expect("relu");
    assert!(name.contains("matroska"));
    let v = streams.iter().find(|(n, _)| n == "h264").expect("vidéo");
    assert!(v.1 >= 40, "{streams:?}");
    assert!(streams.iter().any(|(n, c)| n == "aac" && *c > 0), "{streams:?}");
    h.get_by_label("Arrêter le tampon de relecture").click();
    h.run_steps(1);
    assert!(!h.state().replay_active());
    // Conversion automatique : « Replay essai AAAA.mp4 » à côté.
    let mp4 = rec.join(format!("Replay essai {year}.mp4"));
    let t0 = std::time::Instant::now();
    while !h.query_by_label_contains("Conversion terminée").is_some() {
        assert!(t0.elapsed().as_secs() < 10, "conversion");
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    assert!(mp4.exists(), "{mp4:?}");
}

/// Caméra virtuelle de bout en bout : le dock la démarre, le programme
/// (source couleur grise D1 sur tout le canevas) arrive en NV12 dans la
/// file que lit le filtre DirectShow d'OBS ; les réglages passent à la
/// scène B (vide : noir) avec redémarrage, rangés dans la collection.
/// La file de la caméra virtuelle est unique sur la machine.
#[cfg(windows)]
static VCAM: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Les essais qui ouvrent des pages dans CEF passent l'un après l'autre :
/// ensemble, les pages de l'un n'arrivent pas à se charger.
static CEF: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(windows)]
#[test]
fn camera_virtuelle_reelle() {
    use obs_platform::vcam::{QueueState, VideoQueueReader};
    let _seul = VCAM.lock().unwrap_or_else(|e| e.into_inner());
    // Une autre application (OBS) tient la file : rien à vérifier ici.
    if VideoQueueReader::open().is_some() {
        eprintln!("file de la caméra virtuelle déjà tenue : test sauté");
        return;
    }
    crate::vcam::set_enabled(true);
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]
Name=Essai

[Video]
BaseCX=320
BaseCY=180
OutputCX=160
OutputCY=90
FPSCommon=30
",
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]
SceneCollection=Essai
SceneCollectionFile=Essai
Profile=Essai
ProfileDir=Essai
",
    )
    .unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    h.get_by_label("Démarrer la caméra virtuelle").click();
    h.run_steps(1);
    assert!(h.state().vcam_active(), "{:?}", h.state().vcam_ui.error);
    // Menu de la zone de notification : l'entrée suit l'état.
    let tray = h.state().tray_outputs();
    assert_eq!(tray[3], ("Arrêter la caméra virtuelle", true));
    assert_eq!(tray[0], ("Commencer le streaming", true));
    let mut r = VideoQueueReader::open().expect("file créée");
    // 30 i/s : intervalle de 333 333 × 100 ns.
    assert_eq!(r.info(), (160, 90, 333_333));
    let wait_frame = |h: &mut Harness<'static, App>, r: &mut VideoQueueReader, y: u8| {
        let t0 = std::time::Instant::now();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(25));
            h.run_steps(1);
            if r.state() == QueueState::Ready
                && let Some((_, img)) = r.read()
                && img[..160 * 90].iter().all(|&v| v == y)
            {
                return img;
            }
            assert!(t0.elapsed().as_secs() < 10, "image attendue : Y = {y}");
        }
    };
    // Gris D1 en BT.709 plage limitée : Y = 16 + 219 × 209 / 255 → 195.
    let img = wait_frame(&mut h, &mut r, 195);
    assert!(img[160 * 90..].iter().all(|&v| v == 128), "chroma neutre");
    // Une vraie application lit la caméra par DirectShow (« OBS Virtual
    // Camera », le filtre installé avec OBS) : FFmpeg reçoit le gris.
    let ffmpeg = std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).map(|d| d.join("ffmpeg.exe")).find(|p| p.is_file()));
    if let Some(ffmpeg) = ffmpeg {
        let cap = std::thread::spawn(move || {
            std::process::Command::new(ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-f", "dshow", "-video_size", "160x90"])
                .args(["-pixel_format", "nv12", "-i", "video=OBS Virtual Camera", "-frames:v", "2"])
                .args(["-f", "rawvideo", "-pix_fmt", "nv12", "-"])
                .output()
                .expect("ffmpeg")
        });
        let t0 = std::time::Instant::now();
        while !cap.is_finished() {
            assert!(t0.elapsed().as_secs() < 20, "ffmpeg bloqué");
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.run_steps(1);
        }
        let out = cap.join().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let frame = 160 * 90 * 3 / 2;
        assert_eq!(out.stdout.len(), frame * 2);
        let last = &out.stdout[frame..];
        assert!(last[..160 * 90].iter().all(|&v| v == 195), "luminance reçue par DirectShow");
        assert!(last[160 * 90..].iter().all(|&v| v == 128), "chroma reçue par DirectShow");
    }
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Réglages : Scène « B ». Le type quitte le programme : avertissement
    // puis redémarrage.
    h.state_mut().open_vcam_config();
    {
        let d = h.state_mut().vcam_ui.dialog.as_mut().unwrap();
        d.kind = crate::vcam::VCamType::Scene;
        d.selection = "B".into();
    }
    h.run_steps(2);
    assert!(h.query_by_label("La caméra virtuelle sera redémarrée pour appliquer cette modification").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("OK").click();
    h.run_steps(1);
    assert!(!h.state().vcam_active(), "arrêtée avant le redémarrage");
    // Le lecteur voit l'arrêt et ferme la file, comme le filtre DirectShow
    // (sinon la file reste tenue et le redémarrage échoue, comme dans OBS).
    assert_eq!(r.state(), QueueState::Stopping);
    drop(r);
    let t0 = std::time::Instant::now();
    while !h.state().vcam_active() {
        assert!(t0.elapsed().as_secs() < 5, "redémarrage : {:?}", h.state().vcam_ui.error);
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    let mut r = VideoQueueReader::open().expect("file recréée");
    // Scène vide : noir, Y = 16.
    wait_frame(&mut h, &mut r, 16);
    let c = saved(&mut h, &dir);
    assert_eq!(c.data.get_obj("virtual-camera").unwrap().to_json(), r#"{"type2":1,"scene":"B"}"#);
    h.get_by_label("Arrêter la caméra virtuelle").click();
    h.run_steps(1);
    assert!(!h.state().vcam_active());
    assert_eq!(r.state(), QueueState::Stopping);
}

/// Caméra virtuelle pilotée par un vrai client obs-websocket : requêtes,
/// codes d'état et `VirtualcamStateChanged` avant la réponse, comme les
/// signaux d'OBS.
#[cfg(windows)]
#[test]
fn camera_virtuelle_par_websocket() {
    use crate::ws_server as ws;
    use serde_json::json;
    let _seul = VCAM.lock().unwrap_or_else(|e| e.into_inner());
    if obs_platform::vcam::VideoQueueReader::open().is_some() {
        eprintln!("file de la caméra virtuelle déjà tenue : test sauté");
        return;
    }
    crate::vcam::set_enabled(true);
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]
Name=Essai

[Video]
BaseCX=320
BaseCY=180
",
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]
SceneCollection=Essai
SceneCollectionFile=Essai
Profile=Essai
ProfileDir=Essai
",
    )
    .unwrap();
    let mut h = harness(&dir);
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let cfg = ws::Config {
        server_enabled: true,
        server_port: port,
        auth_required: false,
        ipv4_only: true,
        ..ws::Config::default()
    };
    let server = ws::Server::start(&cfg, None).unwrap();
    server.set_ready(true);
    h.state_mut().ws = Some(server);
    let client = std::thread::spawn(move || {
        let mut c = ws_connect(port);
        let _hello = ws_read(&mut c);
        ws_send(&mut c, json!({"op": 1, "d": {"rpcVersion": 1}}));
        let mut seen = Vec::new();
        ws_until(&mut c, 2, &mut seen);
        let req = |c: &mut WsClient, kind: &str, seen: &mut Vec<serde_json::Value>| {
            seen.clear();
            ws_send(c, json!({"op": 6, "d": {"requestType": kind, "requestId": kind}}));
            ws_until(c, 7, seen)["d"].clone()
        };
        let event = |seen: &[serde_json::Value]| {
            seen.iter().find(|m| m["op"] == 5 && m["d"]["eventType"] == "VirtualcamStateChanged").cloned()
        };
        let r = req(&mut c, "GetVirtualCamStatus", &mut seen);
        assert_eq!(r["responseData"]["outputActive"], false);
        assert_eq!(req(&mut c, "StopVirtualCam", &mut seen)["requestStatus"]["code"], 501);
        let r = req(&mut c, "StartVirtualCam", &mut seen);
        assert_eq!(r["requestStatus"]["code"], 100);
        let e = event(&seen).expect("événement de démarrage");
        assert_eq!(e["d"]["eventIntent"], 1 << 6);
        assert_eq!(e["d"]["eventData"], json!({"outputActive": true, "outputState": "OBS_WEBSOCKET_OUTPUT_STARTED"}));
        assert_eq!(req(&mut c, "GetVirtualCamStatus", &mut seen)["responseData"]["outputActive"], true);
        assert_eq!(req(&mut c, "StartVirtualCam", &mut seen)["requestStatus"]["code"], 500);
        let r = req(&mut c, "ToggleVirtualCam", &mut seen);
        assert_eq!(r["responseData"]["outputActive"], false);
        let e = event(&seen).expect("événement d'arrêt");
        assert_eq!(e["d"]["eventData"]["outputState"], "OBS_WEBSOCKET_OUTPUT_STOPPED");
        assert_eq!(e["d"]["eventData"]["outputActive"], false);
        c.close(None).ok();
    });
    let start = std::time::Instant::now();
    while !client.is_finished() {
        assert!(start.elapsed().as_secs() < 30, "client bloqué");
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    client.join().unwrap();
    assert!(!h.state().vcam_active());
}

/// Périphérique de capture vidéo réel : la caméra virtuelle d'OBS, nourrie
/// d'un motif NV12 connu, est lue par notre graphe DirectShow avec la
/// résolution préférée du périphérique (`GetFormat`). L'image convertie
/// comme libobs (709 partiel) est celle attendue, le programme la montre,
/// puis « Désactiver » la retire.
#[cfg(windows)]
#[test]
fn webcam_reelle_par_la_camera_virtuelle() {
    use obs_platform::vcam::{VideoQueue, VideoQueueReader, installed};
    use std::sync::atomic::AtomicBool;
    let _seul = VCAM.lock().unwrap_or_else(|e| e.into_inner());
    if !installed() || VideoQueueReader::open().is_some() {
        eprintln!("caméra virtuelle absente ou tenue : test sauté");
        return;
    }
    let Some(dev) = obs_platform::dshow::video_devices().into_iter().find(|d| d.name == "OBS Virtual Camera") else {
        eprintln!("filtre de la caméra virtuelle absent : test sauté");
        return;
    };
    let (w, hgt) = (320u32, 240u32);
    let Some(mut q) = VideoQueue::create(w, hgt, 333_333) else { return };
    let y: Vec<u8> = (0..w * hgt).map(|i| (16 + (i % w) * 200 / w + (i / w) % 5) as u8).collect();
    let uv: Vec<u8> =
        (0..w * hgt / 2).map(|i| if i % 2 == 0 { 60 + (i / w) as u8 % 120 } else { 200 - (i % w) as u8 / 3 }).collect();
    q.write(w, &y, &uv, 0);
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let writer = {
        let (stop, y, uv) = (stop.clone(), y.clone(), uv.clone());
        std::thread::spawn(move || {
            let mut ts = 0;
            while !stop.load(Ordering::Acquire) {
                ts += 33_333_333;
                q.write(w, &y, &uv, ts);
                std::thread::sleep(std::time::Duration::from_millis(33));
            }
        })
    };
    let finish = |stop: &AtomicBool| stop.store(true, Ordering::Release);
    let p = obs_platform::yuv::parameters(obs_platform::yuv::ColorSpace::Default, obs_platform::yuv::Range::Default);
    let planes = obs_platform::yuv::Planes { data: [&y, &uv, &[]], linesize: [w as usize, w as usize, 0] };
    let want = obs_platform::yuv::convert(obs_platform::yuv::Format::Nv12, w, hgt, &planes, &p, false, false).unwrap();
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let uuid = "00000000-0000-4000-8000-0000000000d3";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Webcam", "uuid": uuid, "id": "dshow_input", "versioned_id": "dshow_input",
        "settings": {"video_device_id": crate::props::dshow_device_id(&dev.name, &dev.path)}
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Webcam", "source_uuid": uuid, "id": 4, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        finish(&stop);
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    let start = std::time::Instant::now();
    loop {
        h.run_steps(1);
        let got = h.state().video.as_ref().unwrap().dshow_slot(uuid).and_then(|s| s.frame());
        if got.is_some_and(|(_, f)| f.rgba == want) {
            break;
        }
        if start.elapsed().as_secs() >= 10 {
            finish(&stop);
            let s = h.state().video.as_ref().unwrap().dshow_slot(uuid);
            panic!("image jamais reçue : {:?}", s.and_then(|s| s.outcome()));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let v = h.state().video.as_ref().unwrap();
    match v.dshow_slot(uuid).and_then(|s| s.outcome()) {
        Some(obs_platform::dshowcap::Outcome::Started(c)) => {
            assert_eq!((c.cx, c.cy_abs, c.format), (320, 240, obs_platform::dshow::format::NV12));
            assert!(c.use_default_config);
        }
        o => panic!("issue {o:?}"),
    }
    // La caméra virtuelle n'a pas de son : son inactif, pas de tranche
    // au mixeur (`obs_source_audio_active`).
    h.run_steps(2);
    assert!(!crate::dshow_source::audio_active(uuid));
    assert!(h.state().strips.iter().all(|s| s.uuid != uuid), "tranche d'un périphérique sans son");
    // Rouge 709 partiel d'un pixel, calculé à part : Y 16 + …
    let (x0, y0) = (100usize, 50usize);
    let (yy, u, vv) = (y[y0 * 320 + x0], uv[(y0 / 2) * 320 + x0], uv[(y0 / 2) * 320 + x0 + 1]);
    let r = 1.164_383_6 * (f32::from(yy) / 255.0 - 16.0 / 255.0) + 1.792_741 * (f32::from(vv) / 255.0 - 128.0 / 255.0);
    let _ = u;
    assert!((want[(y0 * 320 + x0) * 4] as f32 - r.clamp(0.0, 1.0) * 255.0).abs() <= 1.0);
    // Le programme montre l'image (en haut à gauche, taille réelle).
    h.run_steps(2);
    let v = h.state().video.as_ref().unwrap();
    assert_eq!(v.sizes().get(uuid), Some(&(320, 240)));
    let (ow, _, img) = v.read(crate::video::Video::OUTPUT).unwrap();
    for &(x, yv) in &[(10usize, 10usize), (160, 120), (300, 200), (x0, y0)] {
        let o = (yv * ow as usize + x) * 4;
        let f = (yv * 320 + x) * 4;
        for c in 0..3 {
            assert!(img[o + c].abs_diff(want[f + c]) <= 1, "pixel ({x}, {yv}) canal {c}");
        }
    }
    // Fenêtre Propriétés : les trois boutons de `GetDShowProperties`.
    h.state_mut().open_properties(uuid);
    h.run_steps(2);
    for b in ["Configurer la vidéo", "Réglages des entrées"] {
        assert!(h.query_by_label(b).is_some(), "bouton « {b} » absent");
    }
    assert!(h.query_all_by_label("Désactiver").count() >= 1);
    // La caméra virtuelle n'a pas de pages de réglage : rien ne s'ouvre et
    // le fil reste libre.
    h.state_mut().apply_props(vec![("video_config".into(), crate::props::Edit::Click)]);
    // « Désactiver » (`ActivateClicked` → `SetActive(false)`) : plus
    // d'image, taille nulle, et le bouton redevient « Activer ».
    assert!(h.state_mut().apply_props(vec![("activate".into(), crate::props::Edit::Click)]));
    let start = std::time::Instant::now();
    loop {
        h.run_steps(1);
        let v = h.state().video.as_ref().unwrap();
        if v.dshow_slot(uuid).is_some_and(|s| s.frame().is_none()) && v.sizes().get(uuid) == Some(&(0, 0)) {
            break;
        }
        if start.elapsed().as_secs() >= 10 {
            let s = v.dshow_slot(uuid);
            let src =
                h.state().loaded.as_ref().ok().and_then(|l| l.source(uuid)).map(|s| s.settings.get_bool("active"));
            panic!(
                "image toujours là après « Désactiver » : issue {:?}, image {}, taille {:?}, réglage {src:?}",
                s.and_then(|s| s.outcome()),
                s.is_some_and(|s| s.frame().is_some()),
                v.sizes().get(uuid)
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.run_steps(2);
    assert!(h.query_all_by_label("Activer").count() >= 1);
    h.get_by_label("OK").click();
    h.run_steps(2);
    let active = h.state().loaded.as_ref().ok().and_then(|l| l.source(uuid)).map(|s| s.settings.get_bool("active"));
    assert_eq!(active, Some(false));
    finish(&stop);
    writer.join().expect("écrivain");
}

/// « Ajouter une Source » (`OBSBasicSourceSelect`) : ouvert par « + »,
/// sources existantes choisies (Ctrl+clic) et ajoutées masquées, puis une
/// source neuve créée au double-clic sur son type, propriétés ouvertes.
#[test]
fn ajouter_une_source_par_le_dialogue() {
    use crate::source_select::{RECENT, existing};
    let dir = fixture();
    let mut h = harness_dt(&dir, 0.05);
    h.get_by_label("B").click();
    h.run_steps(3);
    assert_eq!(h.state().scene, "B");
    // Récemment créées : la dernière entrée d'abord, pas de scène.
    let recent: Vec<String> =
        existing(h.state().loaded.as_ref().unwrap(), RECENT).into_iter().map(|e| e.name).collect();
    assert_eq!(recent, ["Titre", "Fond"]);
    h.get_by_label("Ajouter une source").click();
    h.run_steps(3);
    assert_eq!(h.state().add_source.as_ref().map(|d| d.kind), Some(RECENT));
    h.get_by_role_and_label(egui::Role::CheckBox, "Titre").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::Role::CheckBox, "Fond").click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(2);
    assert!(h.query_by_label("Ajouter 2 existant").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.run_steps(2);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Changer de type vide la sélection ; la liste suit le type.
    h.get_by_label("Couleur").click();
    h.run_steps(2);
    assert!(h.query_by_label("Ajouter un élément existant").is_some());
    assert!(h.query_by_label("Ajouter un nouveau Couleur").is_some());
    assert!(h.query_by_role_and_label(egui::Role::CheckBox, "Titre").is_none());
    // Plus bas dans la liste défilante.
    h.get_by_label("Texte (GDI+)").scroll_to_me();
    h.run_steps(6);
    h.get_by_label("Texte (GDI+)").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::Role::CheckBox, "Titre").click();
    h.run_steps(2);
    h.get_by_label("Rendre la source visible").click();
    h.run_steps(2);
    h.get_by_label("Ajouter 1 existant").click();
    h.run_steps(4);
    assert!(h.state().add_source.is_none(), "le dialogue se ferme après l'ajout");
    // Scène sans type de création : pas de « Ajouter un nouveau ».
    h.get_by_label("Ajouter une source").click();
    h.run_steps(3);
    h.get_by_label("Scène").click();
    h.run_steps(2);
    assert!(h.query_by_label_contains("Ajouter un nouveau").is_none());
    // Assez d'attente pour que le clic précédent ne compte pas dans le
    // double-clic.
    h.run_steps(8);
    // Double-clic sur « Couleur » : nouvelle source « Couleur ».
    double_click(&mut h, "Couleur");
    h.run_steps(4);
    assert!(h.state().add_source.is_none());
    assert!(h.query_by_label_contains("Propriétés pour « Couleur »").is_some());
    let c = saved(&mut h, &dir);
    assert_eq!(items(&c, "B"), ["Titre", "Couleur"]);
    let (_, b) = c.scenes().into_iter().find(|(s, _)| s.name == "B").unwrap();
    assert!(!b.items[0].visible, "ajoutée masquée");
    assert!(b.items[1].visible);
    let src = c.sources().into_iter().find(|s| s.name == "Couleur").unwrap();
    assert_eq!(src.versioned_id, "color_source_v3");
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label(), Some("Ajouter 'Couleur'"));
}

/// Vignettes du dialogue rendues par le moteur vidéo (`ScreenshotObj`) :
/// une source Couleur carrée est ajustée et centrée dans 320 × 180, bandes
/// transparentes de chaque côté.
#[test]
fn vignettes_rendues_par_le_moteur_video() {
    const FOND: &str = "00000000-0000-4000-8000-0000000000c1";
    let dir = fixture();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.state_mut().doc.as_mut().unwrap().edit_source_quiet(FOND, |s| {
        s.settings.set_int("width", 400);
        s.settings.set_int("height", 400);
    });
    h.state_mut().refresh();
    h.run_steps(2);
    h.get_by_label("Ajouter une source").click();
    // Une vignette toutes les 100 ms (horloge réelle) tant qu'il en reste
    // sans image.
    for _ in 0..40 {
        h.run_steps(1);
        if h.state().thumbs.has_image(FOND) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(h.state().thumbs.has_image(FOND));
    let (w, th, img) = h.state().video.as_ref().unwrap().read(&format!("thumb:{FOND}")).unwrap();
    assert_eq!((w, th), (320, 180));
    let px = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    // 400 × 400 → 180 × 180 à partir de x = 70.
    assert_eq!(px(160, 90), [0xD1, 0xD1, 0xD1, 255]);
    assert_eq!(px(72, 2), [0xD1, 0xD1, 0xD1, 255]);
    assert_eq!(px(68, 90), [0, 0, 0, 0]);
    assert_eq!(px(252, 90), [0, 0, 0, 0]);
}

/// Source glissée du dialogue sur la fenêtre principale (`sourceDropped`) :
/// ajoutée à la scène, le dialogue reste ouvert ; lâchée sur le dialogue,
/// rien.
#[test]
fn glisser_une_source_du_dialogue() {
    let dir = fixture();
    let mut h = harness_dt(&dir, 0.05);
    h.get_by_label("Ajouter une source").click();
    h.run_steps(3);
    let from = h.get_by_role_and_label(egui::Role::CheckBox, "Fond").rect().center();
    // Sur le dialogue lui-même : rien.
    drag(&mut h, from, from + egui::vec2(300.0, 200.0));
    assert_eq!(items(&saved(&mut h, &dir), "A"), ["Fond", "Titre"]);
    let from = h.get_by_role_and_label(egui::Role::CheckBox, "Fond").rect().center();
    drag(&mut h, from, egui::pos2(120.0, 90.0));
    assert!(h.state().add_source.is_some());
    assert_eq!(items(&saved(&mut h, &dir), "A"), ["Fond", "Titre", "Fond"]);
}

/// Outils > Gestionnaire de plugins : plugins installés (dont un ancien
/// emplacement), en erreur au dernier lancement d'OBS, manquants ; un
/// plugin désactivé et un manquant retiré, puis « Enregistrer » écrit
/// `modules.json` comme OBS.
#[test]
fn gestionnaire_de_plugins() {
    use crate::plugin_manager::{Locations, ModuleInfo, config_path, file_text, load};
    let dir = fixture();
    let m = |name: &str, display: &str, version: &str, enabled: bool| ModuleInfo {
        display_name: display.into(),
        module_name: name.into(),
        id: String::new(),
        version: version.into(),
        enabled,
        enabled_at_launch: enabled,
        sources: vec![format!("{name}_source")],
        outputs: Vec::new(),
        encoders: Vec::new(),
        services: Vec::new(),
    };
    let modules = vec![
        m("obs-shaderfilter", "obs-shaderfilter", "2.6.1", true),
        m("StreamDeckPlugin", "Stream Deck", "", true),
        m("ancien-plugin", "", "", false),
        m("plugin-perdu", "Plugin perdu", "1.0", true),
    ];
    let path = config_path(&dir);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, file_text(&modules)).unwrap();
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    std::fs::write(
        dir.join("logs/2026-12-06 10-00-00.txt"),
        "10:00:00.000: ---------------------------------\n\
         10:00:00.001: Module 'C:/ProgramData/obs-studio/plugins/casse/bin/64bit/casse.dll' not loaded\n\
         10:00:00.002: ---------------------------------\n\
         10:00:00.003:   Loaded Modules:\n",
    )
    .unwrap();
    let pd = dir.join("ProgramData/obs-studio/plugins");
    let inst = dir.join("obs-studio/obs-plugins/64bit");
    std::fs::create_dir_all(pd.join("StreamDeckPlugin/bin/64bit")).unwrap();
    std::fs::create_dir_all(&inst).unwrap();
    std::fs::write(pd.join("StreamDeckPlugin/bin/64bit/StreamDeckPlugin.dll"), b"").unwrap();
    std::fs::write(inst.join("obs-shaderfilter.dll"), b"").unwrap();
    std::fs::write(inst.join("ancien-plugin.dll"), b"").unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.state_mut().plugin_locations =
        Some(Locations { program_data: Some(pd), legacy_install: Some(inst), ..Default::default() });
    h.get_by_label("Outils").click();
    h.run_steps(2);
    h.get_by_label("Gestionnaire de plugins").click();
    h.run_steps(3);
    assert!(h.query_by_label("Erreurs").is_some());
    assert!(h.query_by_label("Manquants").is_some());
    assert!(h.query_by_label("casse").is_some(), "échec du dernier lancement d'OBS");
    assert_eq!(h.query_all_by_label("Ancien").count(), 3);
    // Désactiver Stream Deck : OBS devra redémarrer.
    h.get_by_label("Activer le plugin Stream Deck").click();
    h.run_steps(2);
    assert!(h.query_by_label_contains("doit être redémarré").is_some());
    // La corbeille du plugin manquant, au bas de la liste.
    h.get_by_label("Supprimer").scroll_to_me();
    h.run_steps(3);
    h.get_by_label("Supprimer").click();
    h.run_steps(2);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.run_steps(2);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Enregistrer").click();
    h.run_steps(3);
    assert!(h.state().plugins.is_none());
    let saved = load(&path);
    let names: Vec<(&str, bool)> = saved.iter().map(|m| (m.module_name.as_str(), m.enabled)).collect();
    assert_eq!(names, [("obs-shaderfilter", true), ("StreamDeckPlugin", false), ("ancien-plugin", false)]);
    assert_eq!(saved[1].sources, ["StreamDeckPlugin_source"]);
    assert!(h.state().notice.as_ref().is_some_and(|(t, _)| t.contains("prochain lancement d'OBS")));
}

/// Profil « Essai » en 1280x720 pour l'assistant de configuration.
fn autoconfig_fixture() -> PathBuf {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]\nName=Essai\n\n[Video]\nBaseCX=1280\nBaseCY=720\nOutputCX=1280\nOutputCY=720\nFPSType=0\nFPSCommon=30\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    dir
}

/// Pas du harnais jusqu'à la fin des essais (fil réel) ou 60 s.
fn wait_results(h: &mut Harness<'static, App>) {
    let start = std::time::Instant::now();
    while h.query_by_label("Le programme vous recommande ces paramètres :").is_none() {
        assert!(start.elapsed() < std::time::Duration::from_secs(60), "essais trop longs");
        assert!(h.query_by_label("L'encodeur n'a pas pu être démarré").is_none(), "échec de l'encodeur");
        h.run_steps(2);
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    h.run_steps(2);
}

/// Assistant de configuration, enregistrement seul : essai x264 réel
/// (raccourci), résultats, puis réglages écrits dans `basic.ini`.
#[test]
fn assistant_de_configuration_enregistrement() {
    if crate::outputs::bin_dir().is_none() {
        return;
    }
    let dir = autoconfig_fixture();
    let mut h = harness_dt(&dir, 0.05);
    let ms = std::time::Duration::from_millis;
    h.state_mut().autoconfig_durations = (ms(300), ms(300), ms(300));
    h.get_by_label("Outils").click();
    h.run_steps(2);
    h.get_by_label("Assistant de configuration automatique").click();
    h.run_steps(3);
    assert!(h.query_by_label("Informations sur l’utilisation").is_some());
    h.get_by_label("Optimiser pour l’enregistrement, je ne diffuse pas").click();
    h.run_steps(2);
    h.get_by_label("Suivant").click();
    h.run_steps(3);
    assert!(h.query_by_label("Paramètres vidéo").is_some());
    assert!(
        h.query_by_value("Garder tel quel (1280x720)").is_some()
            || h.query_by_label("Garder tel quel (1280x720)").is_some()
    );
    // Enregistrement : pas de page Informations de flux.
    h.get_by_label("Suivant").click();
    h.run_steps(3);
    assert!(h.query_by_label("Résultat final").is_some());
    wait_results(&mut h);
    assert!(h.query_by_label("Encodeur d'enregistrement").is_some());
    assert!(h.query_by_label("Logiciel (x264)").is_some());
    assert!(h.query_by_label("Haute qualité, taille de fichier moyenne").is_some());
    // Base et sortie.
    assert!(h.query_all_by_label("1280x720").count() >= 2);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Appliquer les paramètres").click();
    h.run_steps(3);
    assert!(h.state().autoconfig.is_none());
    let c =
        obs_config::Config::open(dir.join("basic/profiles/Essai/basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(c.get_string("Output", "Mode"), Some("Simple"));
    assert_eq!(c.get_string("SimpleOutput", "RecEncoder"), Some("x264"));
    assert_eq!(c.get_string("SimpleOutput", "RecQuality"), Some("Small"));
    assert_eq!(c.get_string("Video", "BaseCX"), Some("1280"));
    assert_eq!(c.get_string("Video", "FPSType"), Some("0"));
    assert!(matches!(c.get_string("Video", "FPSCommon"), Some("30" | "60")));
    // Pas de diffusion : `service.json` n'est pas touché.
    assert!(!dir.join("basic/profiles/Essai/service.json").exists());
}

/// Assistant, diffusion vers une adresse personnalisée sans test de bande
/// passante : la page Informations de flux, puis `service.json`.
#[test]
fn assistant_de_configuration_diffusion() {
    if crate::outputs::bin_dir().is_none() {
        return;
    }
    let dir = autoconfig_fixture();
    let mut h = harness_dt(&dir, 0.05);
    let ms = std::time::Duration::from_millis;
    h.state_mut().autoconfig_durations = (ms(300), ms(300), ms(300));
    h.state_mut().open_autoconfig();
    h.run_steps(3);
    h.get_by_label("Suivant").click();
    h.run_steps(3);
    h.get_by_label("Suivant").click();
    h.run_steps(3);
    assert!(h.query_by_label("Informations de flux").is_some());
    // Service de la liste sans clé : Suivant reste inactif.
    assert!(h.state().autoconfig.as_ref().unwrap().st.key.is_empty());
    h.get_by_label("Suivant").click();
    h.run_steps(3);
    assert_eq!(h.state().autoconfig.as_ref().unwrap().page, crate::autoconfig::Page::Stream);
    h.get_by_role_and_label(egui::Role::ComboBox, "Service").click();
    h.run_steps(3);
    h.get_by_label("Personnalisé...").click();
    h.run_steps(3);
    h.get_by_role_and_label(egui::Role::TextInput, "Serveur").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::Role::TextInput, "Serveur").type_text("rtmp://127.0.0.1/live");
    h.run_steps(2);
    h.get_by_label("Test de la bande passantes pour estimer le débit (peut prendre quelques minutes)").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(egui::Role::SpinButton, "Débit vidéo").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Suivant").click();
    h.run_steps(3);
    {
        let w = h.state().autoconfig.as_ref().unwrap();
        assert_eq!(w.page, crate::autoconfig::Page::Test, "custom={} serveur={:?}", w.st.custom, w.st.custom_server);
    }
    wait_results(&mut h);
    assert!(h.query_by_label("Service").is_none(), "pas de service pour une adresse personnalisée");
    assert!(h.query_by_label("rtmp://127.0.0.1/live").is_some());
    assert!(h.query_by_label("Vidéo multipiste").is_some());
    h.get_by_label("Appliquer les paramètres").click();
    h.run_steps(3);
    let s = obs_data::Data::from_json_file(dir.join("basic/profiles/Essai/service.json")).unwrap();
    assert_eq!(s.get_string("type"), "rtmp_custom");
    assert_eq!(s.get_obj("settings").unwrap().get_string("server"), "rtmp://127.0.0.1/live");
    let c =
        obs_config::Config::open(dir.join("basic/profiles/Essai/basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(c.get_string("SimpleOutput", "StreamEncoder"), Some("x264"));
    assert_eq!(c.get_string("SimpleOutput", "RecQuality"), Some("Stream"));
    assert_eq!(c.get_string("Stream1", "EnableMultitrackVideo"), Some("false"));
    assert!(c.get_int("SimpleOutput", "VBitrate") > 0);
}

/// Assistant, Twitch avec un encodeur matériel : la case de la vidéo
/// multipiste suit « Préférer l'encodage matériel ».
#[test]
fn assistant_multipiste() {
    let dir = autoconfig_fixture();
    let mut h = harness_dt(&dir, 0.05);
    h.state_mut().open_autoconfig();
    h.run_steps(3);
    {
        let w = h.state_mut().autoconfig.as_mut().unwrap();
        w.st.prefer_hardware = Some(true);
        w.st.multitrack = true;
        w.pick_service(Some("Twitch"));
        w.page = crate::autoconfig::Page::Stream;
    }
    h.run_steps(3);
    let on = |h: &Harness<'static, App>| h.state().autoconfig.as_ref().unwrap().st.multitrack;
    assert!(h.query_by_label("Tester Enhanced Broadcasting").is_some() && on(&h));
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Préférer l’encodage matériel").click();
    h.run_steps(3);
    assert!(!on(&h));
    h.get_by_label("Préférer l’encodage matériel").click();
    h.run_steps(3);
    assert!(on(&h));
    h.state_mut().autoconfig.as_mut().unwrap().pick_service(Some("YouTube - RTMPS"));
    h.run_steps(3);
    assert!(h.query_by_label("Tester Enhanced Broadcasting").is_none());
}

// ------------------------------------------------------------ scripts

/// Script livré avec OBS (`frontend-tools/data/scripts`), copié dans le
/// dossier de test.
fn obs_script(dir: &Path, name: &str) -> String {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../plugins/frontend-tools/data/scripts").join(name);
    let dst = dir.join(name);
    std::fs::copy(src, &dst).unwrap();
    dst.to_string_lossy().replace('\\', "/")
}

fn own_script(dir: &Path, name: &str, code: &str) -> String {
    let dst = dir.join(name);
    std::fs::write(&dst, code).unwrap();
    dst.to_string_lossy().replace('\\', "/")
}

fn source_text(h: &Harness<'static, App>, name: &str) -> String {
    let d = h.state().doc.as_ref().unwrap();
    d.coll.sources().into_iter().find(|s| s.name == name).unwrap().settings.get_string("text").to_owned()
}

fn script_log(h: &Harness<'static, App>) -> String {
    h.state().scripts.log.borrow().text.clone()
}

/// Source d'un script ajoutée à la scène « A » (au programme).
fn add_script_source(h: &mut Harness<'static, App>, kind: &str, name: &str) -> String {
    let (uuid, _) = h.state_mut().doc.as_mut().unwrap().add_new_source("A", kind, name, true).expect("type ajoutable");
    h.state_mut().refresh();
    h.run_steps(2);
    uuid
}

#[test]
fn script_source_horloge_d_obs() {
    use obs_video::Node;
    let dir = fixture();
    let mut h = harness(&dir);
    let images =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../plugins/frontend-tools/data/scripts/clock-source");
    std::fs::create_dir_all(dir.join("clock-source")).unwrap();
    for f in ["dial.png", "hour.png", "minute.png", "second.png"] {
        std::fs::copy(images.join(f), dir.join("clock-source").join(f)).unwrap();
    }
    // Moteur vidéo sur un GPU à part : textures et rendu réels.
    h.state_mut().video = crate::video::Video::new(None);
    let path = obs_script(&dir, "clock-source.lua");
    let uid = h.state_mut().script_add(&path).expect("script chargé");
    // `obs_register_source` : le type est proposé dans « Ajouter une source ».
    assert_eq!(crate::source_select::display_name("lua_clock_source"), "Lua Clock");
    assert!(
        crate::source_select::type_rows()
            .iter()
            .any(|r| matches!(r, crate::source_select::TypeRow::Type { id: "lua_clock_source", name: "Lua Clock" }))
    );
    let uuid = add_script_source(&mut h, "lua_clock_source", "Horloge");
    assert!(h.state().scripts.insts.contains_key(&uuid), "create appelé");
    assert!(!script_log(&h).contains("failed to load texture"), "{}", script_log(&h));
    let ((w, hh), nodes) = h.state_mut().script_source_render(&uuid).expect("rendu");
    assert_eq!((w, hh), (500, 500));
    // Cadran puis aiguilles des minutes, des heures et des secondes.
    assert_eq!(nodes.len(), 4);
    let mut texs = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        let Node::Texture { xf, width, height, tex, .. } = n else { panic!("texture attendue : {n:?}") };
        assert_eq!((*width, *height), (500.0, 500.0));
        // Rotation autour du centre (250, 250) : le centre ne bouge pas.
        let c = xf.apply(250.0, 250.0);
        assert!((c.0 - 250.0).abs() < 1e-3 && (c.1 - 250.0).abs() < 1e-3, "{i} : {c:?}");
        if i == 0 {
            assert_eq!(*xf, obs_scene::Affine2::IDENTITY);
        }
        texs.push(*tex);
    }
    texs.dedup();
    assert_eq!(texs.len(), 4);
    // Avec le moteur vidéo, l'image de la source sert à l'aperçu.
    if let Some(v) = h.state().video.as_ref() {
        assert_eq!(v.script_frames.get(&uuid).map(|f| (f.0, f.1.len())), Some(((500, 500), 4)));
    }
    // Pixels relus : le cadran couvre le centre, les coins restent vides.
    if let Some((w, hh, rgba)) = h.state_mut().video.as_mut().and_then(|v| v.script_frame_rgba(&uuid)) {
        let px = |x: u32, y: u32| rgba[((y * w + x) * 4 + 3) as usize];
        assert_eq!(px(0, 0), 0);
        assert_eq!(px(250, 250), 255);
        if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
            image::RgbaImage::from_raw(w, hh, rgba).unwrap().save(p).unwrap();
        }
    }
    // Le script retiré : `destroy` puis le type disparaît.
    h.state_mut().script_remove(uid);
    assert!(h.state().scripts.insts.is_empty());
    assert_eq!(crate::source_select::display_name("lua_clock_source"), "");
}

#[test]
fn script_source_rappels_et_effet_plein() {
    use obs_video::Node;
    let dir = fixture();
    let mut h = harness(&dir);
    let code = r#"obs = obslua
bit = require("bit")
-- Sans OBS_SOURCE_CUSTOM_DRAW, l'effet par défaut serait déjà ouvert et
-- gs_effect_loop refuserait l'effet plein (« An effect is already active »).
src = { id = "essai_lua", output_flags = bit.bor(obs.OBS_SOURCE_VIDEO, obs.OBS_SOURCE_CUSTOM_DRAW) }
src.get_name = function() return "Essai Lua" end
src.get_defaults = function(settings) obs.obs_data_set_default_int(settings, "w", 64) end
src.create = function(settings, source)
    print("create " .. obs.obs_data_get_int(settings, "w"))
    return { w = obs.obs_data_get_int(settings, "w") }
end
src.update = function(data, settings)
    data.w = obs.obs_data_get_int(settings, "w")
    print("update " .. data.w)
end
src.show = function(data) print("show") end
src.activate = function(data) print("activate") end
src.deactivate = function(data) print("deactivate") end
src.hide = function(data) print("hide") end
src.save = function(data, settings) obs.obs_data_set_string(settings, "sauve", "oui") end
src.destroy = function(data) print("destroy") end
src.get_width = function(data) return data.w end
src.get_height = function(data) return 32 end
src.get_properties = function(data)
    local p = obs.obs_properties_create()
    obs.obs_properties_add_int(p, "w", "Largeur du bloc", 1, 1000, 1)
    return p
end
src.video_render = function(data, effect)
    local solid = obs.obs_get_base_effect(obs.OBS_EFFECT_SOLID)
    local color = obs.gs_effect_get_param_by_name(solid, "color")
    local c = obs.vec4()
    obs.vec4_from_rgba(c, 0xff0000ff)
    obs.gs_effect_set_vec4(color, c)
    obs.gs_matrix_push()
    obs.gs_matrix_translate3f(10, 5, 0)
    while obs.gs_effect_loop(solid, "Solid") do
        obs.gs_draw_sprite(nil, 0, data.w, 32)
    end
    obs.gs_matrix_pop()
end
obs.obs_register_source(src)
"#;
    let path = own_script(&dir, "essai.lua", code);
    let uid = h.state_mut().script_add(&path).expect("script chargé");
    let uuid = add_script_source(&mut h, "essai_lua", "Essai");
    let log = script_log(&h);
    assert!(log.contains("create 64"), "{log}");
    // Dans la scène au programme : `show` puis `activate`.
    let (s, a) = (log.find("show").expect(&log), log.find("activate").expect(&log));
    assert!(s < a, "{log}");
    let ((w, hh), nodes) = h.state_mut().script_source_render(&uuid).expect("rendu");
    assert_eq!((w, hh), (64, 32));
    let [Node::Solid { xf, width, height, color, .. }] = nodes.as_slice() else { panic!("{nodes:?}") };
    assert_eq!((*width, *height), (64.0, 32.0));
    assert_eq!(xf.apply(0.0, 0.0), (10.0, 5.0));
    // `vec4_from_rgba(0xff0000ff)` : rouge opaque.
    assert_eq!(*color, [1.0, 0.0, 0.0, 1.0]);
    // Réglage changé : `update`.
    h.state_mut().doc.as_mut().unwrap().edit_source("Essai", &uuid, |s| s.settings.set_int("w", 100));
    h.state_mut().refresh();
    h.run_steps(2);
    assert!(script_log(&h).contains("update 100"), "{}", script_log(&h));
    assert_eq!(h.state_mut().script_source_render(&uuid).unwrap().0, (100, 32));
    // Fenêtre des propriétés : la liste vient de `get_properties`.
    h.state_mut().open_properties(&uuid);
    h.run_steps(3);
    assert!(h.query_all_by_label_contains("Largeur du bloc").count() >= 1);
    h.state_mut().props_win = None;
    h.run_steps(2);
    assert!(h.state().scripts.source_props.is_none());
    // Scène B au programme : `deactivate` puis `hide`.
    {
        let app = h.state_mut();
        (app.scene, app.program) = ("B".into(), "B".into());
    }
    h.state_mut().refresh();
    h.run_steps(2);
    let log = script_log(&h);
    let (d, hi) = (log.find("deactivate").expect(&log), log.find("hide").expect(&log));
    assert!(d < hi, "{log}");
    // `save` écrit dans les réglages gardés par la collection.
    h.state_mut().save_scripts();
    let c = saved(&mut h, &dir);
    let s = c.sources().into_iter().find(|s| s.uuid == uuid).unwrap();
    assert_eq!(s.settings.get_string("sauve"), "oui");
    assert_eq!(s.settings.get_int("w"), 100);
    h.state_mut().script_remove(uid);
    assert!(script_log(&h).contains("destroy"));
    assert!(h.state().scripts.insts.is_empty());
}

/// Effet HLSL du script : couleurs permutées (b, g, r) puis `gain`.
const SWAP_EFFECT: &str = "uniform float4x4 ViewProj;
uniform texture2d image;
uniform float gain = 1.0;
sampler_state def_sampler { Filter = Point; AddressU = Clamp; AddressV = Clamp; };
struct VertData { float4 pos : POSITION; float2 uv : TEXCOORD0; };
VertData VSDefault(VertData v_in)
{
    VertData v_out;
    v_out.pos = mul(float4(v_in.pos.xyz, 1.0), ViewProj);
    v_out.uv = v_in.uv;
    return v_out;
}
float4 PSSwap(VertData v_in) : TARGET
{
    float4 c = image.Sample(def_sampler, v_in.uv);
    return float4(c.b, c.g, c.r, c.a) * float4(gain, gain, gain, 1.0);
}
technique Draw { pass { vertex_shader = VSDefault(v_in); pixel_shader = PSSwap(v_in); } }
";

/// Effet HLSL d'un filtre : couleurs inversées selon `amount`.
const INVERT_EFFECT: &str = "uniform float4x4 ViewProj;
uniform texture2d image;
uniform float amount = 0.0;
sampler_state def_sampler { Filter = Point; AddressU = Clamp; AddressV = Clamp; };
struct VertData { float4 pos : POSITION; float2 uv : TEXCOORD0; };
VertData VSDefault(VertData v_in)
{
    VertData v_out;
    v_out.pos = mul(float4(v_in.pos.xyz, 1.0), ViewProj);
    v_out.uv = v_in.uv;
    return v_out;
}
float4 PSInvert(VertData v_in) : TARGET
{
    float4 c = image.Sample(def_sampler, v_in.uv);
    return float4(lerp(c.rgb, 1.0 - c.rgb, amount), c.a);
}
technique Draw { pass { vertex_shader = VSDefault(v_in); pixel_shader = PSInvert(v_in); } }
";

fn rgba_at(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn near(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1)
}

#[test]
fn script_source_effet_hlsl_et_texture_de_rendu() {
    use obs_video::{FxTex, Node};
    let dir = fixture();
    let mut h = harness(&dir);
    h.state_mut().video = crate::video::Video::new(None);
    std::fs::write(dir.join("swap.effect"), SWAP_EFFECT).unwrap();
    let file = dir.join("swap.effect").to_string_lossy().replace('\\', "/");
    let code = r#"obs = obslua
bit = require("bit")
src = { id = "fx_lua", output_flags = bit.bor(obs.OBS_SOURCE_VIDEO, obs.OBS_SOURCE_CUSTOM_DRAW) }
src.get_name = function() return "Effet Lua" end
src.create = function(settings, source)
    local d = {}
    obs.obs_enter_graphics()
    d.effect = obs.gs_effect_create_from_file("FICHIER", nil)
    d.tr = obs.gs_texrender_create(obs.GS_RGBA, obs.GS_ZS_NONE)
    local bad = obs.gs_effect_create("technique Draw { pass { vertex_shader = Nope(v_in); } }", nil, nil)
    obs.obs_leave_graphics()
    print("mauvais effet : " .. tostring(bad))
    print("paramètres : " .. obs.gs_effect_get_num_params(d.effect))
    d.image = obs.gs_effect_get_param_by_name(d.effect, "image")
    d.gain = obs.gs_effect_get_param_by_name(d.effect, "gain")
    return d
end
src.get_width = function(d) return 64 end
src.get_height = function(d) return 32 end
src.video_render = function(d, effect)
    obs.gs_texrender_reset(d.tr)
    if obs.gs_texrender_begin(d.tr, 64, 32) then
        local c = obs.vec4()
        obs.vec4_set(c, 0, 0, 1, 1)
        obs.gs_clear(obs.GS_CLEAR_COLOR, c, 0, 0)
        obs.gs_ortho(0, 64, 0, 32, -100, 100)
        local solid = obs.obs_get_base_effect(obs.OBS_EFFECT_SOLID)
        obs.gs_effect_set_color(obs.gs_effect_get_param_by_name(solid, "color"), 0xff0000ff)
        while obs.gs_effect_loop(solid, "Solid") do
            obs.gs_draw_sprite(nil, 0, 32, 32)
        end
        obs.gs_texrender_end(d.tr)
    end
    local tex = obs.gs_texrender_get_texture(d.tr)
    obs.gs_effect_set_texture(d.image, tex)
    obs.gs_effect_set_float(d.gain, 0.5)
    local tech = obs.gs_effect_get_technique(d.effect, "Draw")
    local n = obs.gs_technique_begin(tech)
    for i = 0, n - 1 do
        if obs.gs_technique_begin_pass(tech, i) then
            obs.gs_draw_sprite(tex, 0, 64, 32)
            obs.gs_technique_end_pass(tech)
        end
    end
    obs.gs_technique_end(tech)
end
obs.obs_register_source(src)
"#
    .replace("FICHIER", &file);
    let path = own_script(&dir, "effet.lua", &code);
    h.state_mut().script_add(&path).expect("script chargé");
    let uuid = add_script_source(&mut h, "fx_lua", "Effet");
    let log = script_log(&h);
    assert!(log.contains("mauvais effet : nil"), "{log}");
    assert!(log.contains("paramètres : 3"), "{log}");
    let ((w, hh), nodes) = h.state_mut().script_source_render(&uuid).expect("rendu");
    assert_eq!((w, hh), (64, 32));
    // Un dessin avec l'effet du script ; sa texture est la texture de
    // rendu : le fond effacé en bleu puis le carré rouge.
    let [Node::Effect(e)] = nodes.as_slice() else { panic!("{nodes:?}") };
    assert_eq!(e.effect.techniques[e.technique].name, "Draw");
    assert!(e.values.iter().any(|(k, v)| k == "gain" && v.as_slice() == 0.5f32.to_le_bytes()));
    let [(name, FxTex::Nodes { width: 64, height: 32, nodes: inner }, false)] = e.textures.as_slice() else {
        panic!("{:?}", e.textures)
    };
    assert_eq!(name, "image");
    assert_eq!(inner.len(), 2);
    let Some((w, hh, rgba)) = h.state_mut().video.as_mut().and_then(|v| v.script_frame_rgba(&uuid)) else {
        return;
    };
    // Rouge permuté en bleu, bleu en rouge, divisés par deux.
    assert!(near(rgba_at(&rgba, w, 8, 16), [0, 0, 128, 255]), "{:?}", rgba_at(&rgba, w, 8, 16));
    assert!(near(rgba_at(&rgba, w, 56, 16), [128, 0, 0, 255]), "{:?}", rgba_at(&rgba, w, 56, 16));
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        image::RgbaImage::from_raw(w, hh, rgba).unwrap().save(p).unwrap();
    }
}

/// Source rendue avec ses filtres, puis une image de l'application.
fn source_shot(h: &mut Harness<'static, App>, uuid: &str) -> Option<(u32, u32, Vec<u8>)> {
    let app = h.state_mut();
    let l = app.loaded.as_ref().ok()?;
    let r = app.video.as_mut().and_then(|v| v.source_rgba(l, uuid));
    h.run_steps(1);
    r
}

#[test]
fn script_filtre_qui_inverse_les_couleurs() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.state_mut().video = crate::video::Video::new(None);
    let code = r#"obs = obslua
bit = require("bit")
bloc = { id = "bloc_lua", output_flags = bit.bor(obs.OBS_SOURCE_VIDEO, obs.OBS_SOURCE_CUSTOM_DRAW) }
bloc.get_name = function() return "Bloc Lua" end
bloc.create = function(settings, source) return {} end
bloc.get_width = function(d) return 40 end
bloc.get_height = function(d) return 20 end
bloc.video_render = function(d, effect)
    local solid = obs.obs_get_base_effect(obs.OBS_EFFECT_SOLID)
    obs.gs_effect_set_color(obs.gs_effect_get_param_by_name(solid, "color"), 0xff336699)
    while obs.gs_effect_loop(solid, "Solid") do
        obs.gs_draw_sprite(nil, 0, 20, 20)
    end
end
obs.obs_register_source(bloc)

f = { id = "inverse_lua", type = obs.OBS_SOURCE_TYPE_FILTER, output_flags = obs.OBS_SOURCE_VIDEO }
f.get_name = function() return "Inverser (Lua)" end
f.create = function(settings, source)
    local d = { source = source }
    obs.obs_enter_graphics()
    d.effect = obs.gs_effect_create([[INVERT]], nil, nil)
    obs.obs_leave_graphics()
    d.amount = obs.gs_effect_get_param_by_name(d.effect, "amount")
    d.skip = obs.obs_data_get_bool(settings, "passer")
    return d
end
f.update = function(d, settings) d.skip = obs.obs_data_get_bool(settings, "passer") end
f.get_properties = function(d)
    local p = obs.obs_properties_create()
    obs.obs_properties_add_bool(p, "passer", "Laisser passer l'image")
    return p
end
f.get_width = function(d) return obs.obs_source_get_base_width(obs.obs_filter_get_target(d.source)) end
f.get_height = function(d) return obs.obs_source_get_base_height(obs.obs_filter_get_target(d.source)) end
f.video_render = function(d, effect)
    if d.skip then
        obs.obs_source_skip_video_filter(d.source)
        return
    end
    if not obs.obs_source_process_filter_begin(d.source, obs.GS_RGBA, obs.OBS_NO_DIRECT_RENDERING) then
        return
    end
    obs.gs_effect_set_float(d.amount, 1.0)
    local t = obs.obs_filter_get_target(d.source)
    obs.obs_source_process_filter_end(d.source, d.effect, obs.obs_source_get_base_width(t), obs.obs_source_get_base_height(t))
end
obs.obs_register_source(f)

-- Refusés par libobs : transition sans `audio_render`, type déjà pris.
tr = { id = "trans_lua", type = obs.OBS_SOURCE_TYPE_TRANSITION, output_flags = obs.OBS_SOURCE_VIDEO }
tr.get_name = function() return "Transition Lua" end
obs.obs_register_source(tr)
dup = { id = "color_source", output_flags = obs.OBS_SOURCE_VIDEO }
dup.get_name = function() return "Couleur Lua" end
obs.obs_register_source(dup)
"#
    .replace("INVERT", INVERT_EFFECT);
    let path = own_script(&dir, "filtre.lua", &code);
    let uid = h.state_mut().script_add(&path).expect("script chargé");
    assert!(crate::scripting_lua::gfx::script_type("trans_lua").is_none());
    assert!(crate::scripting_lua::gfx::script_type("color_source").is_none());
    // Le type de filtre est proposé dans « Filtres d'effets ».
    let types = crate::props_filters::addable(false, crate::props_filters::VIDEO);
    assert!(types.iter().any(|t| t.id == "inverse_lua" && t.name == "Inverser (Lua)"));
    assert_eq!(crate::props_filters::display_name("inverse_lua"), "Inverser (Lua)");
    let uuid = add_script_source(&mut h, "bloc_lua", "Bloc");
    let filter =
        h.state_mut().doc.as_mut().unwrap().add_filter(&uuid, "inverse_lua", "inverse_lua", "Inverser").unwrap();
    h.state_mut().refresh();
    h.run_steps(2);
    assert!(h.state().scripts.insts.contains_key(&filter), "create du filtre");
    // La taille de la cible vient de l'image précédente.
    for _ in 0..3 {
        source_shot(&mut h, &uuid);
    }
    let Some((w, hh, rgba)) = source_shot(&mut h, &uuid) else { return };
    assert_eq!((w, hh), (40, 20));
    // 0xff336699 : rouge 0x99, vert 0x66, bleu 0x33 ; inversé.
    assert!(near(rgba_at(&rgba, w, 10, 10), [0x66, 0x99, 0xCC, 255]), "{:?}", rgba_at(&rgba, w, 10, 10));
    // Hors du carré : transparent, il le reste.
    assert_eq!(rgba_at(&rgba, w, 30, 10)[3], 0);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        image::RgbaImage::from_raw(w, hh, rgba.clone()).unwrap().save(p).unwrap();
    }
    // `obs_source_skip_video_filter` : l'image passe telle quelle.
    h.state_mut().doc.as_mut().unwrap().edit_filter(&uuid, &filter, |s| s.set_bool("passer", true));
    h.state_mut().refresh();
    h.run_steps(2);
    let (w, _, rgba) = (0..3).map(|_| source_shot(&mut h, &uuid)).last().flatten().unwrap();
    assert!(near(rgba_at(&rgba, w, 10, 10), [0x99, 0x66, 0x33, 255]), "{:?}", rgba_at(&rgba, w, 10, 10));
    // Filtre masqué : l'image aussi.
    h.state_mut().doc.as_mut().unwrap().edit_filter(&uuid, &filter, |s| s.set_bool("passer", false));
    h.state_mut().doc.as_mut().unwrap().set_filter_enabled(&uuid, &filter, false);
    h.state_mut().refresh();
    h.run_steps(2);
    let (w, _, rgba) = (0..3).map(|_| source_shot(&mut h, &uuid)).last().flatten().unwrap();
    assert!(near(rgba_at(&rgba, w, 10, 10), [0x99, 0x66, 0x33, 255]), "{:?}", rgba_at(&rgba, w, 10, 10));
    // Script retiré : le filtre est détruit.
    h.state_mut().script_remove(uid);
    assert!(h.state().scripts.insts.is_empty());
}

#[test]
fn script_dessine_une_autre_source() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.state_mut().video = crate::video::Video::new(None);
    let code = r#"obs = obslua
bit = require("bit")
bloc = { id = "bloc_lua", output_flags = bit.bor(obs.OBS_SOURCE_VIDEO, obs.OBS_SOURCE_CUSTOM_DRAW) }
bloc.get_name = function() return "Bloc Lua" end
bloc.create = function(settings, source) return {} end
bloc.get_width = function(d) return 20 end
bloc.get_height = function(d) return 20 end
bloc.video_render = function(d, effect)
    local solid = obs.obs_get_base_effect(obs.OBS_EFFECT_SOLID)
    obs.gs_effect_set_color(obs.gs_effect_get_param_by_name(solid, "color"), 0xff336699)
    while obs.gs_effect_loop(solid, "Solid") do
        obs.gs_draw_sprite(nil, 0, 20, 20)
    end
end
obs.obs_register_source(bloc)

-- Source qui dessine « Bloc » décalé de 20 pixels.
miroir = { id = "miroir_lua", output_flags = bit.bor(obs.OBS_SOURCE_VIDEO, obs.OBS_SOURCE_CUSTOM_DRAW) }
miroir.get_name = function() return "Miroir Lua" end
miroir.create = function(settings, source) return {} end
miroir.get_width = function(d) return 40 end
miroir.get_height = function(d) return 20 end
miroir.video_render = function(d, effect)
    local s = obs.obs_get_source_by_name("Bloc")
    obs.gs_matrix_push()
    obs.gs_matrix_translate3f(20, 0, 0)
    obs.obs_source_video_render(s)
    obs.gs_matrix_pop()
    obs.obs_source_release(s)
end
obs.obs_register_source(miroir)

-- Filtre qui rend sa cible dans une texture de rendu puis l'inverse.
f = { id = "inverse_tr_lua", type = obs.OBS_SOURCE_TYPE_FILTER, output_flags = obs.OBS_SOURCE_VIDEO }
f.get_name = function() return "Inverser par texture" end
f.create = function(settings, source)
    local d = { source = source }
    obs.obs_enter_graphics()
    d.effect = obs.gs_effect_create([[INVERT]], nil, nil)
    d.tr = obs.gs_texrender_create(obs.GS_RGBA, obs.GS_ZS_NONE)
    obs.obs_leave_graphics()
    d.amount = obs.gs_effect_get_param_by_name(d.effect, "amount")
    d.image = obs.gs_effect_get_param_by_name(d.effect, "image")
    return d
end
f.get_width = function(d) return obs.obs_source_get_base_width(obs.obs_filter_get_target(d.source)) end
f.get_height = function(d) return obs.obs_source_get_base_height(obs.obs_filter_get_target(d.source)) end
f.video_render = function(d, effect)
    local t = obs.obs_filter_get_target(d.source)
    local w, h = obs.obs_source_get_base_width(t), obs.obs_source_get_base_height(t)
    if w == 0 or h == 0 then return end
    obs.gs_texrender_reset(d.tr)
    if obs.gs_texrender_begin(d.tr, w, h) then
        local c = obs.vec4()
        obs.gs_clear(obs.GS_CLEAR_COLOR, c, 0, 0)
        obs.gs_ortho(0, w, 0, h, -100, 100)
        obs.obs_source_video_render(t)
        obs.gs_texrender_end(d.tr)
    end
    local tex = obs.gs_texrender_get_texture(d.tr)
    obs.gs_effect_set_texture(d.image, tex)
    obs.gs_effect_set_float(d.amount, 1.0)
    while obs.gs_effect_loop(d.effect, "Draw") do
        obs.gs_draw_sprite(tex, 0, w, h)
    end
end
obs.obs_register_source(f)
"#
    .replace("INVERT", INVERT_EFFECT);
    let path = own_script(&dir, "miroir.lua", &code);
    h.state_mut().script_add(&path).expect("script chargé");
    let bloc = add_script_source(&mut h, "bloc_lua", "Bloc");
    let miroir = add_script_source(&mut h, "miroir_lua", "Miroir");
    for _ in 0..2 {
        source_shot(&mut h, &miroir);
    }
    let Some((w, _, rgba)) = source_shot(&mut h, &miroir) else { return };
    assert_eq!(w, 40);
    // « Bloc » dessiné à droite, rien à gauche.
    assert!(near(rgba_at(&rgba, w, 30, 10), [0x99, 0x66, 0x33, 255]), "{:?}", rgba_at(&rgba, w, 30, 10));
    assert_eq!(rgba_at(&rgba, w, 10, 10)[3], 0);
    // Filtre sur « Bloc » : sa cible rendue dans la texture, inversée.
    let filter =
        h.state_mut().doc.as_mut().unwrap().add_filter(&bloc, "inverse_tr_lua", "inverse_tr_lua", "Inverser").unwrap();
    h.state_mut().refresh();
    h.run_steps(2);
    assert!(h.state().scripts.insts.contains_key(&filter));
    let (w, _, rgba) = (0..4).map(|_| source_shot(&mut h, &bloc)).last().flatten().unwrap();
    assert!(near(rgba_at(&rgba, w, 10, 10), [0x66, 0x99, 0xCC, 255]), "{:?}", rgba_at(&rgba, w, 10, 10));
    // Le miroir dessine « Bloc » avec son filtre.
    let (w, _, rgba) = (0..2).map(|_| source_shot(&mut h, &miroir)).last().flatten().unwrap();
    assert!(near(rgba_at(&rgba, w, 30, 10), [0x66, 0x99, 0xCC, 255]), "{:?}", rgba_at(&rgba, w, 30, 10));
}

#[test]
fn script_compte_a_rebours_d_obs() {
    use crate::props::Edit;
    let dir = fixture();
    let mut h = harness(&dir);
    let path = obs_script(&dir, "countdown.lua");
    let uid = h.state_mut().script_add(&path).expect("script chargé");
    {
        let s = h.state().scripts.list.iter().find(|s| s.uid == uid).unwrap();
        assert_eq!(s.file, "countdown.lua");
        assert_eq!(s.desc, "Sets a text source to act as a countdown timer when the source is active.\n\nMade by Lain");
        // `script_defaults`
        let d = s.settings_data();
        assert_eq!(d.get_int("duration"), 5);
        assert_eq!(d.get_string("stop_text"), "Starting soon (tm)");
    }
    assert!(script_log(&h).contains("Loaded lua script") || script_log(&h).is_empty());
    // `script_properties` : la liste ne propose que les sources de texte.
    let props = h.state_mut().script_properties(uid);
    {
        let p = props.root.borrow();
        let names: Vec<_> = p.iter().map(|x| x.name().to_owned()).collect();
        assert_eq!(names, ["duration", "source", "stop_text", "reset_button"]);
        let list = p.get("source").unwrap().list().unwrap();
        let items: Vec<_> = list.items.iter().map(|i| i.name.as_deref().unwrap_or("").to_owned()).collect();
        assert_eq!(items, ["Titre"]);
    }
    // Choix de la source puis de la durée : `script_update` à chaque fois,
    // la source est active (scène du programme) et le texte change.
    h.state_mut().scripts_apply_edits(
        uid,
        &props,
        vec![("source".into(), Edit::Str("Titre".into())), ("duration".into(), Edit::Int(1))],
    );
    assert_eq!(source_text(&h, "Titre"), "00:01:00");
    // Minuteur d'une seconde.
    h.run_steps(2);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    h.run_steps(2);
    assert_eq!(source_text(&h, "Titre"), "00:00:59");
    // Bouton « Reset Timer ».
    h.state_mut().scripts_apply_edits(uid, &props, vec![("reset_button".into(), Edit::Click)]);
    assert_eq!(source_text(&h, "Titre"), "00:01:00");
    // Raccourci du script dans les paramètres et enregistrement dans la
    // collection (`modules.scripts-tool`).
    h.state_mut().save_scripts();
    let c = saved(&mut h, &dir);
    let arr = c.resave();
    let tool = arr.get_obj("modules").unwrap().get_array("scripts-tool").unwrap();
    assert_eq!(tool.len(), 1);
    let it = tool.iter().next().unwrap();
    assert_eq!(it.get_string("path"), path);
    let st = it.get_obj("settings").unwrap();
    assert_eq!(st.get_string("source"), "Titre");
    assert_eq!(st.get_int("duration"), 1);
    assert!(st.get_array("reset_hotkey").is_some());
    drop(h);
    // Rechargé avec la collection.
    let h = harness(&dir);
    assert_eq!(h.state().scripts.list.len(), 1);
    assert_eq!(source_text(&h, "Titre"), "00:01:00");
}

#[test]
fn script_evenements_journal_et_erreurs() {
    let dir = fixture();
    let mut h = harness(&dir);
    let code = r#"obs = obslua
function on_event(e)
    if e == obs.OBS_FRONTEND_EVENT_SCENE_CHANGED then
        local s = obs.obs_frontend_get_current_scene()
        print("scène : " .. obs.obs_source_get_name(s))
        obs.obs_source_release(s)
    end
end
function script_load(settings)
    obs.obs_frontend_add_event_callback(on_event)
    obs.script_log(obs.LOG_INFO, "chargé\nsur deux lignes")
    local rec = obs.obs_frontend_get_recording_output()
    print(obs.obs_output_get_name(rec) .. " " .. obs.obs_output_get_id(rec))
    obs.obs_output_release(rec)
end
"#;
    let path = own_script(&dir, "evenements.lua", code);
    h.state_mut().script_add(&path).expect("script chargé");
    let log = script_log(&h);
    assert!(log.contains("\n[evenements.lua] chargé\n[evenements.lua] sur deux lignes"), "{log}");
    assert!(!h.state().scripts_log_open, "une information n'ouvre pas le journal");
    assert!(log.contains("[evenements.lua] simple_file_output mp4_output"), "{log}");
    // Changement de scène du programme : `SCENE_CHANGED`.
    h.state_mut().ws_call("SetCurrentProgramScene", serde_json::json!({"sceneName": "B"}));
    h.run_steps(3);
    assert!(script_log(&h).contains("[evenements.lua] scène : B"), "{}", script_log(&h));
    // Script invalide : erreur au journal, qui s'ouvre seul.
    let bad = own_script(&dir, "casse.lua", "function (\n");
    assert!(h.state_mut().script_add(&bad).is_some(), "le script reste dans la liste, comme dans OBS");
    h.run_steps(2);
    let log = script_log(&h);
    assert!(log.contains("[casse.lua] Error loading file:"), "{log}");
    assert!(h.state().scripts_log_open);
    // Erreur à l'exécution d'un rappel.
    let boom = own_script(
        &dir,
        "boom.lua",
        "obs = obslua\nfunction script_update(s)\n    local x = nil
    x.y = 1\nend\n",
    );
    h.state_mut().script_add(&boom).unwrap();
    // `error` d'OBS journalise sans interrompre.
    let warn = own_script(
        &dir,
        "avertit.lua",
        "error('panne')
print('suite')
",
    );
    h.state_mut().script_add(&warn).unwrap();
    assert!(
        script_log(&h).contains(
            "[avertit.lua] panne
[avertit.lua] suite"
        ),
        "{}",
        script_log(&h)
    );
    assert!(
        script_log(&h).contains("[boom.lua] Failed to call script_update for obs_lua_script_update:"),
        "{}",
        script_log(&h)
    );
}

#[test]
fn script_pause_d_obs_et_fenetre() {
    let dir = fixture();
    let mut h = harness(&dir);
    let path = obs_script(&dir, "pause-scene.lua");
    h.state_mut().script_add(&path).unwrap();
    h.run_steps(2);
    // Outils > Scripts, comme une personne.
    h.get_by_label("Outils").click();
    h.run_steps(2);
    h.get_by_label("Scripts").click();
    h.run_steps(3);
    assert!(h.query_by_label("Scripts chargés").is_some());
    h.get_by_label("pause-scene.lua").click();
    h.run_steps(3);
    assert!(h.query_by_label("Adds the ability to pause recording when switching to a specific scene").is_some());
    assert!(h.query_by_label("Pause Scene").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Fermer").click();
    h.run_steps(2);
    assert!(h.state().scripts_dialog.is_none());
    let ini = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(ini.get_int("scripts-tool", "prevScriptRow"), 0);
}

/// Dossier d'un Python que charge OBS (3.6 à 3.12) : `OBS_RS_TEST_PYTHON`,
/// sinon l'installation par utilisateur de python.org.
fn test_python_dir() -> Option<String> {
    let has_dll = |d: &Path| (6..=12).any(|m| d.join(format!("python3{m}.dll")).exists());
    if let Ok(d) = std::env::var("OBS_RS_TEST_PYTHON")
        && has_dll(Path::new(&d))
    {
        return Some(d);
    }
    let base = PathBuf::from(std::env::var("LOCALAPPDATA").ok()?).join("Programs").join("Python");
    (6..=12).rev().map(|m| base.join(format!("Python3{m}"))).find(|d| has_dll(d)).map(|d| d.to_string_lossy().into())
}

const PYTHON_SCRIPT: &str = r#"import sys
import threading
import obspython as obs

compteur = 0

def script_description():
    return "<b>Script Python</b> d'essai"

def script_defaults(settings):
    obs.obs_data_set_default_int(settings, "n", 5)

def script_properties():
    props = obs.obs_properties_create()
    obs.obs_properties_add_int(props, "n", "Nombre", 0, 100, 1)
    obs.obs_properties_add_button(props, "bouton", "Appuyer", appui)
    return props

def appui(props, prop):
    print("bouton appuyé")
    return True

def tic():
    global compteur
    compteur += 1
    if compteur == 2:
        obs.timer_remove(tic)
        print("minuteur retiré après", compteur)

def boum():
    obs.remove_current_callback()
    raise ValueError("exprès")

def travail():
    s = obs.obs_frontend_get_current_scene()
    print("fil :", obs.obs_source_get_name(s))
    obs.obs_source_release(s)

def script_load(settings):
    print("chargé, n =", obs.obs_data_get_int(settings, "n"))
    print("dossier :", script_path() == __script_dir__, script_path().endswith("/"))
    noms = obs.obs_frontend_get_scene_names()
    print("scènes :", type(noms).__name__, ", ".join(noms))
    a = obs.obs_frontend_get_current_scene()
    b = obs.obs_frontend_get_current_scene()
    print("même scène :", a == b, obs.obs_source_get_name(a))
    obs.obs_source_release(a)
    obs.obs_source_release(b)
    v = obs.vec2()
    v.x = 1.5
    v.y = 2
    print("vec2 :", v.x, type(v.y).__name__)
    d = obs.obs_data_create()
    obs.obs_data_set_double(d, "r", 2.0)
    print("double :", obs.obs_data_get_double(d, "r"))
    obs.obs_data_release(d)
    print("constantes :", obs.LOG_WARNING, obs.OBS_FRONTEND_EVENT_SCENE_CHANGED, obs.OBS_INVALID_HOTKEY_ID)
    print("pas de sources Python :", hasattr(obs, "obs_register_source"))
    obs.script_log(obs.LOG_WARNING, "avertissement\nsur deux lignes")
    sys.stdout.write("morceau ")
    print("final")
    try:
        obs.obs_data_get_int(42, "x")
    except TypeError as e:
        print("TypeError :", e)
    obs.timer_add(tic, 1)
    obs.timer_add(boum, 1)
    threading.Thread(target=travail).start()

def script_update(settings):
    print("mise à jour, n =", obs.obs_data_get_int(settings, "n"))

def script_unload():
    print("déchargé")
"#;

#[test]
fn script_python_obspython() {
    let Some(py) = test_python_dir() else {
        eprintln!("Python 3.6 à 3.12 introuvable : essai sauté");
        return;
    };
    assert!(crate::scripting_python::load(&py), "Python chargé depuis son dossier");
    assert!(crate::scripting_python::version().is_some_and(|v| v.starts_with("3.")));
    let dir = fixture();
    let mut h = harness(&dir);
    let path = own_script(&dir, "essai_python.py", PYTHON_SCRIPT);
    let uid = h.state_mut().script_add(&path).expect("script Python chargé");
    let log = script_log(&h);
    let s = h.state().scripts.list.iter().find(|s| s.uid == uid).unwrap();
    assert_eq!(s.desc, "<b>Script Python</b> d'essai");
    assert!(s.python);
    for want in [
        "[essai_python.py] chargé, n = 5",
        "[essai_python.py] dossier : True True",
        "[essai_python.py] scènes : list A, B, C",
        "[essai_python.py] même scène : True A",
        "[essai_python.py] vec2 : 1.5 float",
        "[essai_python.py] double : 2.0",
        "[essai_python.py] constantes : 200 8 18446744073709551615",
        "[essai_python.py] pas de sources Python : False",
        "[essai_python.py] avertissement\n[essai_python.py] sur deux lignes",
        "[essai_python.py] morceau final",
        "[essai_python.py] TypeError : Error in obs_data_get_int (arg 1)",
        "[essai_python.py] mise à jour, n = 5",
    ] {
        assert!(log.contains(want), "« {want} » manque :\n{log}");
    }
    // Propriétés et bouton (rappel Python, vrai : la vue se recharge).
    let props = h.state_mut().script_properties(uid);
    assert!(props.root.borrow().get("n").is_some() && props.root.borrow().get("bouton").is_some());
    assert!(h.state_mut().script_button(uid, &props, "bouton"));
    assert!(script_log(&h).contains("[essai_python.py] bouton appuyé"));
    // Minuteurs : `tic` deux fois puis retiré, `boum` lève une fois.
    for _ in 0..6 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.run_steps(1);
    }
    let log = script_log(&h);
    assert!(log.contains("[essai_python.py] minuteur retiré après 2"), "{log}");
    // Fil Python : servi par le fil d'OBS, sans script en cours.
    assert!(log.contains("[Unknown Script] fil : A"), "{log}");
    assert_eq!(log.matches("minuteur retiré").count(), 1, "{log}");
    assert!(log.contains("[essai_python.py] Traceback (most recent call last):"), "{log}");
    assert_eq!(log.matches("ValueError: exprès").count(), 1, "{log}");
    assert!(h.state().scripts_log_open, "erreur : le journal du script s'ouvre");
    // Rechargé : le module est relu (`PyImport_ReloadModule`).
    h.state_mut().script_reload(uid);
    assert_eq!(script_log(&h).matches("chargé, n = 5").count(), 2);
    h.state_mut().script_remove(uid);
    assert!(script_log(&h).contains("[essai_python.py] déchargé"));
    // `url-text.py` d'OBS : l'adresse (un fichier, lu par urllib) remplit
    // la source de texte choisie, au bouton « Refresh ».
    std::fs::write(dir.join("texte.txt"), "Bonjour depuis Python").unwrap();
    let before = script_log(&h).len();
    let url = format!("file:///{}", dir.join("texte.txt").to_string_lossy().replace(char::from(92), "/"));
    let uid = h.state_mut().script_add(&obs_script(&dir, "url-text.py")).expect("url-text.py chargé");
    let mut d = obs_data::Data::new();
    d.set_string("url", &url);
    d.set_string("source", "Titre");
    h.state_mut().script_update(uid, Some(&d));
    let props = h.state_mut().script_properties(uid);
    assert_eq!(props.root.borrow().get("source").unwrap().list_item_count(), 1, "une source de texte : Titre");
    assert!(!h.state_mut().script_button(uid, &props, "button"));
    assert_eq!(source_text(&h, "Titre"), "Bonjour depuis Python");
    let after = script_log(&h)[before..].to_owned();
    assert!(!after.contains("Traceback"), "{after}");
    // Onglet « Paramètres Python » : version chargée ; un autre dossier
    // est gardé mais demande de redémarrer.
    h.state_mut().open_scripts();
    h.run_steps(3);
    h.get_by_label("Paramètres Python").click();
    h.run_steps(2);
    let v = crate::scripting_python::version().unwrap();
    h.get_by_label(&format!("Version de Python chargée : {v}"));
    h.state_mut().scripts_python_path_chosen(&py, "C:/Autre/Python");
    h.run_steps(2);
    h.get_by_label("Python est déjà chargé");
    let ini = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(ini.get_string("Python", "Path64bit"), Some("C:/Autre/Python"));
}

/// Effet HLSL qui rend la couleur `mul(float4(1, 0, 0, 0), m)`.
const MATRIX_EFFECT: &str = "uniform float4x4 ViewProj;
uniform float4x4 m;
struct VertData { float4 pos : POSITION; float2 uv : TEXCOORD0; };
VertData VSDefault(VertData v_in)
{
    VertData v_out;
    v_out.pos = mul(float4(v_in.pos.xyz, 1.0), ViewProj);
    v_out.uv = v_in.uv;
    return v_out;
}
float4 PSMat(VertData v_in) : TARGET
{
    return mul(float4(1.0, 0.0, 0.0, 0.0), m);
}
technique Draw { pass { vertex_shader = VSDefault(v_in); pixel_shader = PSMat(v_in); } }
";

#[test]
fn script_matrix4_et_effet() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.state_mut().video = crate::video::Video::new(None);
    std::fs::write(dir.join("mat.effect"), MATRIX_EFFECT).unwrap();
    let file = dir.join("mat.effect").to_string_lossy().replace(char::from(92), "/");
    let code = r#"obs = obslua
bit = require("bit")
local m = obs.matrix4()
obs.matrix4_identity(m)
obs.matrix4_scale3f(m, m, 2, 4, 8)
obs.matrix4_translate3f(m, m, 1, 2, 3)
print("t : " .. m.t.x .. " " .. m.t.y .. " " .. m.t.z .. " " .. m.t.w)
print("det : " .. obs.matrix4_determinant(m))
local inv = obs.matrix4()
print("inverse : " .. tostring(obs.matrix4_inv(inv, m)) .. " " .. inv.x.x .. " " .. inv.t.x)
local p = obs.matrix4()
obs.matrix4_mul(p, m, inv)
print("produit : " .. p.x.x .. " " .. p.y.y .. " " .. p.t.x .. " " .. p.t.w)
local z = obs.matrix4()
print("nulle : " .. tostring(obs.matrix4_inv(inv, z)))
obs.vec4_set(z.y, 5, 6, 7, 8)
local tr = obs.matrix4()
obs.matrix4_transpose(tr, z)
print("transposée : " .. tr.x.y .. " " .. tr.y.x)
src = { id = "mat_lua", output_flags = bit.bor(obs.OBS_SOURCE_VIDEO, obs.OBS_SOURCE_CUSTOM_DRAW) }
src.get_name = function() return "Matrice Lua" end
src.create = function(settings, source)
    local d = {}
    obs.obs_enter_graphics()
    d.effect = obs.gs_effect_create_from_file("FICHIER", nil)
    obs.obs_leave_graphics()
    d.m = obs.matrix4()
    obs.vec4_set(d.m.x, 0.25, 0, 0, 0)
    obs.vec4_set(d.m.y, 0.5, 0, 0, 0)
    obs.vec4_set(d.m.z, 0.75, 0, 0, 0)
    obs.vec4_set(d.m.t, 1, 0, 0, 0)
    return d
end
src.get_width = function(d) return 16 end
src.get_height = function(d) return 16 end
src.video_render = function(d, effect)
    obs.gs_matrix_push()
    local saved = obs.matrix4()
    obs.gs_matrix_get(saved)
    obs.gs_matrix_set(saved)
    obs.gs_effect_set_matrix4(obs.gs_effect_get_param_by_name(d.effect, "m"), d.m)
    while obs.gs_effect_loop(d.effect, "Draw") do
        obs.gs_draw_sprite(nil, 0, 16, 16)
    end
    obs.gs_matrix_pop()
end
obs.obs_register_source(src)
"#
    .replace("FICHIER", &file);
    let path = own_script(&dir, "matrice.lua", &code);
    h.state_mut().script_add(&path).expect("script chargé");
    let log = script_log(&h);
    for want in
        ["t : 1 2 3 1", "det : 64", "inverse : true 0.5 -0.5", "produit : 1 1 0 1", "nulle : false", "transposée : 5 0"]
    {
        assert!(log.contains(want), "« {want} » manque :\n{log}");
    }
    let uuid = add_script_source(&mut h, "mat_lua", "Matrice");
    let Some((w, _, rgba)) = h.state_mut().video.as_mut().and_then(|v| v.script_frame_rgba(&uuid)) else {
        return;
    };
    // `mul(ligne, m)` lit la première colonne de chaque ligne de `m`.
    assert!(near(rgba_at(&rgba, w, 8, 8), [64, 128, 191, 255]), "{:?}", rgba_at(&rgba, w, 8, 8));
}

/// Mode sans échec : scripts ni chargés ni réécrits (leurs données restent
/// dans la collection), pas d'outil Scripts, « Redémarrer normalement »
/// dans l'Aide et avis du serveur WebSocket.
#[test]
fn mode_sans_echec() {
    let dir = fixture();
    let mut h = harness(&dir);
    let code = "obs = obslua\nfunction script_description() return \"essai\" end\n";
    let path = own_script(&dir, "sans_echec.lua", code);
    h.state_mut().script_add(&path).expect("script chargé");
    h.state_mut().save_scripts();
    // Aide, mode normal.
    h.get_by_label("Aide").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Redémarrer en mode sans échec").is_some());
    h.get_by_label_contains("Redémarrer en mode sans échec").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("plugins tiers, scripts et WebSockets désactivés").is_some());
    h.get_by_label("Non").click();
    h.run_steps(3);
    assert!(h.state().relaunch.is_none() && !h.state().restart_ask);

    // Passage en mode sans échec, collection relue.
    h.state_mut().safe_mode = true;
    h.state_mut().ws_off_safe = true;
    h.state_mut().unload_scripts();
    h.state_mut().load_scripts();
    assert!(h.state().scripts.list.is_empty(), "aucun script chargé");
    h.state_mut().save_scripts();
    let c = saved(&mut h, &dir);
    let arr = c.resave();
    let tool = arr.get_obj("modules").unwrap().get_array("scripts-tool").unwrap();
    assert_eq!(tool.len(), 1, "données des scripts gardées");
    assert_eq!(tool.iter().next().unwrap().get_string("path"), path);

    h.get_by_label("Outils").click();
    h.run_steps(3);
    assert!(h.query_by_label("Paramètres du serveur WebSocket").is_some());
    assert!(h.query_by_label("Scripts").is_none(), "pas d'outil Scripts");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.get_by_label("Aide").click();
    h.run_steps(3);
    h.get_by_label_contains("Redémarrer normalement").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Souhaitez-vous redémarrer OBS normalement ?").is_some());
    h.get_by_label("Oui").click();
    h.run_steps(3);
    assert_eq!(h.state().relaunch, Some(false), "relance sans --safe-mode");

    // Serveur WebSocket : case décochée et avis ; « OK » lève la retenue.
    h.state_mut().ws_cfg.server_enabled = true;
    h.state_mut().open_ws_dialog();
    h.run_steps(3);
    assert!(!h.state().ws_dialog.as_ref().unwrap().enabled);
    assert!(h.query_by_label("Le serveur ne démarre pas automatiquement quand le Mode Sécurisé est activé.").is_some());
}

/// Processus enfant de la capture de jeu : la fenêtre D3D11 d'essai.
#[test]
fn jeu_d_essai_enfant() {
    obs_platform::gamecap::test_game::run_child();
}

/// Capture de jeu pour de vrai : le crochet d'OBS injecté dans une fenêtre
/// D3D11 d'un autre processus (mode « fenêtre »), son image au programme à
/// 1:1, le son de la source tourné vers la fenêtre accrochée ; puis le mode
/// raccourci : « Arrêter la capture », puis « Capturer la fenêtre au premier
/// plan » sur la même fenêtre.
#[test]
fn capture_de_jeu_reelle() {
    use obs_platform::gamecap::test_game;
    if std::env::var(test_game::ENV).is_ok() {
        return;
    }
    if !Path::new(r"C:\Program Files\obs-studio\data\obs-plugins\win-capture\graphics-hook64.dll").is_file() {
        eprintln!("crochet d'OBS absent : test sauté");
        return;
    }
    let title = format!("obs-rs essai capture de jeu {}", std::process::id());
    let rgb: u32 = 0x2050A0;
    let Ok(mut child) = test_game::spawn("ui_tests::jeu_d_essai_enfant", &title, rgb) else {
        eprintln!("processus enfant impossible : test sauté");
        return;
    };
    let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    let info = obs_platform::capture::WindowInfo { title: title.clone(), class: test_game::CLASS.into(), exe };
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let uuid = "00000000-0000-4000-8000-0000000000e1";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Jeu", "uuid": uuid, "id": "game_capture", "versioned_id": "game_capture",
        "settings": {"capture_mode": "window", "window": info.encoded(), "priority": 1, "anti_cheat_hook": false,
                     "hook_rate": 3, "capture_cursor": false, "capture_audio": true}
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Jeu", "source_uuid": uuid, "id": 3, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        let _ = child.kill();
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    let [_, r, g, b] = rgb.to_be_bytes();
    let same = |px: &[u8], i: usize| px[i].abs_diff(r) <= 1 && px[i + 1].abs_diff(g) <= 1 && px[i + 2].abs_diff(b) <= 1;
    let wait = |h: &mut Harness<'static, App>, child: &mut std::process::Child, what: &str| {
        let start = std::time::Instant::now();
        loop {
            h.run_steps(1);
            let ready = h.state().video.as_ref().unwrap().game_frame(uuid).is_some_and(|(f, _)| {
                let obs_platform::screen::Pixels::Rgba8(px) = &f.pixels else { return false };
                same(px, ((f.height / 2 * f.width + f.width / 2) * 4) as usize)
            });
            if ready {
                return;
            }
            if start.elapsed().as_secs() >= 15 {
                let _ = child.kill();
                panic!("jeu d'essai jamais capturé ({what})");
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    };
    wait(&mut h, &mut child, "mode fenêtre");
    h.run_steps(1);
    {
        let v = h.state().video.as_ref().unwrap();
        let (frame, size) = v.game_frame(uuid).unwrap();
        assert_eq!(size, (frame.width, frame.height), "taille de l'image du jeu");
        let obs_platform::screen::Pixels::Rgba8(px) = &frame.pixels else { panic!("image 8 bits attendue") };
        let (w, hgt, img) = v.read(crate::video::Video::OUTPUT).unwrap();
        let (cw, ch) = (w.min(frame.width), hgt.min(frame.height));
        for &(fx, fy) in &[(0.1, 0.1), (0.5, 0.5), (0.9, 0.2), (0.3, 0.8)] {
            let (x, y) = ((cw as f32 * fx) as usize, (ch as f32 * fy) as usize);
            let o = (y * w as usize + x) * 4;
            let f = (y * frame.width as usize + x) * 4;
            assert!(same(px, f), "image du jeu en ({x}, {y})");
            for c in 0..3 {
                assert!(img[o + c].abs_diff(px[f + c]) <= 1, "pixel ({x}, {y}) canal {c}");
            }
            assert_eq!(img[o + 3], 255, "opaque");
        }
        let hooked = v.game_hooked(uuid).expect("jeu accroché");
        assert_eq!(hooked.title, title);
        // Le son de la source suit la fenêtre accrochée.
        let src = h.state().loaded.as_ref().unwrap().source(uuid).unwrap().clone();
        let t = crate::audio::process_target(&src).unwrap();
        assert_eq!(t.priority, 0);
        assert_eq!(obs_platform::capture::WindowInfo::decode(&t.window).unwrap().title, title);
    }
    // Mode raccourci : rien avant la touche, puis la fenêtre au premier plan.
    let hwnd =
        obs_platform::wincap::find_window(obs_platform::capture::SearchMode::IncludeMinimized, 1, &info).unwrap();
    h.state_mut().doc.as_mut().unwrap().edit_source_quiet(uuid, |s| s.settings.set_string("capture_mode", "hotkey"));
    h.state_mut().refresh();
    h.run_steps(3);
    assert!(h.state().video.as_ref().unwrap().game_frame(uuid).is_none(), "mode raccourci : rien sans la touche");
    h.state().hk_queue.lock().unwrap().push(crate::scene_hotkeys::Action::Game {
        uuid: uuid.into(),
        start: true,
        foreground: hwnd,
    });
    wait(&mut h, &mut child, "mode raccourci");
    h.state().hk_queue.lock().unwrap().push(crate::scene_hotkeys::Action::Game {
        uuid: uuid.into(),
        start: false,
        foreground: 0,
    });
    h.run_steps(3);
    assert!(h.state().video.as_ref().unwrap().game_frame(uuid).is_none(), "« Arrêter la capture »");
    // Raccourcis de la source rangés avec elle.
    assert!(h.state().source_hk.iter().any(|k| k.uuid == uuid && k.ids.len() == 2));
    let _ = child.kill();
}

/// Une source navigateur réelle (CEF d'OBS) dans le programme : page
/// locale rendue à 1:1, CSS personnalisée, `window.obsstudio` qui lit la
/// scène au programme, son redirigé vers sa tranche du mixeur, événement
/// envoyé à la page, puis « Rafraîchir le cache de cette page » par son
/// raccourci.
#[test]
fn source_navigateur_reelle() {
    let _cef = CEF.lock().unwrap_or_else(|e| e.into_inner());
    let Some(files) = crate::video::browser_files_dir() else {
        eprintln!("OBS absent : test sauté");
        return;
    };
    if !obs_platform::cef::files_present(&files) {
        eprintln!("CEF d'OBS absent : test sauté");
        return;
    }
    let dir = fixture();
    let page = dir.join("page navigateur.html");
    std::fs::write(
        &page,
        r#"<html><head></head><body><script>
        window.obsstudio.getCurrentScene(function (s) {
          document.body.style.background = s.width > 0 ? 'rgb(0,0,255)' : 'rgb(255,0,0)';
          document.title = s.name;
        });
        window.addEventListener('essai', function (e) {
          document.body.style.background = e.detail.ok ? 'rgb(255,0,255)' : 'rgb(255,0,0)';
        });
        document.addEventListener('mousedown', function (e) {
          document.body.style.background = e.button == 0 ? 'rgb(255,255,0)' : 'rgb(255,0,0)';
        });
        document.addEventListener('keydown', function (e) {
          if (e.keyCode == 75) document.body.style.background = 'rgb(0,255,255)';
        });
        const ctx = new AudioContext();
        const osc = ctx.createOscillator();
        osc.connect(ctx.destination);
        osc.start();
        </script></body></html>"#,
    )
    .unwrap();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let uuid = "00000000-0000-4000-8000-0000000000b1";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Page", "uuid": uuid, "id": "browser_source", "versioned_id": "browser_source",
        "settings": {"is_local_file": true, "local_file": page.to_string_lossy().replace('\\', "/"),
                     "width": 64, "height": 48, "reroute_audio": true, "webpage_control_level": 2,
                     "css": "html { background: rgb(0, 255, 0); } body { margin: 0; height: 50%; }"}
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Page", "source_uuid": uuid, "id": 3, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    let wait = |h: &mut Harness<'static, App>, top: [u8; 4], what: &str| {
        let start = std::time::Instant::now();
        loop {
            h.run_steps(1);
            let ok = h.state().video.as_ref().unwrap().browser_frame(uuid).is_some_and(|f| {
                let obs_platform::screen::Pixels::Rgba8(px) = &f.pixels else { return false };
                px[(5 * 64 + 32) * 4..][..4] == top && px[(40 * 64 + 32) * 4..][..4] == [0, 255, 0, 255]
            });
            if ok {
                return;
            }
            assert!(start.elapsed().as_secs() < 30, "page jamais rendue ({what})");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    // `getCurrentScene` a répondu (largeur du canevas) : haut bleu ; CSS :
    // bas vert.
    wait(&mut h, [0, 0, 255, 255], "getCurrentScene");
    h.run_steps(2);
    {
        let v = h.state().video.as_ref().unwrap();
        let f = v.browser_frame(uuid).unwrap();
        assert_eq!((f.width, f.height), (64, 48));
        let obs_platform::screen::Pixels::Rgba8(px) = &f.pixels else { panic!("image 8 bits attendue") };
        let (w, _, img) = v.read(crate::video::Video::OUTPUT).unwrap();
        for &(x, y) in &[(1usize, 1usize), (32, 5), (60, 20), (10, 30), (63, 47)] {
            let o = (y * w as usize + x) * 4;
            let p = (y * 64 + x) * 4;
            assert_eq!(&img[o..o + 4], &px[p..p + 4], "pixel ({x}, {y}) du programme");
        }
    }
    // Son de la page : dans la tranche de la source.
    let start = std::time::Instant::now();
    while crate::audio::feed_format(uuid).is_none() {
        assert!(start.elapsed().as_secs() < 15, "son de la page jamais reçu");
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(crate::audio::feed_format(uuid).unwrap().1, 2);
    // `CallVendorRequest` obs-browser / `emit_event` : `DispatchJSEvent`,
    // l'objet JSON arrive dans `e.detail`.
    let r = h.state_mut().ws_call(
        "CallVendorRequest",
        serde_json::json!({"vendorName": "obs-browser", "requestType": "emit_event",
                           "requestData": {"event_name": "essai", "event_data": {"ok": true}}}),
    );
    assert_eq!(
        r.data,
        Some(serde_json::json!({"vendorName": "obs-browser", "requestType": "emit_event", "responseData": {}}))
    );
    let r = h.state_mut().ws_call("CallVendorRequest", serde_json::json!({"vendorName": "x", "requestType": "y"}));
    assert_eq!((r.code, r.comment.as_str()), (600, "No vendor was found by that name."));
    wait(&mut h, [255, 0, 255, 255], "événement");
    // Interagir : clic, puis touche « K » avec le focus.
    {
        let v = h.state().video.as_ref().unwrap();
        v.browser_mouse_click(uuid, 10, 10, 0, 0, false, 1);
        v.browser_mouse_click(uuid, 10, 10, 0, 0, true, 1);
    }
    wait(&mut h, [255, 255, 0, 255], "clic");
    {
        let v = h.state().video.as_ref().unwrap();
        v.browser_focus(uuid, true);
        v.browser_key(uuid, 0x4B, 0, "k", false);
        v.browser_key(uuid, 0x4B, 0, "k", true);
    }
    wait(&mut h, [0, 255, 255, 255], "touche");
    // Raccourci « Rafraîchir le cache de cette page » : la page recharge et
    // redemande la scène.
    assert!(h.state().source_hk.iter().any(|k| k.uuid == uuid && k.ids.len() == 1));
    h.state().hk_queue.lock().unwrap().push(crate::scene_hotkeys::Action::BrowserRefresh(uuid.into()));
    wait(&mut h, [0, 0, 255, 255], "rafraîchissement");
    // Fenêtre « Intéragir avec 'Page' » : un clic dans la vue arrive à la
    // page.
    h.state_mut().open_interaction(uuid);
    h.run_steps(2);
    let win = h.get_by_label("Intéragir avec 'Page'").rect();
    let at = win.center() + egui::vec2(0.0, 12.0);
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    wait(&mut h, [255, 255, 0, 255], "clic dans la fenêtre Interagir");
    // Sans arrêter le moteur : les autres essais du processus s'en servent.
    h.state_mut().browser_close();
    assert!(!h.state().video.as_ref().unwrap().has_browsers());
}

/// L'aperçu passe par la texture partagée avec egui (interface en wgpu) :
/// une couleur unie s'affiche à l'écran avec sa vraie valeur, pas
/// assombrie par une lecture sRGB de plus.
#[test]
fn apercu_wgpu_aux_bonnes_couleurs() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for s in json["sources"].as_array_mut().unwrap() {
        if s["name"] == "Fond" {
            // Gris 128 (ABGR).
            s["settings"] = serde_json::json!({"color": 0xFF80_8080u32});
        }
    }
    std::fs::write(&path, json.to_string()).unwrap();
    let d = dir.clone();
    let mut h = Harness::builder()
        .with_size([1500.0, 920.0])
        .with_step_dt(0.25)
        .with_max_steps(400)
        .with_accessibility_check(false)
        .wgpu()
        .build_eframe(move |cc| {
            let mut app = App::build(&cc.egui_ctx, Some(d), true);
            app.video = crate::video::Video::new(cc.wgpu_render_state.clone());
            app
        });
    if !h.state().video.as_ref().is_some_and(crate::video::Video::shares_textures) {
        eprintln!("pas de GPU : test sauté");
        return;
    }
    h.run_steps(8);
    let img = h.render().expect("rendu wgpu");
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        img.save(p).unwrap();
    }
    let gray = img.pixels().filter(|p| (0..3).all(|c| p[c].abs_diff(128) <= 2)).count();
    let dark = img.pixels().filter(|p| (0..3).all(|c| p[c].abs_diff(55) <= 2)).count();
    assert!(gray > 20_000, "gris 128 à l'écran : {gray} pixels (gris 55 : {dark})");
}

/// Bloc Chat sans chaîne : le formulaire « Suivre une chaîne » est dans le
/// bloc lui-même (un nom invalide est refusé sans rien ouvrir) ; le bloc
/// Activité vide n'a pas de barre de recherche.
#[test]
fn chat_vide_avec_formulaire() {
    let dir = fixture();
    let mut h = harness(&dir);
    assert!(h.state().chat.settings.channels.is_empty());
    assert!(h.query_by_label("Aucune chaîne suivie").is_some());
    assert!(h.query_by_label_contains("Rechercher un pseudo").is_none());
    h.get_by_label("Chaîne (nom ou adresse)").click();
    h.run_steps(1);
    h.get_by_label("Chaîne (nom ou adresse)").type_text("nom invalide !");
    h.run_steps(1);
    h.get_by_label("Suivre cette chaîne").click();
    h.run_steps(2);
    assert!(h.query_by_label_contains("n'a que des lettres").is_some());
    assert!(h.state().chat.settings.channels.is_empty());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
}

/// Page « Compte » : adresse du site, « Avec un code », code à entrer sur le
/// site, puis le compte et ses chaînes liées (site d'essai local).
#[test]
fn compte_du_site_dans_l_interface() {
    let site = crate::account::tests::FakeSite::start();
    let dir = fixture();
    let mut h = harness(&dir);
    h.get_by_label("Compte").click();
    h.run_steps(3);
    h.get_by_label("Adresse du site").click();
    h.run_steps(1);
    h.get_by_label("Adresse du site").type_text(&site.url);
    h.run_steps(1);
    h.get_by_label_contains("Avec un code").click();
    let start = std::time::Instant::now();
    while h.query_by_label("WDJB-MJHT").is_none() {
        assert!(start.elapsed().as_secs() < 10, "code jamais affiché");
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(h.query_by_label_contains("Ouvrir la page").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    while h.query_by_label("Kisiloff").is_none() {
        assert!(start.elapsed().as_secs() < 15, "compte jamais affiché");
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(h.query_by_label_contains("TikTok  Moi").is_some());
    assert!(h.query_by_label_contains("Twitch  moi_tv").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label_contains("Se déconnecter").click();
    h.run_steps(2);
    assert!(h.state().account.profile().is_none());
}

/// Filtre « Plug-in VST 2.x » d'obs-vst sur un vrai plug-in (FabFilter
/// Pro-G, s'il est installé) : chargé avec la collection, le son de la
/// tranche passe par lui (porte fermée sur un signal faible), son état part
/// dans la collection (`chunk_data`, `chunk_hash`) et revient au
/// rechargement ; l'interface s'ouvre par le bouton des propriétés et se
/// ferme par sa croix.
#[test]
fn filtre_vst_reel() {
    let Some(plugin) = crate::vst_filter::tests::fabfilter("FabFilter Pro-G") else {
        eprintln!("pas de plug-in VST 2 : test sauté");
        return;
    };
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let uuid = "00000000-0000-4000-8000-0000000000d0";
    let fu = "00000000-0000-4000-8000-0000000000d1";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Voix", "uuid": uuid, "id": "ffmpeg_source", "versioned_id": "ffmpeg_source", "settings": {},
        "mixers": 1,
        "filters": [{"name": "Porte", "uuid": fu, "id": "vst_filter", "versioned_id": "vst_filter",
                     "settings": {"plugin_path": plugin}}]
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Voix", "source_uuid": uuid, "id": 4, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let e = crate::vst_filter::effect(fu).expect("plug-in chargé avec la collection");
    assert!(e.name.contains("Pro-G"), "{}", e.name);

    // Le son de la tranche passe par le plug-in.
    let frames = 1024;
    let quiet: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.05).sin() * 0.0005).collect();
    let rms = |p: &[f32]| (p.iter().map(|v| v * v).sum::<f32>() / p.len() as f32).sqrt();
    let mut out = Vec::new();
    {
        let strip = h.state().strips.iter().find(|s| s.uuid == uuid).expect("tranche de la source");
        let mut chain = strip.chain.lock().unwrap();
        chain.set_info(obs_audio::filters::AudioInfo { sample_rate: 44100, channels: 2 });
        assert_eq!(chain.problem(0), None);
        assert_eq!(chain.applied(), vec!["Porte".to_owned()]);
        for _ in 0..80 {
            let mut p = obs_audio::filters::AudioPacket { planes: vec![quiet.clone(); 2], frames, timestamp: 0 };
            assert!(chain.process(&mut p));
            out = p.planes[0].clone();
        }
    }
    assert_eq!(e.sample_rate(), 44100.0, "réglé à la fréquence de la tranche");
    assert!(rms(&out) < rms(&quiet) * 0.5, "{} → {}", rms(&quiet), rms(&out));

    // État enregistré à l'écriture de la collection, puis relu.
    assert!(e.num_params() > 0);
    let v = if e.parameter(0).unwrap() > 0.5 { 0.1 } else { 0.9 };
    e.set_parameter(0, v);
    let v = e.parameter(0).unwrap();
    h.state_mut().vst_save();
    let c = saved(&mut h, &dir);
    let src = c.sources().into_iter().find(|s| s.uuid == uuid).unwrap();
    let s = &src.filters[0].settings;
    assert!(!s.get_string("chunk_data").is_empty());
    assert_eq!(s.get_string("chunk_hash"), obs_platform::vst::file_md5(&plugin));
    assert_eq!(s.get_string("chunk_hash").len(), 32);
    drop(e);
    drop(h);
    assert!(crate::vst_filter::effect(fu).is_none(), "déchargé avec l'application");
    let mut h = harness(&dir);
    let e = crate::vst_filter::effect(fu).expect("rechargé");
    assert!((e.parameter(0).unwrap() - v).abs() < 1e-4, "{:?} au lieu de {v}", e.parameter(0));

    // Interface : bouton des propriétés, puis croix de la fenêtre.
    h.state_mut().open_filters(uuid);
    h.run_steps(3);
    assert!(h.query_by_label("Fermer l'interface graphique du plug-in").is_none());
    h.get_by_label("Afficher l'interface graphique du plug-in").click();
    h.run_steps(3);
    let frame = e.editor_window().expect("interface ouverte");
    assert!(obs_platform::vst::frame_visible(frame));
    assert!(h.query_by_label("Fermer l'interface graphique du plug-in").is_some());
    assert!(h.query_by_label("Afficher l'interface graphique du plug-in").is_none());
    obs_platform::vst::send_close(frame);
    h.run_steps(3);
    assert!(!e.is_editor_open());
    assert!(!obs_platform::vst::frame_visible(frame));
    assert!(h.query_by_label("Afficher l'interface graphique du plug-in").is_some());
}

/// Multistream réel : le service principal et une seconde plateforme
/// (deux serveurs RTMP locaux, le FFmpeg d'OBS en écoute) reçoivent la même
/// image H.264 et le même son AAC ; une troisième destination sans adresse
/// échoue seule, signalée, sans couper les autres.
#[test]
fn multistream_reel() {
    let Some(bin) = crate::outputs::bin_dir() else {
        eprintln!("OBS introuvable : test sauté");
        return;
    };
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]\nName=Essai\n\n[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=160\nOutputCY=90\nFPSCommon=30\n\n\
         [Output]\nMode=Simple\n\n[SimpleOutput]\nStreamEncoder=x264\nVBitrate=600\nABitrate=128\n",
    )
    .unwrap();
    let port = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (p1, p2) = (port(), port());
    let main = format!("rtmp://127.0.0.1:{p1}/live");
    let second = format!("rtmp://127.0.0.1:{p2}/live");
    std::fs::write(
        prof.join("service.json"),
        format!(r#"{{"type":"rtmp_custom","settings":{{"server":"{main}","key":"cle"}}}}"#),
    )
    .unwrap();
    use crate::multistream::{CUSTOM, Destination};
    crate::multistream::save(
        &prof,
        &[
            Destination {
                name: "Seconde".into(),
                enabled: true,
                service: CUSTOM.into(),
                server: second.clone(),
                key: "cle2".into(),
                vertical: false,
            },
            Destination { name: "Cassée".into(), enabled: true, service: CUSTOM.into(), ..Default::default() },
            Destination {
                name: "Coupée".into(),
                enabled: false,
                service: CUSTOM.into(),
                server: "rtmp://127.0.0.1:1/x".into(),
                key: "k".into(),
                vertical: false,
            },
        ],
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let listen = |url: String| {
        let b = bin.clone();
        std::thread::spawn(move || obs_platform::encode::probe_with(&b, &url, &[("listen", "1"), ("timeout", "20")]))
    };
    let rx1 = listen(format!("{main}/cle"));
    let rx2 = listen(format!("{second}/cle2"));
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    h.get_by_label("Commencer le streaming").click();
    h.run_steps(1);
    if h.state().stream_ui.ask == Some(crate::streaming_ui::Ask::NoSources) {
        h.get_by_label("Oui").click();
        h.run_steps(1);
    }
    // Fenêtre « Passer en direct » (destinations du multistream).
    if h.state().golive.is_some() {
        h.run_steps(2);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Passer en direct").click();
        h.run_steps(1);
    }
    let live = |h: &Harness<'static, App>| {
        h.state().stream_ui.stream.as_ref().is_some_and(|s| {
            s.stats.was_live.load(Ordering::Acquire)
                && s.extras.iter().any(|x| x.name == "Seconde" && x.stats.was_live.load(Ordering::Acquire))
        })
    };
    let t0 = std::time::Instant::now();
    while !live(&h) {
        assert!(t0.elapsed().as_secs() < 15, "{:?}", h.state().stream_ui.error);
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    {
        let s = h.state().stream_ui.stream.as_ref().unwrap();
        let names: Vec<&str> = s.extras.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["Seconde", "Cassée"], "la destination coupée ne part pas");
        assert!(s.extras[1].failure().is_some());
    }
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    assert!(h.query_by_label("Seconde").is_some(), "pastille de la plateforme");
    assert!(h.query_by_label_contains("« Cassée » ne diffuse pas").is_some(), "échec signalé");
    assert!(h.state().streaming_active(), "le reste continue");
    h.get_by_label("Arrêter le streaming").click();
    h.run_steps(1);
    let t0 = std::time::Instant::now();
    while h.state().streaming_active() {
        assert!(t0.elapsed().as_secs() < 15);
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    assert!(h.state().stream_ui.error.is_none(), "{:?}", h.state().stream_ui.error);
    for rx in [rx1, rx2] {
        let (fmt, got) = rx.join().unwrap().expect("réception");
        assert_eq!(fmt, "flv");
        assert!(got.iter().any(|(n, c)| n == "h264" && *c >= 30), "{got:?}");
        assert!(got.iter().any(|(n, c)| n == "aac" && *c >= 30), "{got:?}");
    }
}

/// Vidéo multipiste de bout en bout, dans l'interface : le service ne
/// répond pas (question « continuer sans »), puis il répond avec un
/// avertissement à confirmer ; ses trois qualités arrivent alors, rendues
/// par la carte graphique, dans une seule connexion RTMP.
#[test]
fn diffusion_multipiste() {
    use crate::multitrack::tests::{fake_service, sample};
    let Some(bin) = crate::outputs::bin_dir() else { return };
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    let plugin = crate::services::config_dir(&dir);
    for d in [&prof, &plugin] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(
        prof.join("basic.ini"),
        "[General]\nName=Essai\n\n[Video]\nBaseCX=640\nBaseCY=360\nOutputCX=320\nOutputCY=180\nFPSCommon=30\n\n\
         [Output]\nMode=Simple\n\n[SimpleOutput]\nStreamEncoder=x264\nVBitrate=600\nABitrate=128\n\n\
         [Stream1]\nEnableMultitrackVideo=true\n",
    )
    .unwrap();
    let port = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let server = format!("rtmp://127.0.0.1:{}/live", port());
    std::fs::write(
        prof.join("service.json"),
        serde_json::json!({ "type": "rtmp_common",
            "settings": { "service": "Plateforme d'essai", "server": server, "key": "cle" } })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let services = |url: &str| {
        let list = serde_json::json!({ "format_version": 5, "services": [{
            "name": "Plateforme d'essai", "common": true,
            "multitrack_video_configuration_url": url, "multitrack_video_name": "Diffusion étendue",
            "servers": [{ "name": "Local", "url": server }], "supported video codecs": ["h264"] }] });
        std::fs::write(plugin.join("services.json"), list.to_string()).unwrap();
    };
    services(&format!("http://127.0.0.1:{}/config", port()));
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else { return };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let start = |h: &mut Harness<'static, App>, text: &str| {
        h.get_by_label("Commencer le streaming").click();
        h.run_steps(1);
        if h.state().stream_ui.ask == Some(crate::streaming_ui::Ask::NoSources) {
            h.get_by_label("Oui").click();
            h.run_steps(1);
        }
        let t0 = std::time::Instant::now();
        while h.state().stream_ui.mt_ask.is_none() {
            assert!(t0.elapsed().as_secs() < 20, "{:?}", h.state().stream_ui.error);
            std::thread::sleep(std::time::Duration::from_millis(25));
            h.run_steps(1);
        }
        h.run_steps(3);
        assert!(h.query_by_label_contains(text).is_some(), "{text}");
    };
    start(&mut h, "continuer le flux sans Diffusion étendue");
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Non").click();
    h.run_steps(2);
    assert!(h.state().stream_ui.mt_ask.is_none() && !h.state().streaming_active());
    // Le service répond, avec un avertissement.
    let mut answer = sample(&server);
    answer["status"] = serde_json::json!({ "result": "warning", "html_en_us": "<p>Pilote ancien.</p>" });
    let (url, asked) = fake_service(answer);
    services(&url);
    let listener = {
        let (b, url) = (bin.clone(), format!("{server}/cle"));
        std::thread::spawn(move || obs_platform::encode::probe_with(&b, &url, &[("listen", "1"), ("timeout", "30")]))
    };
    start(&mut h, "Pilote ancien.");
    let post = asked.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(post["authentication"], "cle");
    assert_eq!(post["preferences"]["canvases"][0]["width"], 320);
    h.get_by_label("Oui").click();
    h.run_steps(1);
    let t0 = std::time::Instant::now();
    let mut live = None;
    while live.is_none_or(|t: std::time::Instant| t.elapsed().as_secs() < 4) {
        assert!(t0.elapsed().as_secs() < 25, "{:?}", h.state().stream_ui.error);
        let on = h.state().stream_ui.stream.as_ref().is_some_and(|s| s.stats.was_live.load(Ordering::Acquire));
        if on && live.is_none() {
            live = Some(std::time::Instant::now());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(1);
    }
    h.get_by_label("Arrêter le streaming").click();
    h.run_steps(1);
    let t0 = std::time::Instant::now();
    while h.state().streaming_active() {
        assert!(t0.elapsed().as_secs() < 15);
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    assert!(h.state().stream_ui.error.is_none(), "{:?}", h.state().stream_ui.error);
    let (_, got) = listener.join().unwrap().expect("réception");
    let count = |n: &str| got.iter().filter(|t| t.0 == n).map(|t| t.1).collect::<Vec<_>>();
    let (video, audio) = (count("h264"), count("aac"));
    assert_eq!((video.len(), audio.len()), (3, 1), "{got:?}");
    assert!(video[0] >= 20 && video[0].abs_diff(video[1]) <= 2, "{got:?}");
    assert!(video[2] * 2 >= video[0] - 4 && video[2] * 2 <= video[0] + 4, "{got:?}");
}

/// Actions YouTube par le site du compte : le stream demande d'abord une
/// diffusion ; celle choisie donne sa clé, le bouton « Passer en direct »
/// attend que YouTube reçoive le flux, puis « Arrêter le direct » finit.
#[test]
fn actions_youtube() {
    let Some(bin) = crate::outputs::bin_dir() else { return };
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]\nName=Essai\n\n[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=160\nOutputCY=90\nFPSCommon=30\n\n\
         [Output]\nMode=Simple\n\n[SimpleOutput]\nStreamEncoder=x264\nVBitrate=600\nABitrate=128\n",
    )
    .unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let server = format!("rtmp://127.0.0.1:{port}/live");
    let plugin = crate::services::config_dir(&dir);
    std::fs::create_dir_all(&plugin).unwrap();
    let list = serde_json::json!({ "format_version": 5, "services": [{ "name": "YouTube - RTMPS", "common": true,
        "servers": [{ "name": "Local", "url": server }], "supported video codecs": ["h264"] }] });
    std::fs::write(plugin.join("services.json"), list.to_string()).unwrap();
    let service = serde_json::json!({ "type": "rtmp_common",
        "settings": { "service": "YouTube - RTMPS", "server": server, "key": "" } });
    std::fs::write(prof.join("service.json"), service.to_string()).unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n\
         [BasicWindow]\nObsRsGoLiveWindow=false\n",
    )
    .unwrap();
    let site = crate::account::tests::FakeSite::start();
    site.youtube.store(true, Ordering::Release);
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else { return };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    assert!(h.query_by_label("Gérer la diffusion").is_none(), "sans compte");
    h.state_mut().account.site_edit = site.url.clone();
    h.state_mut().account.sign_in();
    let wait = |h: &mut Harness<'static, App>, what: &str, ok: &dyn Fn(&Harness<'static, App>) -> bool| {
        let t0 = std::time::Instant::now();
        while !ok(h) {
            assert!(t0.elapsed().as_secs() < 20, "{what} : {:?}", h.state().stream_ui.error);
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.run_steps(1);
        }
    };
    wait(&mut h, "compte", &|h| h.state().account.profile().is_some());
    h.run_steps(2);
    // Une diffusion planifiée : rien à diffuser tout de suite.
    h.get_by_label("Gérer la diffusion").click();
    h.run_steps(2);
    wait(&mut h, "chaîne", &|h| h.state().youtube.window.as_ref().is_some_and(|w| w.info.broadcasts.len() == 2));
    {
        let f = &mut h.state_mut().youtube.window.as_mut().unwrap().form;
        (f.title, f.kids, f.later) = ("refus".into(), Some(false), true);
        f.at.year = 2031;
        f.remember = true;
    }
    h.run_steps(12);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Refus de YouTube, expliqué comme OBS.
    h.get_by_label("Programmer la diffusion").click();
    h.run_steps(1);
    wait(&mut h, "refus", &|h| h.query_by_label_contains("n'est pas activée sur la chaîne").is_some());
    h.state_mut().youtube.window.as_mut().unwrap().form.title = "Grande soirée".into();
    h.run_steps(2);
    h.get_by_label("Programmer la diffusion").click();
    h.run_steps(1);
    wait(&mut h, "créée", &|h| h.query_by_label("Évènement créé avec succès.").is_some());
    h.get_by_label("OK").click();
    h.run_steps(2);
    assert!(h.state().youtube.window.is_none() && !h.state().youtube.ready);
    let calls = site.calls.lock().unwrap().join("\n");
    assert!(calls.contains("bind=0") && calls.contains("scheduled_start=2031-"), "{calls}");
    let c = obs_config::Config::open(prof.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(c.get_string("YouTube", "Title"), Some("Grande soirée"));
    // Commencer le streaming : la fenêtre s'ouvre, la diffusion prévue
    // (démarrage et arrêt manuels) est choisie.
    let listener = {
        let (b, url) = (bin.clone(), format!("{server}/cle"));
        std::thread::spawn(move || obs_platform::encode::probe_with(&b, &url, &[("listen", "1"), ("timeout", "40")]))
    };
    h.get_by_label("Commencer le streaming").click();
    h.run_steps(1);
    if h.state().stream_ui.ask == Some(crate::streaming_ui::Ask::NoSources) {
        h.get_by_label("Oui").click();
        h.run_steps(1);
    }
    assert!(h.state().youtube.window.is_some());
    wait(&mut h, "liste", &|h| h.state().youtube.window.as_ref().is_some_and(|w| w.info.broadcasts.len() == 2));
    h.get_by_label("Sélectionner une diffusion existante").click();
    h.run_steps(2);
    h.get_by_label("Soirée prévue").click();
    h.run_steps(2);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Sélectionnez la diffusion et démarrez le streaming").click();
    h.run_steps(1);
    wait(&mut h, "flux", &|h| h.query_by_label("Démarrage manuel requis").is_some());
    let s = obs_data::Data::from_json_file(prof.join("service.json")).unwrap();
    assert_eq!(s.get_obj("settings").unwrap().get_string("key"), "cle");
    h.get_by_label("OK").click();
    h.run_steps(2);
    let enabled = |h: &Harness<'static, App>, label: &str| {
        h.query_by_label(label).is_some_and(|n| !egui_kittest::kittest::NodeT::accesskit_node(&n).is_disabled())
    };
    assert!(!enabled(&h, "Passer en direct"), "YouTube ne reçoit pas encore le flux");
    wait(&mut h, "reçu par YouTube", &|h| enabled(h, "Passer en direct"));
    h.get_by_label("Passer en direct").click();
    h.run_steps(1);
    wait(&mut h, "en direct", &|h| enabled(h, "Arrêter le direct"));
    assert!(h.state().youtube.active);
    h.get_by_label("Arrêter le direct").click();
    h.run_steps(1);
    wait(&mut h, "fini", &|h| !h.state().streaming_active());
    assert!(!h.state().youtube.active && !h.state().youtube.ready);
    let calls = site.calls.lock().unwrap().join("\n");
    assert!(calls.contains("/broadcasts/b7/start") && calls.contains("/broadcasts/b7/stop"), "{calls}");
    let (_, got) = listener.join().unwrap().expect("réception");
    assert!(got.iter().any(|(n, c)| n == "h264" && *c > 10), "{got:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Compte du site : le chat et les événements des chaînes liées (Kick
/// compris) arrivent dans les blocs, sans doublon avec ce que le logiciel
/// lit déjà, et la clé de stream vient du compte.
#[test]
fn flux_et_cle_du_compte() {
    use obs_chat::{Event, EventKind, Item, Platform, Status};
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(prof.join("basic.ini"), "[General]\nName=Essai\n").unwrap();
    let plugin = crate::services::config_dir(&dir);
    std::fs::create_dir_all(&plugin).unwrap();
    let list = serde_json::json!({ "format_version": 5, "services": [{ "name": "Twitch", "common": true,
        "servers": [{ "name": "Local", "url": "rtmp://127.0.0.1:1/live" }], "supported video codecs": ["h264"] }] });
    std::fs::write(plugin.join("services.json"), list.to_string()).unwrap();
    let service = serde_json::json!({ "type": "rtmp_common",
        "settings": { "service": "Twitch", "server": "rtmp://127.0.0.1:1/live", "key": "" } });
    std::fs::write(prof.join("service.json"), service.to_string()).unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let site = crate::account::tests::FakeSite::start();
    site.kick.store(true, Ordering::Release);
    let mut h = harness(&dir);
    h.state_mut().account.site_edit = site.url.clone();
    h.state_mut().account.sign_in();
    let wait = |h: &mut Harness<'static, App>, what: &str, ok: &dyn Fn(&Harness<'static, App>) -> bool| {
        let t0 = std::time::Instant::now();
        while !ok(h) {
            assert!(t0.elapsed().as_secs() < 15, "{what} : {:?}", h.state().chat.site_status);
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.run_steps(1);
        }
    };
    wait(&mut h, "flux", &|h| h.state().chat.site_status == Some(Status::Connected));
    h.run_steps(2);
    assert!(h.query_by_label("Aucune chaîne suivie").is_none(), "le chat des chaînes liées suffit");
    let msg = |p: &str, c: &str, id: &str, text: &str| {
        serde_json::json!({"type": "message", "platform": p, "channel": c, "id": id, "user_id": "9",
            "user": "Léa", "color": "#33cc66", "parts": [{"text": text}]})
    };
    site.push(&msg("kick", "Moi_Kick", "k1", "salut Kick"));
    site.push(&msg("twitch", "moi_tv", "t1", "salut Twitch"));
    site.push(&serde_json::json!({"type": "event", "platform": "kick", "channel": "moi_kick", "id": "e1",
        "kind": "resub", "months": 3, "user": "Max", "message": "encore"}));
    site.push(&serde_json::json!({"type": "stats", "platform": "kick", "channel": "moi_kick", "viewers": 42}));
    wait(&mut h, "messages", &|h| h.state().chat.viewers() == Some(42));
    h.run_steps(30);
    assert!(h.query_by_label("salut Kick").is_some() && h.query_by_label("salut Twitch").is_some());
    let last = h.state().chat.events().next_back().unwrap().clone();
    assert_eq!((last.user.as_str(), &last.kind), ("Max", &EventKind::Resub { tier: 1, months: 3 }));
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // StreamElements annonce le même abonnement Kick, sans dire la chaîne.
    let n = h.state().chat.events().count();
    h.state_mut().chat.apply(Item::Event(Event {
        platform: Platform::Kick,
        channel: "Kick".into(),
        user: "Max".into(),
        kind: EventKind::Resub { tier: 1, months: 3 },
        message: String::new(),
        time: std::time::SystemTime::now(),
    }));
    assert_eq!(h.state().chat.events().count(), n);
    // Le logiciel lit lui-même le chat Twitch : le site n'ajoute que les follows.
    h.state_mut().chat.follow_offline("moi_tv");
    h.state_mut().chat.apply(Item::Status {
        platform: Platform::Twitch,
        channel: "moi_tv".into(),
        status: Status::Connected,
    });
    site.push(&msg("twitch", "moi_tv", "t2", "en double"));
    site.push(&serde_json::json!({"type": "event", "platform": "twitch", "channel": "moi_tv", "id": "e2",
        "kind": "follow", "user": "Zoé"}));
    wait(&mut h, "follow", &|h| h.state().chat.events().next_back().is_some_and(|e| e.user == "Zoé"));
    h.run_steps(2);
    assert!(h.query_by_label("en double").is_none());
    // Clé de stream.
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Stream (flux)").click();
    h.run_steps(4);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label_contains("Clé de mon compte").click();
    h.run_steps(1);
    wait(&mut h, "clé", &|h| h.state().settings.as_ref().unwrap().stream.now.key == "cle-du-compte");
    // Déconnexion : le flux s'arrête.
    h.state_mut().account.sign_out();
    h.run_steps(2);
    assert!(h.state().chat.site_status.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Paramètres > Stream, section Multistream : une destination ajoutée,
/// nommée, avec son adresse et sa clé, puis « Appliquer » : le fichier du
/// profil la garde, clé chiffrée ; « Retirer » la supprime.
#[test]
fn parametres_multistream() {
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(prof.join("basic.ini"), "[General]\nName=Essai\n").unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.set_size(egui::vec2(1500.0, 1400.0));
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Stream (flux)").click();
    h.run_steps(3);
    h.get_by_label("Ajouter une destination").scroll_to_me();
    h.run_steps(2);
    h.get_by_label("Ajouter une destination").click();
    h.run_steps(3);
    for (field, text) in
        [("Nom de la destination 1", "YouTube"), ("Serveur de la destination 1", "rtmp://a.rtmp.youtube.com/live2")]
    {
        h.get_by_label(field).click();
        h.run_steps(1);
        h.get_by_label(field).type_text(text);
        h.run_steps(2);
    }
    let key = "Clé de la destination 1";
    h.get_by_role_and_label(egui::accesskit::Role::PasswordInput, key).click();
    h.run_steps(1);
    h.get_by_role_and_label(egui::accesskit::Role::PasswordInput, key).type_text("cle-yt");
    h.run_steps(2);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let text = std::fs::read_to_string(prof.join(crate::multistream::FILE)).unwrap();
    assert!(!text.contains("cle-yt"));
    let got = crate::multistream::load(&prof);
    assert_eq!(got.len(), 1);
    assert_eq!(
        (got[0].name.as_str(), got[0].server.as_str(), got[0].key.as_str(), got[0].enabled),
        ("YouTube", "rtmp://a.rtmp.youtube.com/live2", "cle-yt", true)
    );
    h.get_by_label("Retirer la destination 1").click();
    h.run_steps(3);
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    assert!(crate::multistream::load(&prof).is_empty());
}

/// Stream et enregistrement de même taille dans la même image, sans élément
/// réservé à l'un d'eux : le programme est rendu et relu une seule fois
/// (`render_output_texture` d'OBS), l'image suivante est rendue de nouveau.
#[test]
fn stream_et_enregistrement_partagent_le_rendu() {
    let dir = fixture();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(3);
    let rows =
        crate::video::Yuv { rows: crate::vcam::yuv_rows(obs_platform::encode::ColorSpace::Bt709, false), gpu: false };
    let read = |h: &mut Harness<'static, App>, kind, yuv: Option<&crate::video::Yuv>| {
        let app = h.state_mut();
        let l = app.loaded.as_ref().unwrap();
        let v = app.video.as_mut().unwrap();
        let rb = v.output_frame(l, (1280, 720), 2, kind, yuv);
        v.output_bytes(&rb, true).expect("image relue")
    };
    use crate::selective::Output::{Recording, Stream};
    let a = read(&mut h, Stream, Some(&rows));
    let b = read(&mut h, Recording, Some(&rows));
    assert!(std::sync::Arc::ptr_eq(&a, &b), "une seule relecture");
    assert_eq!(a.len(), 1280 * 720 * 3 / 2, "NV12");
    // Autre conversion : rendu à part.
    let c = read(&mut h, Recording, None);
    assert_eq!(c.len(), 1280 * 720 * 4);
    h.run_steps(1);
    let d = read(&mut h, Stream, Some(&rows));
    assert!(!std::sync::Arc::ptr_eq(&a, &d), "image suivante rendue de nouveau");
}

/// Enregistrement sélectif : un carré rouge réservé au stream, un bleu à
/// l'enregistrement ; chaque sortie rendue par le moteur ne montre que le
/// sien et les éléments communs, l'aperçu montre tout. Le choix se fait au
/// clic droit (« Visible dans »), avec son étape d'annulation et son icône
/// dans la liste.
#[test]
fn enregistrement_selectif() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = |name: &str, uuid: &str, color: u32| {
        serde_json::json!({
            "name": name, "uuid": uuid, "id": "color_source", "versioned_id": "color_source_v3",
            "settings": {"color": color, "width": 100, "height": 100}
        })
    };
    let (u1, u2) = ("00000000-0000-4000-8000-0000000000e1", "00000000-0000-4000-8000-0000000000e2");
    json["sources"].as_array_mut().unwrap().push(carre("Rouge", u1, 0xFF00_00FF));
    json["sources"].as_array_mut().unwrap().push(carre("Bleu", u2, 0xFFFF_0000));
    let items = json["sources"][0]["settings"]["items"].as_array_mut().unwrap();
    items.push(serde_json::json!({"name": "Rouge", "source_uuid": u1, "id": 20, "visible": true, "locked": false,
        "pos": {"x": 0.0, "y": 0.0}, "private_settings": {"obs_rs_output": "stream"}}));
    items.push(serde_json::json!({"name": "Bleu", "source_uuid": u2, "id": 21, "visible": true, "locked": false,
        "pos": {"x": 200.0, "y": 0.0}, "private_settings": {"obs_rs_output": "recording"}}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(3);
    let render = |h: &mut Harness<'static, App>, kind: Option<crate::selective::Output>| {
        let app = h.state_mut();
        let l = app.loaded.as_ref().unwrap();
        let base = (l.base.width, l.base.height);
        let v = app.video.as_mut().unwrap();
        let rb = match kind {
            Some(k) => v.output_frame(l, base, 0, k, None),
            None => v.vcam_frame(l, &crate::video::ViewSrc::Program, base, 0, None),
        };
        let img = v.output_bytes(&rb, true).expect("image relue");
        let px = |x: usize, y: usize| {
            let i = (y * base.0 as usize + x) * 4;
            [img[i], img[i + 1], img[i + 2]]
        };
        (px(50, 50), px(250, 50))
    };
    let (red, blue) = ([255, 0, 0], [0, 0, 255]);
    let (a, b) = render(&mut h, Some(crate::selective::Output::Stream));
    assert_eq!(a, red, "stream : le rouge");
    assert_ne!(b, blue, "stream : pas le bleu");
    let (a, b) = render(&mut h, Some(crate::selective::Output::Recording));
    assert_ne!(a, red, "enregistrement : pas le rouge");
    assert_eq!(b, blue, "enregistrement : le bleu");
    let (a, b) = render(&mut h, None);
    assert_eq!((a, b), (red, blue), "sans sortie choisie : tout");
    // Icônes de la liste des sources (bulle au survol seulement).
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Clic droit > Visible dans > Enregistrement seulement, puis annulation.
    h.get_by_label("Rouge").click_secondary();
    h.run_steps(2);
    h.get_by_label_contains("Visible dans").click();
    h.run_steps(2);
    h.get_by_label("Enregistrement seulement").click();
    h.run_steps(3);
    let rouge = item(&saved(&mut h, &dir), "A", "Rouge");
    assert_eq!(crate::selective::of(&rouge), crate::selective::Only::Recording);
    assert_eq!(
        h.state().doc.as_ref().unwrap().undo_label(),
        Some("Visible dans : Enregistrement seulement pour \"Rouge\"")
    );
    let (a, _) = render(&mut h, Some(crate::selective::Output::Recording));
    assert_eq!(a, red, "le rouge passe à l'enregistrement");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(3);
    let rouge = item(&saved(&mut h, &dir), "A", "Rouge");
    assert_eq!(crate::selective::of(&rouge), crate::selective::Only::Stream);
}

/// Canevas vertical de bout en bout : créé depuis son dock (scène
/// « Scène verticale », hors de la liste principale), passé en 720×1280
/// par le menu, une source posée dessus ; le moteur rend sa sortie à sa
/// taille sans toucher au programme principal ; l'enregistrement vertical
/// écrit un fichier à part à cette taille ; une destination « Verticale »
/// du multistream reçoit le canevas pendant le stream ; la liste revient
/// à l'horizontal ; supprimer le canevas s'annule.
#[test]
fn canevas_vertical_reel() {
    let Some(bin) = crate::outputs::bin_dir() else {
        eprintln!("OBS introuvable : test sauté");
        return;
    };
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    let rec = dir.join("videos");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::create_dir_all(&rec).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        format!(
            "[General]\nName=Essai\n\n[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=160\nOutputCY=90\nFPSCommon=30\n\n\
             [Output]\nMode=Simple\nFilenameFormatting=essai %CCYY\n\n[SimpleOutput]\nFilePath={}\n\
             RecQuality=Small\nRecEncoder=x264\nRecFormat2=mkv\nStreamEncoder=x264\nVBitrate=600\nABitrate=128\n",
            rec.to_string_lossy()
        ),
    )
    .unwrap();
    let port = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (p1, p2) = (port(), port());
    let main = format!("rtmp://127.0.0.1:{p1}/live");
    let vert = format!("rtmp://127.0.0.1:{p2}/live");
    std::fs::write(
        prof.join("service.json"),
        format!(r#"{{"type":"rtmp_custom","settings":{{"server":"{main}","key":"cle"}}}}"#),
    )
    .unwrap();
    use crate::multistream::{CUSTOM, Destination};
    crate::multistream::save(
        &prof,
        &[Destination {
            name: "TikTok".into(),
            enabled: true,
            service: CUSTOM.into(),
            server: vert.clone(),
            key: "cle-v".into(),
            vertical: true,
        }],
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    // Un carré rouge dans la scène A, un bleu prêt pour le vertical.
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = |name: &str, uuid: &str, color: u32| {
        serde_json::json!({
            "name": name, "uuid": uuid, "id": "color_source", "versioned_id": "color_source_v3",
            "settings": {"color": color, "width": 100, "height": 100}
        })
    };
    let (u1, u2) = ("00000000-0000-4000-8000-0000000000e1", "00000000-0000-4000-8000-0000000000e2");
    json["sources"].as_array_mut().unwrap().push(carre("Rouge", u1, 0xFF00_00FF));
    json["sources"].as_array_mut().unwrap().push(carre("Bleu", u2, 0xFFFF_0000));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Rouge", "source_uuid": u1, "id": 20, "visible": true, "locked": false, "pos": {"x": 0.0, "y": 0.0}}));
    std::fs::write(&path, json.to_string()).unwrap();

    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.state_mut().layout.show_right(crate::layout::Dock::Vertical);
    h.run_steps(2);
    assert!(h.query_by_label("Scènes : canevas Vertical").is_none());
    h.get_by_label_contains("Créer le canevas vertical").click();
    h.run_steps(3);
    let uuid = {
        let app = h.state();
        let l = app.loaded.as_ref().unwrap();
        assert_eq!(l.canvases.len(), 1);
        assert_eq!(l.canvases[0].1, ["Scène verticale"]);
        assert!(!l.order.iter().any(|n| n == "Scène verticale"), "hors de la liste principale");
        assert_eq!(app.scene, "Scène verticale", "l'aperçu montre le canevas vertical");
        assert_eq!(app.program, "A", "le programme principal ne bouge pas");
        l.canvases[0].0.uuid.clone()
    };
    assert!(h.query_by_label("Scènes : canevas Vertical").is_some());
    // Taille par le menu du dock.
    h.get_by_label("Options du canevas vertical").click();
    h.run_steps(2);
    h.get_by_label("720×1280 (HD)").click();
    h.run_steps(3);
    // Le bleu posé sur le canevas vertical, à 100 px du bord.
    {
        let app = h.state_mut();
        let d = app.doc.as_mut().unwrap();
        let id = d.add_existing("Scène verticale", u2, true).unwrap();
        d.edit_item("Placer", "Scène verticale", id, |i, c| {
            i.pos = obs_scene::item::pos_from_absolute(obs_data::Vec2::new(100.0, 100.0), c);
        });
        app.refresh();
    }
    h.run_steps(2);
    let c = saved(&mut h, &dir);
    let info = c.canvases().into_iter().next().unwrap();
    assert_eq!((info.size.width, info.size.height, info.current_scene.as_str()), (720, 1280, "Scène verticale"));
    let (vs, scene) = c.scenes().into_iter().find(|(s, _)| s.name == "Scène verticale").unwrap();
    assert_eq!(vs.canvas_uuid.as_deref(), Some(uuid.as_str()));
    assert_eq!(scene.canvas_size, Some(obs_scene::Canvas::new(720, 1280)));
    assert_eq!(
        scene.items[0].absolute_pos(obs_scene::Canvas::new(720, 1280)),
        obs_data::Vec2::new(100.0, 100.0),
        "position relue au canevas vertical"
    );

    // Rendu : la sortie verticale à sa taille, le programme inchangé.
    {
        let app = h.state_mut();
        let l = app.loaded.as_ref().unwrap();
        let v = app.video.as_mut().unwrap();
        let rb = v.canvas_frame(l, &uuid, (720, 1280), 0, crate::selective::Output::Recording, None);
        let img = v.output_bytes(&rb, true).expect("image verticale");
        assert_eq!(img.len(), 720 * 1280 * 4);
        let px = |x: usize, y: usize| [img[(y * 720 + x) * 4], img[(y * 720 + x) * 4 + 1], img[(y * 720 + x) * 4 + 2]];
        assert_eq!(px(150, 150), [0, 0, 255], "le bleu dans le vertical");
        assert_ne!(px(50, 50), [0, 0, 255]);
        let rb = v.output_frame(l, (320, 180), 0, crate::selective::Output::Recording, None);
        let img = v.output_bytes(&rb, true).expect("programme");
        assert_eq!(&img[(50 * 320 + 50) * 4..][..3], [255, 0, 0], "le rouge au programme");
    }
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }

    // Enregistrement vertical.
    h.get_by_label("Enregistrer en vertical").click();
    h.run_steps(1);
    assert!(h.state().vertical_recording_active());
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    h.get_by_label("Arrêter l'enregistrement vertical").click();
    h.run_steps(1);
    assert!(!h.state().vertical_recording_active());
    let year = chrono::Local::now().format("%Y").to_string();
    let file = rec.join(format!("essai {year} (vertical).mkv"));
    assert!(file.exists(), "{file:?}");
    let (w, hh, img) = obs_platform::encode::first_frame(&bin, &file.to_string_lossy()).expect("image");
    assert_eq!((w, hh), (720, 1280));
    let c = &img[(150 * 720 + 150) * 4..][..3];
    assert!(c[2] > 200 && c[0] < 40, "bleu relu : {c:?}");

    // Stream : le principal et la destination verticale.
    let listen = |url: String| {
        let b = bin.clone();
        std::thread::spawn(move || obs_platform::encode::probe_with(&b, &url, &[("listen", "1"), ("timeout", "20")]))
    };
    let rx1 = listen(format!("{main}/cle"));
    let rx2 = listen(format!("{vert}/cle-v"));
    std::thread::sleep(std::time::Duration::from_millis(300));
    h.get_by_label("Commencer le streaming").click();
    h.run_steps(1);
    if h.state().stream_ui.ask == Some(crate::streaming_ui::Ask::NoSources) {
        h.get_by_label("Oui").click();
        h.run_steps(1);
    }
    // Fenêtre « Passer en direct » (destinations du multistream).
    if h.state().golive.is_some() {
        h.run_steps(2);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Passer en direct").click();
        h.run_steps(1);
    }
    let live = |h: &Harness<'static, App>| {
        h.state().stream_ui.stream.as_ref().is_some_and(|s| s.stats.was_live.load(Ordering::Acquire))
            && h.state().vertical.stream.as_ref().is_some_and(|(_, s)| s.stats.was_live.load(Ordering::Acquire))
    };
    let t0 = std::time::Instant::now();
    while !live(&h) {
        assert!(t0.elapsed().as_secs() < 15, "{:?}", h.state().stream_ui.error);
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    {
        let (_, s) = h.state().vertical.stream.as_ref().unwrap();
        assert_eq!(s.plan.size, (720, 1280));
        assert_eq!(s.plan.service, "TikTok");
        assert!(h.state().stream_ui.stream.as_ref().unwrap().plan.extras.is_empty(), "pas en horizontal");
    }
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    assert!(h.query_by_label_contains("En direct vers TikTok").is_some());
    h.get_by_label("Arrêter le streaming").click();
    h.run_steps(1);
    let t0 = std::time::Instant::now();
    while h.state().streaming_active() || h.state().vertical_streaming_active() {
        assert!(t0.elapsed().as_secs() < 15);
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    for rx in [rx1, rx2] {
        let (fmt, got) = rx.join().unwrap().expect("réception");
        assert_eq!(fmt, "flv");
        assert!(got.iter().any(|(n, c)| n == "h264" && *c >= 30), "{got:?}");
        assert!(got.iter().any(|(n, c)| n == "aac" && *c >= 30), "{got:?}");
    }

    // Retour à l'horizontal par la liste des scènes.
    h.get_by_label("Scènes : canevas Horizontal").click();
    h.run_steps(2);
    assert_eq!(h.state().scene, "A");
    h.get_by_label("Scènes : canevas Vertical").click();
    h.run_steps(2);
    assert_eq!(h.state().scene, "Scène verticale");

    // Supprimer le canevas (et le bleu, qui n'était qu'à lui), puis annuler.
    h.state_mut().run(crate::edit::Cmd::RemoveCanvas(uuid.clone()));
    h.run_steps(2);
    {
        let app = h.state();
        let l = app.loaded.as_ref().unwrap();
        assert!(l.canvases.is_empty());
        assert!(l.scene("Scène verticale").is_none());
        assert!(l.source(u2).is_none(), "source qui n'était qu'au vertical");
        assert_eq!(app.scene, "A");
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(3);
    let l = h.state().loaded.as_ref().unwrap();
    assert_eq!(l.canvases.len(), 1);
    assert!(l.source(u2).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// « Passer en direct » contre le site d'essai : la fenêtre s'ouvre avant
/// le stream, lit le titre et la catégorie des chaînes liées, cherche une
/// catégorie pendant la frappe, décoche une destination du multistream
/// (gardé dans le profil) ; la mise à jour part au site, une plateforme
/// qui refuse est dite et on peut partir quand même ; le stream démarre
/// pour de vrai. La case du bas coupe la fenêtre pour les fois suivantes.
#[test]
fn passer_en_direct() {
    let Some(bin) = crate::outputs::bin_dir() else {
        eprintln!("OBS introuvable : test sauté");
        return;
    };
    let site = crate::account::tests::FakeSite::start();
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        "[General]\nName=Essai\n\n[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=160\nOutputCY=90\nFPSCommon=30\n\n\
         [Output]\nMode=Simple\n\n[SimpleOutput]\nStreamEncoder=x264\nVBitrate=600\nABitrate=128\n",
    )
    .unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let main = format!("rtmp://127.0.0.1:{port}/live");
    std::fs::write(
        prof.join("service.json"),
        format!(r#"{{"type":"rtmp_custom","settings":{{"server":"{main}","key":"cle"}}}}"#),
    )
    .unwrap();
    use crate::multistream::{CUSTOM, Destination};
    crate::multistream::save(
        &prof,
        &[Destination {
            name: "YouTube".into(),
            enabled: true,
            service: CUSTOM.into(),
            server: "rtmp://127.0.0.1:1/live2".into(),
            key: "k".into(),
            vertical: false,
        }],
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    // Compte du site connecté (code d'appareil accepté par le site d'essai).
    h.state_mut().account.site_edit = site.url.clone();
    h.state_mut().account.sign_in();
    let t0 = std::time::Instant::now();
    while h.state().account.profile().is_none() {
        assert!(t0.elapsed().as_secs() < 15, "{:?}", h.state().account.state);
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    let wait_until = |h: &mut Harness<'static, App>, what: &str, ok: &dyn Fn(&Harness<'static, App>) -> bool| {
        let t0 = std::time::Instant::now();
        while !ok(h) {
            assert!(t0.elapsed().as_secs() < 15, "{what}");
            std::thread::sleep(std::time::Duration::from_millis(25));
            h.run_steps(1);
        }
    };
    h.get_by_label("Commencer le streaming").click();
    h.run_steps(1);
    if h.state().stream_ui.ask == Some(crate::streaming_ui::Ask::NoSources) {
        h.get_by_label("Oui").click();
        h.run_steps(1);
    }
    assert!(h.state().golive.is_some(), "fenêtre ouverte avant le stream");
    assert!(!h.state().streaming_active());
    wait_until(&mut h, "chaînes lues", &|h| h.query_by_label("Titre Twitch").is_some());
    assert!(h.query_by_label_contains("Personnalisé (127.0.0.1:").is_some(), "service principal");
    assert_eq!(h.get_by_label("Titre Twitch").value().as_deref(), Some("Ancien titre"));
    assert_eq!(h.get_by_label("Catégorie Twitch").value().as_deref(), Some("Just Chatting"));
    // Nouveau titre, catégorie cherchée puis choisie.
    let replace = |h: &mut Harness<'static, App>, field: &str, text: &str| {
        h.get_by_label(field).click();
        h.run_steps(1);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        h.get_by_label(field).type_text(text);
        h.run_steps(1);
    };
    replace(&mut h, "Titre Twitch", "Nouveau titre");
    replace(&mut h, "Catégorie Twitch", "Mine");
    std::thread::sleep(SEARCH_PAUSE);
    wait_until(&mut h, "catégorie trouvée", &|h| h.query_by_label("Minecraft").is_some());
    h.get_by_label("Minecraft").click();
    h.run_steps(2);
    assert_eq!(h.get_by_label("Catégorie Twitch").value().as_deref(), Some("Minecraft"));
    replace(&mut h, "Titre TikTok", "refus");
    // Le YouTube du multistream décoché pour ce direct et les suivants.
    h.get_by_label("Diffuser sur YouTube").click();
    h.run_steps(1);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Passer en direct").click();
    h.run_steps(1);
    let t0 = std::time::Instant::now();
    while h.query_by_label_contains("titre refusé par TikTok").is_none() {
        assert!(
            t0.elapsed().as_secs() < 15,
            "refus de TikTok : {:?} ; direct {} ; fenêtre {}",
            site.calls.lock().unwrap(),
            h.state().streaming_active(),
            h.state().golive.is_some()
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    assert!(!h.state().streaming_active(), "pas de direct sans accord");
    assert_eq!(
        site.titles.lock().unwrap().get("twitch").cloned(),
        Some(("Nouveau titre".to_owned(), "27471".to_owned())),
        "Twitch mis à jour"
    );
    // Partir quand même, et ne plus montrer la fenêtre.
    h.get_by_label("Montrer cette fenêtre avant chaque direct").click();
    h.run_steps(1);
    let b = bin.clone();
    let url = format!("{main}/cle");
    let rx =
        std::thread::spawn(move || obs_platform::encode::probe_with(&b, &url, &[("listen", "1"), ("timeout", "20")]));
    std::thread::sleep(std::time::Duration::from_millis(300));
    h.get_by_label("Passer en direct quand même").click();
    h.run_steps(1);
    assert!(h.state().golive.is_none());
    wait_until(&mut h, "en direct", &|h| {
        h.state().stream_ui.stream.as_ref().is_some_and(|s| s.stats.was_live.load(Ordering::Acquire))
    });
    assert!(h.state().stream_ui.stream.as_ref().unwrap().plan.extras.is_empty(), "YouTube décoché");
    assert!(!crate::multistream::load(&prof)[0].enabled);
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.run_steps(1);
    }
    h.get_by_label("Arrêter le streaming").click();
    h.run_steps(1);
    wait_until(&mut h, "arrêt", &|h| !h.state().streaming_active());
    let (fmt, _) = rx.join().unwrap().expect("réception");
    assert_eq!(fmt, "flv");
    // La fois suivante, pas de fenêtre.
    assert!(!h.state().golive_wanted());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Un peu plus que l'attente de la recherche de catégorie.
const SEARCH_PAUSE: std::time::Duration = std::time::Duration::from_millis(350);

/// Boîte d'alertes réelle : la fenêtre « Alertes » ajoute la source
/// Navigateur sur la page du serveur local, CEF l'ouvre et s'abonne au flux ;
/// « Tester Abonnement » fait paraître l'image rouge choisie, puis un raid
/// arrivé par le chat fait paraître l'image bleue.
#[test]
fn boite_alertes_reelle() {
    use egui::accesskit::Role;
    use obs_chat::{Event, EventKind, Item, Platform};
    let _cef = CEF.lock().unwrap_or_else(|e| e.into_inner());
    let Some(files) = crate::video::browser_files_dir() else {
        eprintln!("OBS absent : test sauté");
        return;
    };
    if !obs_platform::cef::files_present(&files) {
        eprintln!("CEF d'OBS absent : test sauté");
        return;
    }
    let dir = fixture();
    let png = |name: &str, rgb: [u8; 3]| {
        let p = dir.join(name);
        image::RgbaImage::from_pixel(160, 160, image::Rgba([rgb[0], rgb[1], rgb[2], 255])).save(&p).unwrap();
        p.to_string_lossy().into_owned()
    };
    let mut st = crate::overlay::Settings::default();
    st.sub.image = png("rouge.png", [255, 0, 0]);
    st.sub.duration = 1.0;
    st.raid.image = png("bleu.png", [0, 0, 255]);
    let srv = crate::overlay::Server::start(0, st.clone()).unwrap();
    let url = srv.url("alertes");
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    {
        let app = h.state_mut();
        app.video = Some(v);
        app.alerts_ui.server = Some(srv);
        app.alerts_ui.settings = st;
        app.alerts_ui.open = true;
    }
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Ajouter à la scène : Alertes").click();
    h.run_steps(2);
    let (uuid, url_set) = {
        let doc = h.state().doc.as_ref().unwrap();
        let s = doc.coll.sources().into_iter().find(|s| s.name == "Boîte d'alertes").expect("source ajoutée");
        (s.uuid.clone(), s.settings.get_string("url").to_owned())
    };
    assert_eq!(url_set, url);
    assert!(
        h.state()
            .doc
            .as_ref()
            .unwrap()
            .coll
            .scenes()
            .iter()
            .any(|(_, sc)| sc.items.iter().any(|i| i.source_uuid == uuid)),
        "dans la scène"
    );
    // La page s'est abonnée au flux.
    let start = std::time::Instant::now();
    while h.state().alerts_ui.server.as_ref().unwrap().listeners() == 0 {
        h.run_steps(1);
        assert!(start.elapsed().as_secs() < 30, "page jamais abonnée");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let count = |h: &Harness<'static, App>, rgb: [u8; 3]| {
        h.state().video.as_ref().unwrap().browser_frame(&uuid).map_or(0, |f| {
            let obs_platform::screen::Pixels::Rgba8(px) = &f.pixels else { return 0 };
            px.as_chunks::<4>().0.iter().filter(|p| p[..3] == rgb && p[3] == 255).count()
        })
    };
    let wait = |h: &mut Harness<'static, App>, rgb: [u8; 3], what: &str| {
        let start = std::time::Instant::now();
        loop {
            h.run_steps(1);
            if count(h, rgb) >= 100 * 100 {
                return;
            }
            assert!(start.elapsed().as_secs() < 30, "alerte jamais montrée ({what})");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    assert_eq!(count(&h, [255, 0, 0]), 0, "rien avant l'essai");
    h.get_by_role_and_label(Role::Button, "Tester Abonnement").click();
    wait(&mut h, [255, 0, 0], "essai");
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    {
        let chat = &mut h.state_mut().chat;
        chat.follow_offline("chaine");
        chat.apply(Item::Event(Event {
            platform: Platform::Twitch,
            channel: "chaine".into(),
            user: "Raideur".into(),
            kind: EventKind::Raid { viewers: 42 },
            message: String::new(),
            time: std::time::SystemTime::now(),
        }));
    }
    wait(&mut h, [0, 0, 255], "raid du chat");
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        // Laisse finir l'entrée animée, puis garde l'image de la page.
        std::thread::sleep(std::time::Duration::from_millis(700));
        h.run_steps(2);
        let f = h.state().video.as_ref().unwrap().browser_frame(&uuid).unwrap();
        let obs_platform::screen::Pixels::Rgba8(px) = &f.pixels else { panic!("image 8 bits attendue") };
        image::RgbaImage::from_raw(f.width, f.height, px.to_vec()).unwrap().save(p).unwrap();
    }
    assert_eq!(count(&h, [255, 0, 0]), 0, "l'abonnement est parti");
    // Depuis l'Activité : passer, mettre en pause, rejouer, reprendre.
    use crate::chat::AlertAsk;
    h.get_by_role_and_label(Role::Button, "Passer l'alerte en cours").click();
    let start = std::time::Instant::now();
    while count(&h, [0, 0, 255]) > 0 {
        h.run_steps(1);
        assert!(start.elapsed().as_secs() < 3, "alerte passée");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.state_mut().alerts_ui.open = false;
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Mettre les alertes en pause").click();
    h.run_steps(2);
    assert!(h.state().alerts_ui.paused);
    let e = h.state().chat.events().next().unwrap().clone();
    h.state_mut().chat.alert_ask = Some(AlertAsk::Replay(e));
    let start = std::time::Instant::now();
    while start.elapsed().as_millis() < 1500 {
        h.run_steps(1);
        assert_eq!(count(&h, [0, 0, 255]), 0, "en pause");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.get_by_role_and_label(Role::Button, "Reprendre les alertes").click();
    wait(&mut h, [0, 0, 255], "raid rejoué");
}

/// Widgets réels : la fenêtre « Alertes et widgets » ajoute chaque page en
/// source Navigateur, CEF les ouvre, et le chat les fait vivre : couleur
/// du pseudo puis suppression du message, barre d'objectif à moitié après
/// cinq abonnements, compteur changé par `!mort` d'un modérateur, liste
/// d'événements, générique, roue arrêtée sur la case tirée, emote qui monte.
#[test]
fn widgets_reels() {
    use egui::accesskit::Role;
    use obs_chat::{Event, EventKind, Item, Message, Part, Platform};
    use obs_platform::screen::Pixels;
    let _cef = CEF.lock().unwrap_or_else(|e| e.into_inner());
    let Some(files) = crate::video::browser_files_dir() else {
        eprintln!("OBS absent : test sauté");
        return;
    };
    if !obs_platform::cef::files_present(&files) {
        eprintln!("CEF d'OBS absent : test sauté");
        return;
    }
    let dir = fixture();
    let red = dir.join("emote.png");
    image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 0, 0, 255])).save(&red).unwrap();
    let mut st = crate::overlay::Settings { accent: "#ff0000".into(), ..Default::default() };
    st.sub.enabled = false;
    st.sub.image = red.to_string_lossy().into_owned();
    st.widgets.credits_speed = 600;
    st.widgets.wheel = vec!["Pile".into(), "Face".into()];
    st.widgets.ticker_speed = 1000;
    st.widgets.ticker_events = true;
    st.widgets.sponsors = vec![red.to_string_lossy().into_owned()];
    let srv = crate::overlay::Server::start(0, st.clone()).unwrap();
    let emote_url = srv.url("fichier/sub/image");
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    {
        let app = h.state_mut();
        app.video = Some(v);
        app.alerts_ui.server = Some(srv);
        app.alerts_ui.settings = st;
        app.alerts_ui.open = true;
    }
    h.run_steps(2);
    let mut uuids = std::collections::HashMap::new();
    for p in &crate::overlay_widgets::PAGES[1..] {
        h.get_by_role_and_label(Role::Tab, &format!("Onglet {}", p.title)).click();
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, &format!("Ajouter à la scène : {}", p.title)).click();
        h.run_steps(2);
        let url = h.state().alerts_ui.server.as_ref().unwrap().url(p.path);
        let doc = h.state().doc.as_ref().unwrap();
        let s = doc.coll.sources().into_iter().find(|s| s.settings.get_string("url") == url).expect("source ajoutée");
        assert_eq!(s.settings.get_int("width"), p.size.0);
        uuids.insert(p.path, s.uuid.clone());
    }
    let start = std::time::Instant::now();
    let pages = crate::overlay_widgets::PAGES.len() - 1;
    while h.state().alerts_ui.server.as_ref().unwrap().listeners() < pages {
        h.run_steps(1);
        let n = h.state().alerts_ui.server.as_ref().unwrap().listeners();
        assert!(start.elapsed().as_secs() < 90, "pages jamais abonnées : {n} sur {pages}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // Pixels d'une page : (largeur, hauteur, RGBA).
    let frame = |h: &Harness<'static, App>, page: &str| -> Option<(usize, usize, Vec<u8>)> {
        let f = h.state().video.as_ref().unwrap().browser_frame(&uuids[page])?;
        let Pixels::Rgba8(px) = &f.pixels else { return None };
        Some((f.width as usize, f.height as usize, px.to_vec()))
    };
    let count = |h: &Harness<'static, App>, page: &str, test: &dyn Fn(usize, usize, &[u8]) -> bool| -> usize {
        frame(h, page).map_or(0, |(w, _, px)| {
            px.as_chunks::<4>().0.iter().enumerate().filter(|(i, p)| test(i % w, i / w, &p[..])).count()
        })
    };
    let red = |_: usize, _: usize, p: &[u8]| p[0] > 230 && p[1] < 30 && p[2] < 30 && p[3] > 230;
    let green = |_: usize, _: usize, p: &[u8]| p[0] < 40 && p[1] > 215 && p[2] < 40 && p[3] > 230;
    let wait = |h: &mut Harness<'static, App>, what: &str, ok: &dyn Fn(&Harness<'static, App>) -> bool| {
        let start = std::time::Instant::now();
        loop {
            h.run_steps(1);
            if ok(h) {
                return;
            }
            assert!(start.elapsed().as_secs() < 30, "jamais vu : {what}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let now = std::time::SystemTime::now();
    let msg = |id: &str, user: &str, color: [u8; 3], badges: &[&str], text: &str| {
        Item::Message(Message {
            platform: Platform::Twitch,
            channel: "chaine".into(),
            id: id.into(),
            user_id: format!("u{id}"),
            user: user.into(),
            color: Some(color),
            badges: badges.iter().map(|b| (*b).to_owned()).collect(),
            parts: vec![Part::Text(text.into())],
            bits: 0,
            time: now,
        })
    };
    wait(&mut h, "compteur à 0", &|h| count(h, "compteur", &red) > 0);
    std::thread::sleep(std::time::Duration::from_millis(300));
    h.run_steps(2);
    let red_digits0 = count(&h, "compteur", &red);
    {
        let chat = &mut h.state_mut().chat;
        chat.follow_offline("chaine");
        chat.apply(msg("1", "Verte", [0, 255, 0], &[], "bonjour le stream"));
        chat.apply(msg("2", "Modo", [80, 80, 255], &["moderator"], "!mort"));
        for (i, user) in ["Alice", "Bruno", "Chloé", "Dan", "Eve"].iter().enumerate() {
            let kind = if i == 4 { EventKind::GiftBomb { tier: 1, count: 1 } } else { EventKind::Sub { tier: 1 } };
            chat.apply(Item::Event(Event {
                platform: Platform::Twitch,
                channel: "chaine".into(),
                user: (*user).into(),
                kind,
                message: String::new(),
                time: now,
            }));
        }
    }
    wait(&mut h, "pseudo vert dans le chat", &|h| count(h, "chat", &green) >= 30);
    assert_eq!(h.state().alerts_ui.settings.widgets.goal_current, 5);
    assert_eq!(h.state().alerts_ui.settings.widgets.counter_value, 1);
    // Objectif 5 / 10 : le remplissage s'arrête au milieu de la barre.
    wait(&mut h, "barre à moitié", &|h| {
        let Some((w, hh, px)) = frame(h, "objectif") else { return false };
        let y = hh * 3 / 4;
        let row: Vec<usize> = (0..w).filter(|&x| red(x, y, &px[(y * w + x) * 4..][..4])).collect();
        row.last().is_some_and(|&x| (300..=340).contains(&x)) && row.first().is_some_and(|&x| x < 40)
    });
    wait(&mut h, "compteur à 1", &|h| {
        let n = count(h, "compteur", &red);
        n > 0 && n != red_digits0
    });
    wait(&mut h, "liste d'événements", &|h| count(h, "evenements", &red) >= 200);
    wait(&mut h, "générique", &|h| count(h, "credits", &red) >= 50);
    // Cinq abonnements à 500 : le boss est à la moitié de sa vie.
    assert_eq!(h.state().alerts_ui.settings.widgets.boss_hp, 2500);
    wait(&mut h, "boss à moitié", &|h| {
        let Some((w, _, px)) = frame(h, "boss") else { return false };
        let row: Vec<usize> = (0..w).filter(|&x| red(x, 80, &px[(80 * w + x) * 4..][..4])).collect();
        row.last().is_some_and(|&x| (265..=295).contains(&x))
    });
    wait(&mut h, "sponsor", &|h| count(h, "sponsors", &red) >= 10_000);
    wait(&mut h, "bandeau", &|h| count(h, "bandeau", &red) >= 300);
    // Sondage : deux voix sur trois pour la première réponse.
    assert!(h.state_mut().bot.games.start_poll(
        "On joue ?",
        &["Oui".into(), "Non".into()],
        0,
        std::time::Instant::now()
    ));
    for (id, text) in [("a", "1"), ("b", "1"), ("c", "2")] {
        h.state_mut().chat.apply(msg(id, id, [0, 0, 0], &[], text));
    }
    wait(&mut h, "sondage", &|h| {
        let Some((w, hh, px)) = frame(h, "sondage") else { return false };
        let reddish = |x: usize, y: usize| {
            let p = &px[(y * w + x) * 4..][..4];
            p[0] > 160 && p[1] < 60 && p[2] < 60
        };
        // La barre de « Oui » est deux fois plus longue que celle de « Non ».
        let len: Vec<usize> = (60..hh).map(|y| (0..w).filter(|&x| reddish(x, y)).count()).collect();
        let long = len.iter().filter(|n| (250..=330).contains(*n)).count();
        let short = len.iter().filter(|n| (110..=170).contains(*n)).count();
        long > 5 && short > 5
    });
    // Concours : deux inscrits, un tirage, son nom à l'écran.
    assert!(h.state_mut().bot.games.start_raffle("!go", "Une clé"));
    for id in ["a", "b"] {
        h.state_mut().chat.apply(msg(id, id, [0, 0, 0], &[], "!go"));
    }
    h.run_steps(2);
    assert_eq!(h.state().bot.games.raffle.as_ref().unwrap().entries.len(), 2);
    assert!(h.state_mut().bot.games.draw().is_some());
    wait(&mut h, "concours", &|h| count(h, "concours", &red) >= 200);
    if let Ok(d) = std::env::var("OBS_RS_TEST_SHOT") {
        for p in ["boss", "bandeau", "sondage", "concours", "sponsors"] {
            let (w, hh, px) = frame(&h, p).unwrap();
            let _ = image::RgbaImage::from_raw(w as u32, hh as u32, px).unwrap().save(format!("{d}-{p}.png"));
        }
        h.get_by_role_and_label(Role::Tab, "Onglet Alertes").click();
        h.run_steps(3);
        h.state_mut().alerts_ui.settings.voice.enabled = true;
        h.run_steps(5);
        h.render().unwrap().save(format!("{d}-alertes.png")).unwrap();
        h.state_mut().alerts_ui.settings.voice.enabled = false;
        h.run_steps(2);
    }
    // Le message supprimé par la modération quitte le chat à l'écran.
    h.state_mut().chat.apply(Item::Deleted {
        platform: Platform::Twitch,
        channel: "chaine".into(),
        user_id: None,
        message_id: Some("1".into()),
    });
    wait(&mut h, "message supprimé", &|h| count(h, "chat", &green) == 0);
    // Mur d'emotes.
    {
        let s = h.state().alerts_ui.server.as_ref().unwrap();
        let Item::Message(m) = msg("3", "Emote", [255, 255, 255], &[], "") else { unreachable!() };
        s.send(&crate::overlay_widgets::chat_json(
            &m,
            &[crate::chat::Piece::Emote { code: "Rouge".into(), url: emote_url.clone() }],
        ));
    }
    wait(&mut h, "emote qui monte", &|h| count(h, "emotes", &red) >= 40 * 40);
    // Roue : arrêtée, la case sous l'aiguille est celle tirée (la case 0 a
    // la couleur de mise en valeur, la case 1 est orange), et le résultat
    // s'écrit dessous.
    h.get_by_role_and_label(Role::Tab, "Onglet Roue").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Lancer la roue").click();
    h.run_steps(2);
    let won = h.state().alerts_ui.last_spin.clone().expect("tirage");
    wait(&mut h, "résultat de la roue", &|h| count(h, "roue", &|_, y, p| y > 625 && red(0, 0, p)) >= 100);
    let (w, _, px) = frame(&h, "roue").unwrap();
    let p = &px[(150 * w + 310) * 4..][..3];
    if won == "Pile" {
        assert!(p[0] > 230 && p[1] < 30 && p[2] < 30, "case 0 sous l'aiguille : {p:?}");
    } else {
        assert_eq!(won, "Face");
        assert!(p[0] > 230 && (130..=180).contains(&p[1]) && p[2] < 30, "case 1 sous l'aiguille : {p:?}");
    }
    if let Some(d) = std::env::var_os("OBS_RS_TEST_SHOT_DIR") {
        let d = std::path::PathBuf::from(d);
        for page in uuids.keys() {
            let (w, hh, px) = frame(&h, page).unwrap();
            image::RgbaImage::from_raw(w as u32, hh as u32, px).unwrap().save(d.join(format!("{page}.png"))).unwrap();
        }
        h.render().expect("rendu wgpu").save(d.join("fenetre.png")).unwrap();
    }
}

/// Thème réel : « Appliquer le thème Néon » ajoute quatre scènes habillées
/// en une étape d'annulation ; CEF dessine le fond (sombre, titre clair,
/// compte à rebours de la seconde couleur) et l'habillage du direct (cadre
/// en dégradé, intérieur transparent).
#[test]
fn theme_reel() {
    use egui::accesskit::Role;
    use obs_platform::screen::Pixels;
    let _cef = CEF.lock().unwrap_or_else(|e| e.into_inner());
    let Some(files) = crate::video::browser_files_dir() else {
        eprintln!("OBS absent : test sauté");
        return;
    };
    if !obs_platform::cef::files_present(&files) {
        eprintln!("CEF d'OBS absent : test sauté");
        return;
    }
    let dir = fixture();
    let srv = crate::overlay::Server::start(0, crate::overlay::Settings::default()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    {
        let app = h.state_mut();
        app.video = Some(v);
        app.alerts_ui.server = Some(srv);
        app.alerts_ui.open = true;
        app.alerts_ui.theme.name = "Zoé".into();
    }
    h.run_steps(2);
    let scenes_before = h.state().loaded.as_ref().unwrap().order.len();
    h.get_by_role_and_label(Role::Tab, "Onglet Thèmes").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Appliquer le thème Néon").click();
    h.run_steps(2);
    let names = ["Démarrage (Néon)", "En direct (Néon)", "Pause (Néon)", "Fin (Néon)"];
    {
        let app = h.state();
        assert_eq!(app.loaded.as_ref().unwrap().order.len(), scenes_before + 4);
        for n in names {
            assert!(app.loaded.as_ref().unwrap().order.iter().any(|o| o == n), "{n}");
        }
        assert_eq!(app.scene, "Démarrage (Néon)");
        assert_eq!(app.alerts_ui.settings.accent, "#a855f7");
        let doc = app.doc.as_ref().unwrap();
        assert_eq!(doc.undo_label(), Some("Appliquer le thème Néon"));
        let srcs = doc.coll.sources();
        let fond = srcs.iter().find(|s| s.name == "Fond (Néon)").expect("fond");
        assert!(fond.settings.get_string("url").ends_with("/theme/neon/demarrage?nom=Zo%C3%A9&min=5"));
        assert!(srcs.iter().any(|s| s.name == "Boîte d'alertes (Néon)"));
        assert!(srcs.iter().any(|s| s.name == "Générique de fin (Néon)"));
    }
    // Un seul « Annuler » retire tout, « Rétablir » le remet.
    assert!(h.state_mut().doc.as_mut().unwrap().undo());
    h.state_mut().refresh();
    assert_eq!(h.state().loaded.as_ref().unwrap().order.len(), scenes_before);
    assert!(h.state_mut().doc.as_mut().unwrap().redo());
    h.state_mut().refresh();
    assert_eq!(h.state().loaded.as_ref().unwrap().order.len(), scenes_before + 4);
    h.state_mut().pick_scene("Démarrage (Néon)".into());
    h.state_mut().alerts_ui.open = false;
    let uuid_of = |h: &Harness<'static, App>, name: &str| {
        h.state().doc.as_ref().unwrap().coll.sources().into_iter().find(|s| s.name == name).unwrap().uuid
    };
    let frame = |h: &Harness<'static, App>, uuid: &str| -> Option<(usize, usize, Vec<u8>)> {
        let f = h.state().video.as_ref().unwrap().browser_frame(uuid)?;
        let Pixels::Rgba8(px) = &f.pixels else { return None };
        Some((f.width as usize, f.height as usize, px.to_vec()))
    };
    let wait = |h: &mut Harness<'static, App>, uuid: &str, what: &str, ok: &dyn Fn(usize, usize, &[u8]) -> bool| {
        let start = std::time::Instant::now();
        loop {
            h.run_steps(1);
            if let Some((w, hh, px)) = frame(h, uuid)
                && ok(w, hh, &px)
            {
                return;
            }
            if start.elapsed().as_secs() >= 30 {
                if let Some(d) = std::env::var_os("OBS_RS_TEST_SHOT_DIR")
                    && let Some((w, hh, px)) = frame(h, uuid)
                {
                    let p = std::path::PathBuf::from(d).join("theme-echec.png");
                    image::RgbaImage::from_raw(w as u32, hh as u32, px).unwrap().save(p).unwrap();
                }
                panic!("jamais vu : {what}");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let at = |w: usize, px: &[u8], x: usize, y: usize| -> [u8; 4] { px[(y * w + x) * 4..][..4].try_into().unwrap() };
    let fond = uuid_of(&h, "Fond (Néon)");
    // Coin sombre et opaque, titre clair au centre, compte à rebours cyan.
    wait(&mut h, &fond, "fond du démarrage", &|w, hh, px| {
        let c = at(w, px, 4, hh / 2);
        let titre = (0..w)
            .flat_map(|x| (hh * 35 / 100..hh / 2).map(move |y| (x, y)))
            .filter(|&(x, y)| at(w, px, x, y)[..3].iter().all(|&v| v > 235))
            .count();
        let sous = (0..w)
            .flat_map(|x| (hh / 2..hh * 65 / 100).map(move |y| (x, y)))
            .filter(|&(x, y)| {
                let p = at(w, px, x, y);
                p[0] < 90 && p[1] > 180 && p[2] > 200
            })
            .count();
        c[3] == 255 && c[..3].iter().all(|&v| v < 120) && titre > 2000 && sous > 300
    });
    let shot = |h: &Harness<'static, App>, uuid: &str, kind: &str| {
        if let Some(d) = std::env::var_os("OBS_RS_TEST_SHOT_DIR")
            && let Some((w, hh, px)) = frame(h, uuid)
        {
            let p = std::path::PathBuf::from(d).join(format!("theme-{kind}.png"));
            image::RgbaImage::from_raw(w as u32, hh as u32, px).unwrap().save(p).unwrap();
        }
    };
    let settle = |h: &mut Harness<'static, App>| {
        if std::env::var_os("OBS_RS_TEST_SHOT_DIR").is_some() {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            h.run_steps(2);
        }
    };
    settle(&mut h);
    shot(&h, &fond, "demarrage");
    h.state_mut().pick_scene("En direct (Néon)".into());
    let habillage = uuid_of(&h, "Habillage (Néon)");
    wait(&mut h, &habillage, "cadre de la caméra", &|w, _, px| {
        let bord = at(w, px, 43, 850);
        let dedans = at(w, px, 320, 850);
        bord[3] > 240 && bord[0] > 100 && dedans[3] == 0
    });
    settle(&mut h);
    shot(&h, &habillage, "direct");
    if std::env::var_os("OBS_RS_TEST_SHOT_DIR").is_some() {
        for (scene, name, kind) in [("Pause (Néon)", "Fond (Néon) 2", "pause"), ("Fin (Néon)", "Fond (Néon) 3", "fin")]
        {
            h.state_mut().pick_scene(scene.into());
            let u = uuid_of(&h, name);
            wait(&mut h, &u, scene, &|_, _, px| px[3] == 255);
            settle(&mut h);
            shot(&h, &u, kind);
        }
        for (i, t) in [(1, "Minuit"), (2, "Braise")] {
            h.state_mut().apply_theme(i);
            let u = uuid_of(&h, &format!("Fond ({t})"));
            wait(&mut h, &u, t, &|_, _, px| px[3] == 255);
            settle(&mut h);
            shot(&h, &u, t);
        }
    }
}

/// Mode performance et tableau de bord : la case du tableau de bord coupe
/// l'aperçu (plus aucune cible rendue par le moteur), est gardée dans
/// user.ini, et « Quitter le mode performance » le rallume ; le tableau de
/// bord fait le bilan des événements du chat.
#[test]
fn mode_performance_et_tableau_de_bord() {
    use egui::accesskit::Role;
    use obs_chat::{Event, EventKind, Item, Platform};
    let dir = fixture();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(3);
    let rendered = |h: &Harness<'static, App>| h.state().video.as_ref().unwrap().last_render();
    let before = rendered(&h);
    h.run_steps(3);
    assert!(rendered(&h) > before, "l'aperçu est rendu");
    let now = std::time::SystemTime::now();
    {
        let chat = &mut h.state_mut().chat;
        chat.follow_offline("chaine");
        for (user, kind) in [
            ("Alice", EventKind::Sub { tier: 1 }),
            ("Carl", EventKind::GiftBomb { tier: 1, count: 5 }),
            ("Eve", EventKind::Bits { amount: 300 }),
            ("Rob", EventKind::Raid { viewers: 42 }),
        ] {
            chat.apply(Item::Event(Event {
                platform: Platform::Twitch,
                channel: "chaine".into(),
                user: user.into(),
                kind,
                message: String::new(),
                time: now,
            }));
        }
    }
    h.get_by_role_and_label(Role::Button, "Tableau de bord").click();
    h.run_steps(2);
    assert!(h.query_by_label_contains("5 abonnements offerts").is_some());
    assert!(h.query_by_label("1 (42 spectateurs)").is_some());
    assert!(h.query_by_label("300").is_some());
    assert!(h.query_by_label("Direct : Hors ligne").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        // Après le fondu d'entrée de la page.
        h.run_steps(8);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT3") {
        h.get_by_role_and_label(Role::Button, "Statistiques").click();
        h.run_steps(10);
        h.render().expect("rendu wgpu").save(p).unwrap();
        h.get_by_role_and_label(Role::Button, "Tableau de bord").click();
        h.run_steps(10);
    }
    h.get_by_role_and_label(Role::CheckBox, "Mode performance").click();
    h.run_steps(2);
    assert!(h.state().view.performance);
    let ini = std::fs::read_to_string(dir.join("user.ini")).unwrap();
    assert!(ini.contains("ObsRsPerformanceMode=true"), "{ini}");
    h.get_by_role_and_label(Role::Button, "Éditeur").click();
    h.run_steps(2);
    let before = rendered(&h);
    h.run_steps(5);
    assert_eq!(rendered(&h), before, "aucun aperçu rendu en mode performance");
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_role_and_label(Role::Button, "Quitter le mode performance").click();
    h.run_steps(3);
    assert!(!h.state().view.performance);
    let before = rendered(&h);
    h.run_steps(3);
    assert!(rendered(&h) > before, "l'aperçu repart");
}

/// Moments forts réels : deux clips de 2 s (rouge puis bleu, avec un son)
/// listés avec leur vignette et leur durée ; on garde 0,5 à 1,5 s du
/// premier et 0 à 1 s du second, « Assembler la vidéo » écrit un MP4 de
/// 2 s, relu image par image : rouge pendant 1 s, puis bleu, son compris.
#[test]
fn moments_forts_reels() {
    use egui::accesskit::Role;
    use obs_platform::encode::{AudioSpec, ColorSpace, MediaFrame, MediaReader, Spec, VideoSpec, Writer};
    let Some(bin) = crate::replay::bin_dir() else {
        eprintln!("FFmpeg d'OBS absent : test sauté");
        return;
    };
    let dir = fixture();
    let clip = |name: &str, rgb: [u8; 3]| {
        let path = dir.join(name);
        let spec = Spec {
            url: path.to_string_lossy().into_owned(),
            format: None,
            muxer: String::new(),
            video: Some(VideoSpec {
                codec: "libx264".into(),
                width: 128,
                height: 72,
                fps: (30, 1),
                options: vec![("preset".into(), "veryfast".into()), ("g".into(), "60".into())],
                color: ColorSpace::Bt709,
                full_range: false,
                pix_fmt: "yuv420p".into(),
            }),
            audio: vec![AudioSpec {
                codec: "aac".into(),
                sample_rate: 48000,
                channels: 2,
                bitrate: 160,
                title: String::new(),
                options: Vec::new(),
            }],
        };
        let mut w = Writer::open(&bin, &spec).unwrap();
        for f in 0..60 {
            w.video(&[rgb[0], rgb[1], rgb[2], 255].repeat(128 * 72), 128, 72, f).unwrap();
        }
        let tone: Vec<f32> =
            (0..96000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 0.5).collect();
        for k in 0..20 {
            let part = &tone[k * 4800..(k + 1) * 4800];
            w.audio(0, &[part, part], (k * 4800) as i64).unwrap();
        }
        w.finish().unwrap();
        path.to_string_lossy().into_owned()
    };
    let (a, b) = (clip("rouge.mkv", [255, 0, 0]), clip("bleu.mkv", [0, 0, 255]));
    let out = dir.join("moments.mp4");
    let mut h = harness(&dir);
    {
        let hl = &mut h.state_mut().highlights;
        hl.add(&a);
        hl.add(&b);
        hl.add(&a);
        hl.out = out.to_string_lossy().into_owned();
    }
    assert_eq!(h.state().highlights.clips.len(), 2, "un clip n'est ajouté qu'une fois");
    h.get_by_role_and_label(Role::Button, "Moments forts").click();
    let start = std::time::Instant::now();
    while h.state().highlights.clips.iter().any(|c| c.duration <= 0.0) {
        h.run_steps(1);
        assert!(start.elapsed().as_secs() < 20, "durées jamais lues");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for c in &h.state().highlights.clips {
        assert!((c.duration - 2.0).abs() < 0.1, "durée {}", c.duration);
    }
    {
        let c = &mut h.state_mut().highlights.clips;
        (c[0].start, c[0].end) = (0.5, 1.5);
        (c[1].start, c[1].end) = (0.0, 1.0);
    }
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        std::thread::sleep(std::time::Duration::from_millis(400));
        h.run_steps(2);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_role_and_label(Role::Button, "Assembler la vidéo").click();
    let start = std::time::Instant::now();
    while h.state().highlights.result.is_none() {
        h.run_steps(1);
        assert!(start.elapsed().as_secs() < 60, "assemblage jamais fini");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(h.state().highlights.result, Some(Ok(out.to_string_lossy().into_owned())));
    let mut r = MediaReader::open(&bin, &out.to_string_lossy(), "", "", None).unwrap();
    let d = r.duration_us() as f64 / 1e6;
    assert!((d - 2.0).abs() < 0.15, "durée {d}");
    let mut frames = Vec::new();
    while let Some(f) = r.next(true) {
        if let MediaFrame::Video { rgba, pts, .. } = f {
            frames.push((pts.unwrap_or(0) as f64 / 1e9, [rgba[0], rgba[1], rgba[2]]));
        }
    }
    assert!((58..=62).contains(&frames.len()), "{} images", frames.len());
    let red = |c: [u8; 3]| c[0] > 200 && c[2] < 60;
    let blue = |c: [u8; 3]| c[2] > 200 && c[0] < 60;
    for (t, c) in &frames {
        if *t < 0.95 {
            assert!(red(*c), "rouge attendu à {t:.2} s : {c:?}");
        } else if *t > 1.05 {
            assert!(blue(*c), "bleu attendu à {t:.2} s : {c:?}");
        }
    }
    let mut samples = 0usize;
    while let Some(f) = r.next(false) {
        if let MediaFrame::Audio { planes, .. } = f {
            samples += planes[0].len();
        }
    }
    assert!((90_000..=100_000).contains(&samples), "{samples} échantillons");
}

/// Collab Cam réel : un invité ajouté par la fenêtre, sa source Navigateur
/// dans la scène ; Chrome (sans fenêtre, profil à part, fausse caméra de
/// Chromium) ouvre le lien d'invitation et envoie, et le vrai CEF d'OBS
/// reçoit sa vidéo animée par VDO.Ninja. « Nouveau lien » change l'adresse
/// de la source. Passe par Internet : lancé à la main (`--ignored`).
#[test]
#[ignore = "réseau : VDO.Ninja, et Chrome pour jouer l'invité"]
fn collab_cam_reelle() {
    use egui::accesskit::Role;
    use obs_platform::screen::Pixels;
    let _cef = CEF.lock().unwrap_or_else(|e| e.into_inner());
    let chrome = std::path::Path::new(r"C:\Program Files\Google\Chrome\Application\chrome.exe");
    let Some(files) = crate::video::browser_files_dir() else {
        eprintln!("OBS absent : test sauté");
        return;
    };
    if !obs_platform::cef::files_present(&files) || !chrome.exists() {
        eprintln!("CEF d'OBS ou Chrome absent : test sauté");
        return;
    }
    let dir = fixture();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.state_mut().collab.open = true;
    h.run_steps(2);
    h.state_mut().collab.new_name = "Léa".into();
    h.run_steps(1);
    h.get_by_label_contains("Inviter").click();
    h.run_steps(2);
    assert_eq!(h.state().collab.settings.guests.len(), 1);
    assert!(h.state().collab.new_name.is_empty());
    h.get_by_role_and_label(Role::Button, "Ajouter Léa à la scène").click();
    h.run_steps(2);
    let g = h.state().collab.settings.guests[0].clone();
    let server = h.state().collab.settings.server.clone();
    let doc = h.state().doc.as_ref().unwrap();
    let src = doc.coll.sources().into_iter().find(|s| s.name == "Invité : Léa").expect("source de l'invité");
    assert_eq!(src.settings.get_string("url"), g.view(&server));
    assert!(src.settings.get_bool("reroute_audio"));
    let uuid = src.uuid.clone();
    assert!(h.query_by_label("Dans 1 source").is_some());
    let profile = dir.join("chrome");
    struct Kill(std::process::Child);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _guest = Kill(
        std::process::Command::new(chrome)
            .args([
                "--headless=new",
                &format!("--user-data-dir={}", profile.display()),
                "--use-fake-device-for-media-stream",
                "--use-fake-ui-for-media-stream",
                "--autoplay-policy=no-user-gesture-required",
                "--no-first-run",
                "--no-default-browser-check",
                "--remote-debugging-port=0",
                &format!("{}&autostart", g.invite(&server)),
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("Chrome lancé"),
    );
    // Image de la source : opaque, variée (pas un aplat).
    let frame = |h: &Harness<'static, App>| -> Option<Vec<u8>> {
        let f = h.state().video.as_ref().unwrap().browser_frame(&uuid)?;
        let Pixels::Rgba8(px) = &f.pixels else { return None };
        Some(px.to_vec())
    };
    let live = |px: &[u8]| {
        let p = px.as_chunks::<4>().0;
        let opaque = p.iter().filter(|p| p[3] > 200).count();
        let mut seen = std::collections::HashSet::new();
        for q in p.iter().step_by(97) {
            seen.insert((q[0] / 16, q[1] / 16, q[2] / 16));
        }
        opaque * 2 > p.len() && seen.len() > 6
    };
    let start = std::time::Instant::now();
    let first = loop {
        h.run_steps(1);
        if let Some(px) = frame(&h).filter(|px| live(px)) {
            break px;
        }
        assert!(start.elapsed().as_secs() < 90, "vidéo de l'invité jamais reçue");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    eprintln!("vidéo reçue en {:.1} s", start.elapsed().as_secs_f32());
    let start = std::time::Instant::now();
    loop {
        h.run_steps(1);
        if frame(&h).is_some_and(|px| live(&px) && px != first) {
            break;
        }
        assert!(start.elapsed().as_secs() < 10, "vidéo figée");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        let f = h.state().video.as_ref().unwrap().browser_frame(&uuid).unwrap();
        let Pixels::Rgba8(px) = &f.pixels else { panic!() };
        image::RgbaImage::from_raw(f.width, f.height, px.to_vec()).unwrap().save(p).unwrap();
    }
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_role_and_label(Role::Button, "Nouveau lien pour Léa").click();
    h.run_steps(2);
    let g2 = h.state().collab.settings.guests[0].clone();
    assert_ne!(g2.id, g.id);
    let doc = h.state().doc.as_ref().unwrap();
    let src = doc.coll.sources().into_iter().find(|s| s.uuid == uuid).unwrap();
    assert_eq!(src.settings.get_string("url"), g2.view(&server), "la source suit le nouveau lien");
    h.get_by_role_and_label(Role::Button, "Retirer Léa").click();
    h.run_steps(2);
    assert!(h.state().collab.settings.guests.is_empty());
    h.state_mut().browser_close();
}

/// Source VLC réelle, sans VLC : la liste (un dossier et une liste .m3u)
/// s'enchaîne rouge, vert, bleu puis reboucle ; Suivant, Précédent,
/// Arrêter (retour au début), Redémarrer par la barre de contexte ; arrêt
/// hors programme et reprise au début ; sans boucle, fin et image effacée ;
/// la piste audio choisie est bien celle lue.
#[test]
fn source_vlc_reelle() {
    use crate::media::MediaState;
    use obs_platform::encode::{AudioSpec, ColorSpace, MediaFrame, MediaReader, Spec, VideoSpec, Writer};
    const VLC: &str = "00000000-0000-4000-8000-0000000000c9";
    let Some(bin) = crate::encoder_props::obs_bin_dir() else {
        eprintln!("DLL FFmpeg d'OBS absentes : test sauté");
        return;
    };
    let dir = fixture();
    let folder = dir.join("liste");
    std::fs::create_dir_all(&folder).unwrap();
    // 0,6 s d'une couleur ; deux pistes audio (fort, puis faible).
    let clip = |path: &std::path::Path, rgb: [u8; 3]| {
        let a = |title: &str| AudioSpec {
            codec: "aac".into(),
            sample_rate: 48000,
            channels: 2,
            bitrate: 160,
            title: title.into(),
            options: Vec::new(),
        };
        let spec = Spec {
            url: path.to_string_lossy().into_owned(),
            format: None,
            muxer: String::new(),
            video: Some(VideoSpec {
                codec: "libx264".into(),
                width: 64,
                height: 48,
                fps: (30, 1),
                options: vec![("preset".into(), "veryfast".into())],
                color: ColorSpace::Bt709,
                full_range: false,
                pix_fmt: "yuv420p".into(),
            }),
            audio: vec![a("fort"), a("faible")],
        };
        let mut w = Writer::open(&bin, &spec).unwrap();
        for f in 0..18 {
            w.video(&[rgb[0], rgb[1], rgb[2], 255].repeat(64 * 48), 64, 48, f).unwrap();
        }
        let tone = |amp: f32| -> Vec<f32> {
            (0..28800).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * amp).collect()
        };
        for (track, amp) in [(0, 0.5), (1, 0.125)] {
            let t = tone(amp);
            for k in 0..6 {
                let part = &t[k * 4800..(k + 1) * 4800];
                w.audio(track, &[part, part], (k * 4800) as i64).unwrap();
            }
        }
        w.finish().unwrap();
    };
    clip(&folder.join("1-rouge.mkv"), [255, 0, 0]);
    clip(&folder.join("2-vert.mkv"), [0, 255, 0]);
    std::fs::write(folder.join("notes.txt"), "pas un média").unwrap();
    clip(&dir.join("bleu.mkv"), [0, 0, 255]);
    let m3u = dir.join("suite.m3u");
    std::fs::write(&m3u, "#EXTM3U\n#EXTINF:1,Bleu\nbleu.mkv\n").unwrap();
    // Piste audio : la deuxième est la faible.
    let peak = |track: Option<usize>| {
        let mut r = MediaReader::open_tracks(
            &bin,
            &folder.join("1-rouge.mkv").to_string_lossy(),
            "",
            "",
            None,
            obs_platform::encode::Tracks { audio: track, subtitle: None },
        )
        .unwrap();
        let mut peak = 0f32;
        while let Some(f) = r.next(false) {
            if let MediaFrame::Audio { planes, .. } = f {
                peak = planes[0].iter().fold(peak, |m, v| m.max(v.abs()));
            }
        }
        peak
    };
    let (fort, faible, defaut) = (peak(Some(0)), peak(Some(1)), peak(Some(7)));
    assert!(fort > 0.4 && (0.08..0.2).contains(&faible), "{fort} {faible}");
    assert!(defaut > 0.4, "piste absente : choix de FFmpeg ({defaut})");
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Liste", "uuid": VLC, "id": "vlc_source", "versioned_id": "vlc_source",
        "settings": {"playlist": [
            {"value": folder.to_string_lossy().replace('\\', "/"), "selected": false, "hidden": false},
            {"value": m3u.to_string_lossy().replace('\\', "/"), "selected": false, "hidden": false}
        ], "track": 2}, "mixers": 1
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Liste", "source_uuid": VLC, "id": 3, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    let px = |h: &Harness<'static, App>| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = (24 * w as usize + 32) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    let red = |c: [u8; 3]| c[0] > 200 && c[1] < 50 && c[2] < 50;
    let green = |c: [u8; 3]| c[0] < 50 && c[1] > 200 && c[2] < 50;
    let blue = |c: [u8; 3]| c[0] < 50 && c[1] < 50 && c[2] > 200;
    let state = |h: &Harness<'static, App>| h.state().video.as_ref().unwrap().media_state(VLC).unwrap();
    // L'enchaînement, puis la boucle.
    wait_for(&mut h, "rouge", |h| red(px(h)));
    wait_for(&mut h, "vert", |h| green(px(h)));
    wait_for(&mut h, "bleu (liste .m3u)", |h| blue(px(h)));
    wait_for(&mut h, "rouge (boucle)", |h| red(px(h)));
    assert_eq!(state(&h), MediaState::Playing);
    // Le son passe par la tranche du mixeur.
    let strip = h.state().strips.iter().find(|s| s.uuid == VLC).expect("tranche de la source VLC");
    assert!(matches!(strip.capture, crate::audio::Capture::Live { rate: 48000, channels: 2 }), "{:?}", strip.capture);
    // Raccourcis de la source, dans l'ordre d'OBS.
    let hk = h.state().hotkeys.clone();
    let ids = h.state().source_hk.iter().find(|s| s.uuid == VLC).unwrap().ids.clone();
    let names: Vec<String> = ids.iter().map(|&i| hk.info(i).unwrap().description.to_string()).collect();
    assert_eq!(names, ["Lecture/Pause", "Redémarrer", "Arrêter", "Suivant", "Précédent"]);
    // Barre de contexte : Suivant, Précédent, Arrêter, Redémarrer.
    h.state_mut().selected = Some(VLC.into());
    h.run_steps(2);
    wait_for(&mut h, "rouge", |h| red(px(h)));
    h.get_by_label("Suivant dans la playlist").click();
    wait_for(&mut h, "vert après Suivant", |h| green(px(h)));
    h.get_by_label("Précédent dans la playlist").click();
    wait_for(&mut h, "rouge après Précédent", |h| red(px(h)));
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Arrêter les médias").click();
    wait_for(&mut h, "arrêt", |h| state(h) == MediaState::Stopped && px(h) == [0xD1, 0xD1, 0xD1]);
    h.get_by_label("Redémarrer le média").click();
    wait_for(&mut h, "rouge au début de la liste", |h| red(px(h)));
    // Pause par le raccourci Lecture/Pause, puis reprise.
    h.state()
        .hk_queue
        .lock()
        .unwrap()
        .push(crate::scene_hotkeys::Action::Media { uuid: VLC.into(), op: crate::scene_hotkeys::MediaOp::PlayPause });
    wait_for(&mut h, "pause", |h| state(h) == MediaState::Paused);
    let c = px(&h);
    std::thread::sleep(std::time::Duration::from_millis(800));
    h.run_steps(2);
    assert_eq!(px(&h), c, "image figée en pause");
    h.state()
        .hk_queue
        .lock()
        .unwrap()
        .push(crate::scene_hotkeys::Action::Media { uuid: VLC.into(), op: crate::scene_hotkeys::MediaOp::PlayPause });
    wait_for(&mut h, "reprise", |h| state(h) == MediaState::Playing);
    // Hors programme : arrêt (« Arrêter quand la source n'est pas
    // visible ») ; de retour, la liste repart du début.
    wait_for(&mut h, "vert", |h| green(px(h)));
    h.state_mut().pick_scene("B".into());
    wait_for(&mut h, "arrêt hors programme", |h| state(h) == MediaState::Stopped);
    h.state_mut().pick_scene("A".into());
    wait_for(&mut h, "rouge au retour", |h| red(px(h)));
    // Sans boucle : la liste se termine, image effacée.
    let doc = h.state_mut().doc.as_mut().unwrap();
    doc.edit_source("Boucle", VLC, |s| s.settings.set_bool("loop", false));
    h.state_mut().refresh();
    wait_for(&mut h, "rouge", |h| red(px(h)));
    let start = std::time::Instant::now();
    while state(&h) != MediaState::Ended || px(&h) != [0xD1, 0xD1, 0xD1] {
        assert!(start.elapsed().as_secs() < 10, "fin de la liste jamais vue");
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::thread::sleep(std::time::Duration::from_millis(900));
    h.run_steps(2);
    assert_eq!(state(&h), MediaState::Ended, "pas de reprise sans boucle");
}

/// Sous-titres de la source VLC : un MKV (`tests/data/sous-titres.mkv`,
/// 320×180) à deux pistes SRT, « I » puis « MMMMMMMM ». Sans sous-titres,
/// rien d'écrit ; piste 1, un peu de texte blanc en bas ; piste 2, bien
/// plus.
#[test]
fn sous_titres_vlc_reels() {
    const VLC: &str = "00000000-0000-4000-8000-0000000000ca";
    if crate::encoder_props::obs_bin_dir().is_none() {
        eprintln!("DLL FFmpeg d'OBS absentes : test sauté");
        return;
    }
    let dir = fixture();
    let file = dir.join("sous-titres.mkv");
    std::fs::write(&file, include_bytes!("../tests/data/sous-titres.mkv")).unwrap();
    // Fichier posé à côté : la piste 3, après les deux du MKV.
    std::fs::write(dir.join("sous-titres.srt"), "1\r\n00:00:00,000 --> 00:00:01,500\r\n<i>WWWWWWWWWWWWWWWW</i>\r\n")
        .unwrap();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Film", "uuid": VLC, "id": "vlc_source", "versioned_id": "vlc_source",
        "settings": {"playlist": [{"value": file.to_string_lossy(), "selected": false, "hidden": false}]},
        "mixers": 1
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Film", "source_uuid": VLC, "id": 3, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let out = crate::video::Video::OUTPUT;
    // Largeur écrite en clair dans la moitié basse de la vidéo (320×180 en
    // haut à gauche du programme), la plus grande vue pendant `ms`.
    let white = |h: &mut Harness<'static, App>, ms: u64| {
        let start = std::time::Instant::now();
        let mut best = 0;
        while start.elapsed().as_millis() < u128::from(ms) {
            h.run_steps(1);
            let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
            // Vidéo affichée (pas le fond gris du canevas entre deux
            // lectures).
            let i = (40 * w as usize + 40) * 4;
            if img[i] > 60 {
                std::thread::sleep(std::time::Duration::from_millis(15));
                continue;
            }
            let xs: Vec<usize> = (90..180usize)
                .flat_map(|y| (0..320usize).map(move |x| (x, (y * w as usize + x) * 4)))
                .filter(|&(_, i)| img[i] > 160 && img[i + 1] > 160 && img[i + 2] > 160)
                .map(|(x, _)| x)
                .collect();
            let n = match (xs.iter().min(), xs.iter().max()) {
                (Some(a), Some(b)) => b - a + 1,
                _ => 0,
            };
            best = best.max(n);
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        best
    };
    let gray = |h: &Harness<'static, App>| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        let i = (40 * w as usize + 40) * 4;
        img[i] < 60 && img[i + 1] < 60 && img[i + 2] < 60
    };
    wait_for(&mut h, "la vidéo", gray);
    assert_eq!(white(&mut h, 1200), 0, "sous-titres coupés par défaut");
    let set = |h: &mut Harness<'static, App>, track: i64| {
        let doc = h.state_mut().doc.as_mut().unwrap();
        doc.edit_source("Sous-titres", VLC, |s| {
            s.settings.set_bool("subtitle_enable", true);
            s.settings.set_int("subtitle", track);
        });
        h.state_mut().refresh();
    };
    set(&mut h, 1);
    let one = white(&mut h, 2200);
    set(&mut h, 2);
    let two = white(&mut h, 2200);
    set(&mut h, 3);
    let three = white(&mut h, 2200);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        let (w, hh, img) = h.state().video.as_ref().unwrap().read(out).unwrap();
        image::RgbaImage::from_raw(w, hh, img).unwrap().save(p).unwrap();
    }
    assert!((1..10).contains(&one), "piste 1 : « I » écrit ({one} px de large)");
    assert!(two > 40, "piste 2 : « MMMMMMMM » ({two} px)");
    assert!(three > two + 30, "piste 3 : le fichier .srt à côté, « WWW… » ({three} px contre {two})");
    // `get_metadata` par un script, comme `vlcs_get_metadata`.
    let code = r#"obs = obslua
function lire()
    local src = obs.obs_get_source_by_name("Film")
    if src == nil then return end
    local ph = obs.obs_source_get_proc_handler(src)
    for _, k in ipairs({"title", "artist", "album", "track_number", "track_total", "genre"}) do
        local cd = obs.calldata_create()
        obs.calldata_set_string(cd, "tag_id", k)
        obs.proc_handler_call(ph, "get_metadata", cd)
        print(k .. "=" .. tostring(obs.calldata_string(cd, "tag_data")))
        obs.calldata_destroy(cd)
    end
    obs.obs_source_release(src)
    obs.timer_remove(lire)
end
obs.timer_add(lire, 100)
"#;
    let script = own_script(&dir, "meta.lua", code);
    h.state_mut().script_add(&script).expect("script chargé");
    wait_for(&mut h, "étiquettes lues", |h| script_log(h).contains("genre="));
    let log = script_log(&h);
    for line in ["title=Mon film", "artist=Moi", "album=Essais", "track_number=3", "track_total=12", "genre=nil"] {
        assert!(log.contains(line), "{line} : {log}");
    }
}

/// Page Statistiques : « Réinitialiser » remet les compteurs à zéro
/// (`OBSBasicStats::Reset`), comme le raccourci du même nom.
#[test]
fn statistiques_reinitialisees() {
    let dir = fixture();
    let mut h = harness(&dir);
    h.set_size(egui::vec2(1400.0, 1400.0));
    h.state_mut().page = crate::Page::Stats;
    h.run_steps(4);
    assert!(h.state().stats_base.frames.is_some());
    h.get_by_label_contains("Réinitialiser").click();
    h.run_steps(2);
    assert!(h.state().stats_base.frames.is_none(), "repris à la mesure suivante");
}

/// « Audio Move » dans l'application : le son reçu par la source (injecté
/// comme le ferait son lecteur, `source_signal_audio_data`) déplace Carré
/// à chaque image, sans étape d'annulation ; ses propriétés s'affichent.
#[test]
fn filtre_audio_move_reel() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let son = "00000000-0000-4000-8000-000000000b51";
    json["sources"].as_array_mut().unwrap().extend([
        serde_json::json!({
            "name": "Carré", "uuid": "00000000-0000-4000-8000-000000000901", "id": "color_source",
            "versioned_id": "color_source_v3", "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100}
        }),
        serde_json::json!({
            "name": "Son", "uuid": son, "id": "ffmpeg_source", "versioned_id": "ffmpeg_source", "settings": {},
            "filters": [{"name": "Niveau", "uuid": "00000000-0000-4000-8000-000000000b52", "id": "audio_move_filter",
                "versioned_id": "audio_move_filter", "enabled": true, "settings": {
                    "value_action": 0, "scene": "A", "sceneitem": "Carré", "transform": 1, "base_value": 20.0}}]
        }),
    ]);
    let sc = json["sources"].as_array_mut().unwrap().iter_mut().find(|s| s["name"] == "A").unwrap();
    sc["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Carré", "source_uuid": "00000000-0000-4000-8000-000000000901", "id": 3, "visible": true,
        "locked": false, "pos": {"x": 100.0, "y": 700.0}}));
    sc["settings"]["id_counter"] = 3.into();
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    h.run_steps(2);
    assert_eq!(h.state().move_filters.audio.len(), 1);
    let undo = h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned);
    let x = |h: &Harness<'static, App>| {
        let l = h.state().loaded.as_ref().unwrap();
        let a = l.scenes.iter().find(|(s, _)| s.name == "A").unwrap();
        a.1.items
            .iter()
            .find(|i| i.id == 3)
            .unwrap()
            .absolute_pos(obs_scene::Canvas::new(l.base.width, l.base.height))
            .x
    };
    let a = [0.5f32; 480];
    obs_audio::filters::capture_audio(son, &[&a, &a], 480, false);
    h.run_steps(2);
    let level = f64::from(obs_audio::db_to_mul(obs_audio::mul_to_db(0.5)));
    assert!((f64::from(x(&h)) - (1000.0 * level + 20.0)).abs() < 1e-3, "{}", x(&h));
    // Moins fort : Carré revient vers la gauche.
    let b = [0.25f32; 480];
    obs_audio::filters::capture_audio(son, &[&b, &b], 480, false);
    h.run_steps(2);
    let level = f64::from(obs_audio::db_to_mul(obs_audio::mul_to_db(0.25)));
    assert!((f64::from(x(&h)) - (1000.0 * level + 20.0)).abs() < 1e-3, "{}", x(&h));
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned), undo, "sans étape d'annulation");
    h.state_mut().open_filters(son);
    h.run_steps(4);
    for label in ["Type de mesure", "Lissage", "Transformation", "Valeur de base", "Facteur", "Seuil"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "{label}");
    }
    assert!(h.query_all_by_label_contains("Action au seuil").next().is_none(), "cachée pour une transformation");
}

/// « Move Source Swap » dans l'application : « Démarrer » échange la
/// place, l'ordre et, étirés d'après leur taille réelle, l'échelle de deux
/// éléments de la scène, sans étape d'annulation ; ses propriétés
/// s'affichent.
#[test]
fn filtre_move_source_swap_reel() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let (g, d) = ("00000000-0000-4000-8000-000000000c01", "00000000-0000-4000-8000-000000000c02");
    let sw = "00000000-0000-4000-8000-000000000c05";
    json["sources"].as_array_mut().unwrap().extend([
        serde_json::json!({
            "name": "Gauche", "uuid": g, "id": "color_source", "versioned_id": "color_source_v3",
            "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100}
        }),
        serde_json::json!({
            "name": "Droite", "uuid": d, "id": "color_source", "versioned_id": "color_source_v3",
            "settings": {"color": 0xFF00_FF00u32, "width": 200, "height": 100}
        }),
    ]);
    let sc = json["sources"].as_array_mut().unwrap().iter_mut().find(|s| s["name"] == "A").unwrap();
    let items = sc["settings"]["items"].as_array_mut().unwrap();
    let base = items.len();
    items.extend([
        serde_json::json!({"name": "Gauche", "source_uuid": g, "id": 3, "visible": true, "locked": false,
            "pos": {"x": 100.0, "y": 100.0}}),
        serde_json::json!({"name": "Droite", "source_uuid": d, "id": 4, "visible": true, "locked": false,
            "pos": {"x": 1000.0, "y": 500.0}}),
    ]);
    sc["settings"]["id_counter"] = 4.into();
    sc["filters"] = serde_json::json!([{"name": "Échange", "uuid": sw, "id": "move_source_swap_filter",
        "versioned_id": "move_source_swap_filter", "enabled": false, "settings": {
            "source1": "Gauche", "source2": "Droite", "duration": 0, "change_order": 1, "stretch": true}}]);
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    // Les tailles réelles viennent du rendu.
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(4);
    assert_eq!(h.state().video.as_ref().unwrap().sizes().get(d), Some(&(200, 100)));
    let undo = h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned);
    let item = |h: &Harness<'static, App>, id: i64| {
        let l = h.state().loaded.as_ref().unwrap();
        let a = l.scenes.iter().find(|(s, _)| s.name == "A").unwrap();
        let k = a.1.items.iter().position(|i| i.id == id).unwrap();
        let it = &a.1.items[k];
        let c = obs_scene::Canvas::new(l.base.width, l.base.height);
        (k, it.absolute_pos(c), it.canvas_scale(c))
    };
    assert_eq!((item(&h, 3).0, item(&h, 4).0), (base, base + 1));
    let a_uuid = h.state().loaded.as_ref().unwrap().scenes.iter().find(|(s, _)| s.name == "A").unwrap().0.uuid.clone();
    h.state_mut().move_pending.clicks.push((sw.to_owned(), "move_source_start".to_owned()));
    h.run_steps(2);
    let ((k3, p3, s3), (k4, p4, s4)) = (item(&h, 3), item(&h, 4));
    assert_eq!((k3, k4), (base + 1, base), "ordre échangé");
    assert_eq!((p3.x, p3.y, p4.x, p4.y), (1000.0, 500.0, 100.0, 100.0));
    // Gauche (100 de large) prend la taille à l'écran de Droite (200).
    assert!((s3.x - 2.0).abs() < 1e-5 && (s4.x - 0.5).abs() < 1e-5, "{s3:?} {s4:?}");
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned), undo, "sans étape d'annulation");
    h.state_mut().open_filters(&a_uuid);
    h.run_steps(4);
    for label in ["Étirer", "Courbe", "Visibilité et ordre", "Mouvement simultané"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "{label}");
    }
}

/// « Move Video Capture Device » dans l'application, avec une caméra
/// d'essai à la place du périphérique : « Démarrer » amène le zoom à la
/// valeur choisie ; ses propriétés s'affichent avec les réglages que la
/// caméra annonce.
#[test]
fn filtre_move_directshow_reel() {
    use obs_platform::dshow_control::{Iface, Range};
    use std::sync::{Arc, Mutex};
    struct Cam(Mutex<i32>);
    impl crate::move_filter::Camera for Cam {
        fn has(&self, iface: Iface) -> bool {
            iface == Iface::Camera
        }
        fn get(&self, iface: Iface, prop: i32) -> Option<(i32, i32)> {
            (iface == Iface::Camera && prop == 3).then(|| (*self.0.lock().unwrap(), 2))
        }
        fn range(&self, iface: Iface, prop: i32) -> Option<Range> {
            (iface == Iface::Camera && prop == 3).then_some(Range {
                min: 100,
                max: 500,
                delta: 10,
                default: 100,
                caps: 3,
            })
        }
        fn set(&self, _: Iface, _: i32, value: i32, _: i32) {
            *self.0.lock().unwrap() = value;
        }
    }
    let cam = Arc::new(Cam(Mutex::new(100)));
    crate::move_filter_app::TEST_CAMERA.with(|c| *c.borrow_mut() = Some(cam.clone()));
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let src = "00000000-0000-4000-8000-000000000d01";
    let f = "00000000-0000-4000-8000-000000000d02";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Caméra", "uuid": src, "id": "color_source", "versioned_id": "color_source_v3", "settings": {},
        "filters": [{"name": "Zoomer", "uuid": f, "id": "move_directshow_filter",
            "versioned_id": "move_directshow_filter", "enabled": false, "settings": {
                "device": "Webcam:essai", "setting_name": "camera_control_3", "setting_int": 300,
                "custom_duration": true, "duration": 0}}]
    }));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    h.run_steps(2);
    assert_eq!(*cam.0.lock().unwrap(), 100);
    let undo = h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned);
    h.state_mut().move_pending.clicks.push((f.to_owned(), "move_filter_start".to_owned()));
    h.run_steps(2);
    assert_eq!(*cam.0.lock().unwrap(), 300);
    assert_eq!(h.state().doc.as_ref().unwrap().undo_label().map(str::to_owned), undo, "sans étape d'annulation");
    h.state_mut().open_filters(src);
    h.run_steps(4);
    for label in ["Périphérique", "Type de mouvement", "Réglage", "Lire la valeur", "Valeur"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "{label}");
    }
    let (_, camera) = h.state().move_filters.directshow_camera(f).unwrap();
    assert!(camera.is_some(), "interfaces gardées par le filtre");
    crate::move_filter_app::TEST_CAMERA.with(|c| *c.borrow_mut() = None);
}

/// Table des transitions dans l'application : les entrées posées deviennent
/// les transitions forcées des scènes d'après la scène actuelle (et le
/// changement de scène joue la bonne), rangées dans la collection, suivies
/// au renommage ; raccourcis « activer » / « désactiver » ; requêtes du
/// vendeur WebSocket ; fenêtre Outils.
#[test]
fn table_des_transitions_reelle() {
    use crate::transition_table as tt;
    let dir = fixture();
    let mut h = harness(&dir);
    let video = crate::video::Video::new(None);
    let gpu = video.is_some();
    h.state_mut().video = video;
    h.run_steps(3);
    let private = |h: &Harness<'static, App>, scene: &str| {
        let l = h.state().loaded.as_ref().unwrap();
        let p = &l.scene(scene).unwrap().0.private_settings;
        (p.get_string("transition").to_owned(), p.get_int("transition_duration"))
    };
    // Raccourcis du module.
    let names: Vec<String> = h.state().hotkeys.hotkeys().iter().map(|i| i.name.to_string()).collect();
    assert!(tt::HOTKEYS.iter().all(|n| names.iter().any(|x| x == n)), "{names:?}");
    // De A vers B : Fondu 1200 ms ; de n'importe laquelle vers C : Coupure.
    h.state_mut().transition_table_set(tt::MAIN, "A", "B", "Fondu", 1200);
    h.state_mut().transition_table_set(tt::MAIN, "N'importe laquelle", "C", "Coupure", 700);
    h.run_steps(2);
    assert_eq!(private(&h, "B"), ("Fondu".into(), 1200));
    assert_eq!(private(&h, "C"), ("Coupure".into(), 700));
    assert_eq!(private(&h, "A").0, "");
    // Le changement de scène joue la transition forcée.
    h.state_mut().pick_scene("B".into());
    h.run_steps(1);
    if gpu {
        let (id, d) = h.state().video.as_ref().unwrap().program_transition().expect("transition en cours");
        assert_eq!((id.as_str(), d.as_millis()), ("fade_transition", 1200));
    }
    h.run_steps(3);
    // Depuis B : plus rien vers A ni B, toujours Coupure vers C.
    assert_eq!(private(&h, "B").0, "");
    assert_eq!(private(&h, "C"), ("Coupure".into(), 700));
    // Rangée dans la collection.
    let c = saved(&mut h, &dir);
    let m = c.data.get_obj("modules").unwrap().get_obj(tt::MODULE).unwrap().clone();
    assert_eq!(m.get_array("transitions").unwrap().len(), 2);
    // Renommage de A : la table suit.
    let a = h.state().loaded.as_ref().unwrap().scene("A").unwrap().0.uuid.clone();
    h.state_mut().doc.as_mut().unwrap().rename(&a, "Accueil").unwrap();
    h.state_mut().refresh();
    let m = h.state().doc.as_ref().unwrap().coll.data.get_obj("modules").unwrap().get_obj(tt::MODULE).unwrap().clone();
    let froms: Vec<String> =
        m.get_array("transitions").unwrap().iter().map(|d| d.get_string("from_scene").to_owned()).collect();
    assert_eq!(froms, ["Accueil", "Any"]);
    // Désactivée par raccourci : les transitions forcées sont retirées ;
    // réactivée : recalculées.
    h.state().hk_queue.lock().unwrap().push(crate::scene_hotkeys::Action::TransitionTable(false));
    h.run_steps(2);
    assert_eq!(private(&h, "C").0, "");
    h.state().hk_queue.lock().unwrap().push(crate::scene_hotkeys::Action::TransitionTable(true));
    h.run_steps(2);
    assert_eq!(private(&h, "C").0, "Coupure");
    // Vendeur WebSocket « transition-table ».
    let r = h.state_mut().ws_call(
        "CallVendorRequest",
        serde_json::json!({"vendorName": "transition-table", "requestType": "get_transition",
            "requestData": {"canvas": "Main", "from_scene": "B", "to_scene": "C"}}),
    );
    assert_eq!(
        r.data.unwrap()["responseData"],
        serde_json::json!({"transition": "Coupure", "duration": 700, "success": true})
    );
    let r = h.state_mut().ws_call(
        "CallVendorRequest",
        serde_json::json!({"vendorName": "transition-table", "requestType": "set_transition",
            "requestData": {"from_scene": "B", "to_scene": "Accueil", "transition": "Fondu", "duration": 400}}),
    );
    assert_eq!(r.data.unwrap()["responseData"]["success"], true);
    let r = h.state_mut().ws_call(
        "CallVendorRequest",
        serde_json::json!({"vendorName": "transition-table", "requestType": "get_table"}),
    );
    assert_eq!(r.data.unwrap()["responseData"]["transitions"].as_array().unwrap().len(), 3);
    // Le module n'applique qu'au prochain changement de scène.
    assert_eq!(private(&h, "Accueil").0, "");
    h.state_mut().pick_scene("C".into());
    h.run_steps(2);
    h.state_mut().pick_scene("B".into());
    h.run_steps(2);
    assert_eq!(private(&h, "Accueil"), ("Fondu".into(), 400));
    // Fenêtre Outils.
    h.state_mut().open_transition_table();
    h.run_steps(4);
    for label in ["Table des transitions", "Canevas", "Définir", "Matrice", "Exporter", "Importer"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "{label}");
    }
}

/// Downstream Keyer dans l'application : la scène du keyer passe sur le
/// canal 7, au-dessus du programme (rendu GPU), avec sa transition ; la
/// « Source de sortie » montre ce canal puis sa couleur de secours ;
/// raccourcis inscrits (« Hide on », lien, « Show on » sur la scène) ;
/// collection, renommage, vendeur WebSocket, dock.
#[test]
fn downstream_keyer_reel() {
    use crate::downstream_keyer as dk;
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = "00000000-0000-4000-8000-000000000d01";
    let sortie = "00000000-0000-4000-8000-000000000d02";
    json["sources"].as_array_mut().unwrap().extend([
        serde_json::json!({"name": "Carré", "uuid": carre, "id": "color_source", "versioned_id": "color_source_v3",
            "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100}}),
        serde_json::json!({"name": "Sortie", "uuid": sortie, "id": dk::OUTPUT_ID, "versioned_id": dk::OUTPUT_ID,
            "settings": {"channel": 7, "color": 0xFF00_FF00u32}}),
    ]);
    json["sources"][0]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Sortie", "source_uuid": sortie, "id": 7, "visible": true, "locked": false}));
    json["sources"][1]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Carré", "source_uuid": carre, "id": 1, "visible": true, "locked": false}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let video = crate::video::Video::new(None);
    let gpu = video.is_some();
    h.state_mut().video = video;
    h.run_steps(3);
    let px = |h: &Harness<'static, App>, x: usize, y: usize| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (y * w as usize + x) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    let call = |h: &mut Harness<'static, App>, kind: &str, data: serde_json::Value| {
        let r = h.state_mut().ws_call(
            "CallVendorRequest",
            serde_json::json!({"vendorName": "downstream-keyer", "requestType": kind, "requestData": data}),
        );
        r.data.unwrap()["responseData"].clone()
    };
    const GRIS: [u8; 3] = [209, 209, 209];
    const ROUGE: [u8; 3] = [255, 0, 0];
    const VERT: [u8; 3] = [0, 255, 0];
    // Un keyer par défaut, ses raccourcis.
    assert_eq!(h.state().dsk.views.len(), 1);
    assert_eq!(h.state().dsk.views[0].keyers[0].channel, 7);
    let names = |h: &Harness<'static, App>| -> Vec<String> {
        h.state().hotkeys.hotkeys().iter().map(|i| i.name.to_string()).collect()
    };
    for n in ["Hide on DSK 1", "Enable Tie DSK 1", "Disable Tie DSK 1"] {
        assert!(names(&h).iter().any(|x| x == n), "{n}");
    }
    if gpu {
        assert_eq!(px(&h, 50, 50), GRIS);
        assert_eq!(px(&h, 150, 150), GRIS);
    }
    // B ajoutée puis choisie par le vendeur : le canal 7 la montre
    // par-dessus le programme, la source de sortie aussi.
    let r = call(&mut h, "dsk_add_scene", serde_json::json!({"dsk_name": "DSK 1", "scene": "B"}));
    assert_eq!(r["success"], true);
    h.run_steps(2);
    assert!(names(&h).iter().any(|x| x == "Show on DSK 1"), "paire inscrite sur la scène B");
    let r = call(&mut h, "dsk_select_scene", serde_json::json!({"dsk_name": "DSK 1", "scene": "B"}));
    assert_eq!(r["success"], true);
    h.run_steps(3);
    let shown = |h: &Harness<'static, App>| {
        h.state().dsk.channels.get(&(String::new(), 7)).and_then(|s| s.active().map(str::to_owned))
    };
    assert_eq!(shown(&h).as_deref(), Some("00000000-0000-4000-8000-00000000000b"));
    if gpu {
        assert_eq!(px(&h, 50, 50), ROUGE);
        assert_eq!(px(&h, 150, 150), GRIS);
        let size = h.state().video.as_ref().unwrap().sizes().get(sortie).copied();
        assert_eq!(size, Some((1920, 1080)));
    }
    assert_eq!(call(&mut h, "dsk_get_scene", serde_json::json!({"dsk_name": "DSK 1"}))["scene"], "B");
    // « Aucune » : canal vidé ; la source de sortie prend sa couleur de
    // secours à sa dernière taille.
    let id = h.state().dsk.views[0].keyers[0].id;
    h.state().hk_queue.lock().unwrap().push(crate::scene_hotkeys::Action::Dsk { keyer: id, op: dk::Op::Null });
    h.run_steps(3);
    assert!(shown(&h).is_none());
    if gpu {
        assert_eq!(px(&h, 150, 150), VERT);
    }
    // Raccourci « Show on » de la scène, avec un fondu de 1 s.
    let r = call(
        &mut h,
        "dsk_set_transition",
        serde_json::json!({"dsk_name": "DSK 1", "transition": "Fondu", "transition_duration": 1000}),
    );
    assert_eq!(r["success"], true);
    let key = h.state().dsk.views[0].keyers[0].scenes[0].key;
    h.state().hk_queue.lock().unwrap().push(crate::scene_hotkeys::Action::Dsk { keyer: id, op: dk::Op::Show(key) });
    h.run_steps(1);
    let next = h.state().dsk.channels[&(String::new(), 7)].next.clone().expect("fondu en cours");
    assert_eq!((next.id.as_str(), next.ms), ("fade_transition", 1000));
    // Le fondu suit l'horloge réelle.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    h.run_steps(2);
    assert!(h.state().dsk.channels[&(String::new(), 7)].next.is_none());
    if gpu {
        assert_eq!(px(&h, 50, 50), ROUGE);
    }
    // Rangé dans la collection, avec la paire de la scène.
    let c = saved(&mut h, &dir);
    let m = c.data.get_obj("modules").unwrap();
    assert_eq!(m.get_int("downstream_keyers_channel"), 7);
    let k = m.get_array("downstream_keyers").unwrap().iter().next().unwrap().clone();
    assert_eq!((k.get_string("name"), k.get_string("transition")), ("DSK 1", "Fondu"));
    assert_eq!(k.get_int("transition_duration"), 1000);
    assert_eq!(k.get_array("scenes").unwrap().len(), 1);
    // Les touches de la scène (écrites par Paramètres > Raccourcis)
    // comprennent la paire du keyer.
    let hk = h.state().scene_hk.iter().find(|s| s.name == "B").unwrap().data();
    assert!(hk.get_array("Show on DSK 1").is_some() && hk.get_array("Hide on DSK 1").is_some(), "{}", hk.to_json());
    // Renommage de B : la ligne suit.
    let b = "00000000-0000-4000-8000-00000000000b";
    h.state_mut().doc.as_mut().unwrap().rename(b, "Bandeau").unwrap();
    h.state_mut().refresh();
    h.run_steps(2);
    assert_eq!(h.state().dsk.views[0].keyers[0].scenes[0].name, "Bandeau");
    // Scènes du canal : actives.
    assert!(h.state().active_sets().0.iter().any(|u| u == carre));
    // Vendeur : un keyer de plus sur le canal 8, requête inconnue.
    call(&mut h, "add_downstream_keyer", serde_json::json!({"dsk_name": "Bas"}));
    assert_eq!(h.state().dsk.views[0].keyers[1].channel, 8);
    let r = h
        .state_mut()
        .ws_call("CallVendorRequest", serde_json::json!({"vendorName": "downstream-keyer", "requestType": "inconnue"}));
    assert!(r.data.is_none());
    // Le dock.
    h.state_mut().layout.show(crate::layout::Dock::Keyer);
    h.run_steps(4);
    for label in ["DSK 1", "Bas", "Bandeau", "Lier", "Ajouter", "Aucune", "Réglages du keyer"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "{label}");
    }
}

/// Source « Gradient » dans l'application : 200 × 100, gris D1 vers noir
/// de gauche à droite (270°), lue sur le GPU ; tournée à 90°, le sens
/// s'inverse (texture redessinée) ; mélange sRGB : milieu plus clair.
#[test]
fn source_gradient_reel() {
    use crate::gradient_source as gr;
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let grad = "00000000-0000-4000-8000-000000000e41";
    let b = "00000000-0000-4000-8000-00000000000b";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Dégradé", "uuid": grad,
        "id": gr::ID, "versioned_id": gr::ID, "settings": {"width": 200, "height": 100}}));
    json["sources"][1]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Dégradé", "source_uuid": grad, "id": 1, "visible": true, "locked": false}));
    json["sources"][0]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "B", "source_uuid": b, "id": 3, "visible": true, "locked": false}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let video = crate::video::Video::new(None);
    if video.is_none() {
        eprintln!("pas de GPU : passé");
        return;
    }
    h.state_mut().video = video;
    h.run_steps(3);
    let px = |h: &Harness<'static, App>, x: usize, y: usize| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (y * w as usize + x) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    let set = |h: &mut Harness<'static, App>, json: &str| {
        let settings = obs_data::Data::from_json(json).unwrap();
        h.state_mut().doc.as_mut().unwrap().edit_source_quiet(grad, |s| s.settings = settings);
        h.state_mut().refresh();
        h.run_steps(3);
    };
    let near = |p: [u8; 3], v: i32| p.iter().all(|c| (i32::from(*c) - v).abs() <= 3);
    assert_eq!(h.state().video.as_ref().unwrap().sizes().get(grad), Some(&(200, 100)));
    assert!(near(px(&h, 1, 50), 209), "{:?}", px(&h, 1, 50));
    assert!(near(px(&h, 100, 50), 104), "{:?}", px(&h, 100, 50));
    assert!(near(px(&h, 198, 50), 1), "{:?}", px(&h, 198, 50));
    // Hors de la source : le fond de la scène.
    assert_eq!(px(&h, 205, 50), [209, 209, 209]);
    set(&mut h, r#"{"width": 200, "height": 100, "rotation": 90.0}"#);
    assert!(near(px(&h, 1, 50), 1) && near(px(&h, 198, 50), 209), "{:?} {:?}", px(&h, 1, 50), px(&h, 198, 50));
    set(&mut h, r#"{"width": 200, "height": 100, "srgb": true}"#);
    assert!(near(px(&h, 100, 50), 152), "{:?}", px(&h, 100, 50));
}

/// 3D Effect dans l'application : un carré rouge de 100 × 100 sur le
/// fond gris, réduit de moitié (centré), décalé en orthographique, puis
/// tourné autour de Y en perspective (le bord qui s'approche plus haut que
/// l'autre) : pixels lus sur le GPU aux places que donne le calcul des
/// matrices du module.
#[test]
fn effet_3d_reel() {
    use crate::effect_3d as e3;
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = "00000000-0000-4000-8000-000000000e31";
    let b = "00000000-0000-4000-8000-00000000000b";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Carré", "uuid": carre,
        "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100},
        "filters": [{"name": "3D", "uuid": "00000000-0000-4000-8000-000000000e32", "id": e3::ID,
            "versioned_id": e3::ID, "enabled": true, "settings": {"scale_x": 50.0, "scale_y": 50.0}}]}));
    json["sources"][1]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Carré", "source_uuid": carre, "id": 1, "visible": true, "locked": false}));
    json["sources"][0]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "B", "source_uuid": b, "id": 3, "visible": true, "locked": false}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let video = crate::video::Video::new(None);
    let Some(_) = &video else {
        eprintln!("pas de GPU : passé");
        return;
    };
    h.state_mut().video = video;
    h.run_steps(3);
    let px = |h: &Harness<'static, App>, x: f32, y: f32| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (y as usize * w as usize + x as usize) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    let set = |h: &mut Harness<'static, App>, json: &str| {
        let settings = obs_data::Data::from_json(json).unwrap();
        h.state_mut().doc.as_mut().unwrap().edit_source_quiet(carre, |s| {
            s.filters[0].settings = settings;
        });
        h.state_mut().refresh();
        h.run_steps(3);
    };
    const GRIS: [u8; 3] = [209, 209, 209];
    let red = |p: [u8; 3]| p[0] >= 250 && p[1] <= 6 && p[2] <= 6;
    // Échelle 50 % : le carré de 25 à 75.
    assert!(red(px(&h, 30.0, 30.0)) && red(px(&h, 70.0, 70.0)), "{:?}", px(&h, 30.0, 30.0));
    assert_eq!(px(&h, 20.0, 50.0), GRIS);
    assert_eq!(px(&h, 80.0, 50.0), GRIS);
    // Orthographique, 20 px à droite : de 20 à 100 (coupé au bord de la
    // texture de la cible).
    set(&mut h, r#"{"mode": 1, "pos_x": 20.0}"#);
    assert!(red(px(&h, 25.0, 50.0)) && red(px(&h, 98.0, 50.0)), "{:?}", px(&h, 25.0, 50.0));
    assert_eq!(px(&h, 15.0, 50.0), GRIS);
    assert_eq!(px(&h, 105.0, 50.0), GRIS);
    // Perspective, 40° autour de Y, moitié de la taille : coins projetés
    // par le `ViewProj` du module.
    let json = r#"{"rot_y": 40.0, "scale_x": 50.0, "scale_y": 50.0}"#;
    set(&mut h, json);
    let mut d = obs_data::Data::from_json(json).unwrap();
    e3::defaults(&mut d);
    let vp = e3::view_proj(&e3::Params::read(&d), 100.0, 100.0);
    let proj = |x: f32, y: f32| {
        let c = |col: usize| x * vp[col * 4] + y * vp[col * 4 + 1] + vp[col * 4 + 3];
        ((c(0) / c(3) + 1.0) * 50.0, (1.0 - c(1) / c(3)) * 50.0)
    };
    let (tl, bl, tr, br) = (proj(0.0, 0.0), proj(0.0, 100.0), proj(100.0, 0.0), proj(100.0, 100.0));
    let (hl, hr) = (bl.1 - tl.1, br.1 - tr.1);
    assert!((hl - hr).abs() > 8.0, "hauteurs {hl} {hr}");
    // Juste sous le coin haut du bord le plus haut : rouge ; même hauteur
    // près de l'autre bord, plus court : le fond.
    let (tall, short) = if hl > hr { (tl, tr) } else { (tr, tl) };
    let inward = if hl > hr { 3.0 } else { -3.0 };
    let y = tall.1 + 3.0;
    assert!(red(px(&h, tall.0 + inward, y)), "bord haut {:?} à {:?}", px(&h, tall.0 + inward, y), (tall, short));
    assert_eq!(px(&h, short.0 - inward, y), GRIS, "bord court à {:?}", (tall, short));
    // À mi-hauteur : le bord qui s'approche sort de la texture à gauche
    // (rouge jusqu'au bord), le bord qui s'éloigne passe à x ≈ 61,7.
    let (left, right) = (proj(0.0, 50.0).0, proj(100.0, 50.0).0);
    assert!(left < 0.0 && (55.0..95.0).contains(&right), "{left} {right}");
    assert!(red(px(&h, 1.0, 50.0)) && red(px(&h, right - 3.0, 50.0)), "{right}");
    assert_eq!(px(&h, right + 3.0, 50.0), GRIS, "droite {right}");
}

/// Scale To Sound dans l'application : le carré rouge de 100 px suit le
/// niveau du son de la scène B, injecté comme le ferait sa capture audio
/// (`obs_source_add_audio_capture_callback`) ; silence : taille minimale,
/// -20 dB : 75 %, -6 dB : 92 %, alignement en haut à gauche comme le module.
#[test]
fn scale_to_sound_reel() {
    use crate::scale_to_sound as sts;
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = "00000000-0000-4000-8000-000000000e41";
    let b = "00000000-0000-4000-8000-00000000000b";
    let name_b = json["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["uuid"] == b)
        .map(|s| s["name"].as_str().unwrap().to_owned())
        .unwrap();
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Carré", "uuid": carre,
        "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100},
        "filters": [{"name": "Son", "uuid": "00000000-0000-4000-8000-000000000e42", "id": sts::ID,
            "versioned_id": sts::ID, "enabled": true,
            "settings": {"STS_AUDSRC": name_b, "STS_MINPER": 50}}]}));
    json["sources"][1]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Carré", "source_uuid": carre, "id": 1, "visible": true, "locked": false}));
    json["sources"][0]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "B", "source_uuid": b, "id": 3, "visible": true, "locked": false}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let video = crate::video::Video::new(None);
    let Some(_) = &video else {
        eprintln!("pas de GPU : passé");
        return;
    };
    h.state_mut().video = video;
    h.run_steps(3);
    let px = |h: &Harness<'static, App>, x: f32, y: f32| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (y as usize * w as usize + x as usize) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    // Un paquet de 480 échantillons constants avant chaque image.
    let sound = |h: &mut Harness<'static, App>, amp: f32| {
        let plane = vec![amp; 480];
        for _ in 0..3 {
            obs_audio::filters::capture_audio(b, &[&plane, &plane], 480, false);
            h.run_steps(1);
        }
    };
    const GRIS: [u8; 3] = [209, 209, 209];
    let red = |p: [u8; 3]| p[0] >= 250 && p[1] <= 6 && p[2] <= 6;
    // Bord droit du carré dessiné, cherché sur la ligne y = 10.
    let edge = |h: &Harness<'static, App>| (0..120).take_while(|&x| red(px(h, x as f32, 10.0))).count();
    sound(&mut h, 0.0);
    assert_eq!(edge(&h), 50, "silence");
    assert_eq!(px(&h, 10.0, 55.0), GRIS);
    sound(&mut h, 0.1);
    assert_eq!(edge(&h), 75, "-20 dB");
    sound(&mut h, 0.5);
    assert_eq!(edge(&h), 92, "-6 dB");
    assert!(red(px(&h, 10.0, 90.0)) && px(&h, 10.0, 94.0) == GRIS, "{:?}", px(&h, 10.0, 94.0));
}

/// Dynamic Delay dans l'application, sur le GPU : « Pause » fige l'image
/// du moment pendant que la cible passe au vert (le décalage grandit),
/// « Sauter à la fin » revient au direct, « Avant » rend la vitesse 1 ;
/// la source de texte affiche vitesse, visée et décalage ; neuf raccourcis
/// sur la source ; filtre désactivé : la cible directe.
#[test]
fn dynamic_delay_reel() {
    use crate::dynamic_delay as dd;
    use std::time::Duration;
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = "00000000-0000-4000-8000-000000000e81";
    let delay = "00000000-0000-4000-8000-000000000e82";
    let texte = "00000000-0000-4000-8000-000000000e83";
    let b = "00000000-0000-4000-8000-00000000000b";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Carré", "uuid": carre,
        "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100},
        "filters": [{"name": "Délai", "uuid": delay, "id": dd::ID, "versioned_id": dd::ID, "enabled": true,
            "settings": {"duration": 2.0, "easing_duration": 0.0, "text_source": "Vitesse"}}]}));
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Vitesse", "uuid": texte,
        "id": "text_gdiplus", "versioned_id": "text_gdiplus_v3", "settings": {"text": ""}}));
    json["sources"][1]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Carré", "source_uuid": carre, "id": 1, "visible": true, "locked": false}));
    json["sources"][0]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "B", "source_uuid": b, "id": 3, "visible": true, "locked": false}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let names: Vec<String> = h.state().hotkeys.hotkeys().into_iter().map(|i| i.name.to_string()).collect();
    for (n, _) in dd::HOTKEYS {
        assert!(names.iter().any(|x| x == n), "raccourci {n}");
    }
    let video = crate::video::Video::new(None);
    let Some(_) = &video else {
        eprintln!("pas de GPU : passé");
        return;
    };
    h.state_mut().video = video;
    let px = |h: &Harness<'static, App>| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (50 * w as usize + 50) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    let text = |h: &Harness<'static, App>| {
        h.state().loaded.as_ref().unwrap().source(texte).unwrap().settings.get_string("text").to_owned()
    };
    let run = |h: &mut Harness<'static, App>, ms: u64| {
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let key = |h: &mut Harness<'static, App>, index: usize| {
        h.state()
            .hk_queue
            .lock()
            .unwrap()
            .push(crate::scene_hotkeys::Action::FilterSingle { filter: delay.to_owned(), index });
        h.run_steps(1);
    };
    let color = |h: &mut Harness<'static, App>, c: u32| {
        h.state_mut().doc.as_mut().unwrap().edit_source_quiet(carre, |s| s.settings.set_int("color", i64::from(c)));
        h.state_mut().refresh();
    };
    run(&mut h, 400);
    assert_eq!(px(&h), [255, 0, 0]);
    assert_eq!(text(&h), "Speed: 100.0%%\nTarget speed: 100.0%\nTime diff: 0.0 seconds");
    // Pause, puis la cible passe au vert : l'image reste rouge (celle
    // gardée juste après la pause, comme le module).
    key(&mut h, 8);
    run(&mut h, 150);
    color(&mut h, 0xFF00_FF00);
    run(&mut h, 400);
    assert_eq!(px(&h), [255, 0, 0], "figée");
    let t = text(&h);
    assert!(t.starts_with("Speed: 0.0%%\nTarget speed: 0.0%\nTime diff: "), "{t}");
    let lag: f64 = t.rsplit("Time diff: ").next().unwrap().trim_end_matches(" seconds").parse().unwrap();
    assert!(lag >= 0.3, "décalage {lag}");
    // Retour au direct puis vitesse 1 : le vert.
    key(&mut h, 1);
    key(&mut h, 2);
    run(&mut h, 200);
    assert_eq!(px(&h), [0, 255, 0], "direct");
    assert!(text(&h).starts_with("Speed: 100.0%%"), "{}", text(&h));
    // Filtre désactivé : la cible telle quelle.
    color(&mut h, 0xFFFF_0000);
    h.state_mut().doc.as_mut().unwrap().edit_source_quiet(carre, |s| s.filters[0].enabled = false);
    h.state_mut().refresh();
    run(&mut h, 100);
    assert_eq!(px(&h), [0, 0, 255]);
}

/// Directory watch media dans l'application : une source image prend le
/// fichier le plus récemment modifié de son dossier, puis le nouveau qui
/// arrive ; extension sans fichier : vidée ; ordre alphabétique ;
/// raccourcis « Au hasard » et « Vider » ; une source VLC voit sa liste
/// s'allonger sans doublon, « Supprimer le premier » efface le fichier du
/// disque ; raccourcis inscrits sur les sources (quatre de plus pour VLC).
#[test]
fn dir_watch_media_reel() {
    use crate::dir_watch_media as dwm;
    use std::time::{Duration, SystemTime};
    let dir = fixture();
    let watch = dir.join("regarde");
    std::fs::create_dir_all(&watch).unwrap();
    let png = |name: &str, c: [u8; 4], age: u64| {
        let p = watch.join(name);
        image::RgbaImage::from_pixel(2, 2, image::Rgba(c)).save(&p).unwrap();
        let f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
    };
    png("a.png", [255, 0, 0, 255], 300);
    png("b.png", [0, 255, 0, 255], 200);
    let dir_s = watch.to_string_lossy().replace('\\', "/");
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let img = "00000000-0000-4000-8000-000000000e71";
    let vlc = "00000000-0000-4000-8000-000000000e73";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Image", "uuid": img,
        "id": "image_source", "versioned_id": "image_source", "settings": {},
        "filters": [{"name": "Dossier", "uuid": "00000000-0000-4000-8000-000000000e72", "id": dwm::ID,
            "versioned_id": dwm::ID, "enabled": true, "settings": {"dir": dir_s, "scan_interval": 100}}]}));
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Liste", "uuid": vlc,
        "id": "vlc_source", "versioned_id": "vlc_source", "settings": {},
        "filters": [{"name": "Dossier", "uuid": "00000000-0000-4000-8000-000000000e74", "id": dwm::ID,
            "versioned_id": dwm::ID, "enabled": true,
            "settings": {"dir": dir_s, "scan_interval": 100, "extension": "png"}}]}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let file = |h: &Harness<'static, App>| {
        h.state().loaded.as_ref().unwrap().source(img).unwrap().settings.get_string("file").to_owned()
    };
    let playlist = |h: &Harness<'static, App>| -> Vec<String> {
        let l = h.state().loaded.as_ref().unwrap();
        let s = &l.source(vlc).unwrap().settings;
        s.get_array("playlist")
            .map(|a| a.iter().map(|i| i.get_string("value").to_owned()).collect())
            .unwrap_or_default()
    };
    let at = |name: &str| format!("{dir_s}/{name}");
    let slow = |h: &mut Harness<'static, App>, what: &str, f: &dyn Fn(&Harness<'static, App>) -> bool| {
        let start = std::time::Instant::now();
        while !f(h) {
            assert!(start.elapsed().as_secs() < 5, "attendu : {what}");
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    slow(&mut h, "b.png", &|h| file(h) == at("b.png"));
    slow(&mut h, "liste", &|h| playlist(h) == [at("b.png")]);
    // Un fichier plus récent arrive.
    png("c.png", [0, 0, 255, 255], 100);
    slow(&mut h, "c.png", &|h| file(h) == at("c.png"));
    slow(&mut h, "liste allongée", &|h| playlist(h) == [at("b.png"), at("c.png")]);
    let set = |h: &mut Harness<'static, App>, json: &str| {
        let mut settings = obs_data::Data::from_json(json).unwrap();
        settings.set_string("dir", &dir_s);
        settings.set_int("scan_interval", 100);
        h.state_mut().doc.as_mut().unwrap().edit_source_quiet(img, |s| s.filters[0].settings = settings);
        h.state_mut().refresh();
    };
    // Aucune image JPEG : la source est vidée.
    set(&mut h, r#"{"extension": "jpg"}"#);
    slow(&mut h, "vidée", &|h| file(h).is_empty());
    set(&mut h, &format!(r#"{{"sort_by": {}}}"#, dwm::ALPHA_FIRST));
    slow(&mut h, "a.png", &|h| file(h) == at("a.png"));
    // Raccourcis inscrits sur les sources.
    let names: Vec<String> = h.state().hotkeys.hotkeys().into_iter().map(|i| i.name.to_string()).collect();
    let n = |k: &str| names.iter().filter(|x| *x == k).count();
    assert_eq!((n("dwm_clear"), n("dwm_random"), n("dwm_refresh")), (2, 2, 2));
    assert_eq!((n("dwm_remove_last"), n("dwm_delete_first")), (1, 1));
    let desc =
        h.state().hotkeys.hotkeys().into_iter().find(|i| i.name == "dwm_random").unwrap().description.to_string();
    assert_eq!(desc, "Au hasard");
    let push = |h: &mut Harness<'static, App>, uuid: &str, op: dwm::Op| {
        let filter = h.state().loaded.as_ref().unwrap().source(uuid).unwrap().filters[0].uuid.clone();
        let index = dwm::OPS.iter().position(|o| *o == op).unwrap();
        h.state().hk_queue.lock().unwrap().push(crate::scene_hotkeys::Action::FilterSingle { filter, index });
        h.run_steps(2);
    };
    // « Vider » puis « Au hasard » (intervalle nul : plus de lecture du
    // dossier tant que le filtre reste activé).
    h.state_mut().doc.as_mut().unwrap().edit_source_quiet(img, |s| s.filters[0].settings.set_int("scan_interval", 0));
    h.state_mut().refresh();
    h.run_steps(3);
    push(&mut h, img, dwm::Op::Clear);
    assert_eq!(file(&h), "");
    push(&mut h, img, dwm::Op::Random);
    assert!(["a.png", "b.png", "c.png"].iter().any(|n| file(&h) == at(n)), "{}", file(&h));
    // VLC : retirer le dernier, puis supprimer le premier (effacé du
    // disque).
    push(&mut h, vlc, dwm::Op::RemoveLast);
    assert_eq!(playlist(&h), [at("b.png")]);
    push(&mut h, vlc, dwm::Op::DeleteFirst);
    slow(&mut h, "b.png effacé", &|_| !watch.join("b.png").exists());
    assert!(watch.join("a.png").exists() && watch.join("c.png").exists());
}

/// Recursion Effect dans l'application, sur le GPU : un carré rouge de
/// 20 px sur une image transparente laisse une traînée de carrés décalés
/// de 20 px à chaque image vidéo ; atténuée avec l'alpha ; « Reset
/// Trigger » sur l'activation : file vidée quand le filtre est désactivé,
/// gardée sinon ; paire de raccourcis sur la source.
#[test]
fn recursion_effect_reel() {
    use crate::recursion_effect as re;
    use std::time::Duration;
    let dir = fixture();
    let png = dir.join("carre.png");
    let mut img = image::RgbaImage::new(100, 100);
    for y in 0..20 {
        for x in 0..20 {
            img.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
        }
    }
    img.save(&png).unwrap();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = "00000000-0000-4000-8000-000000000e61";
    let rec = "00000000-0000-4000-8000-000000000e62";
    let b = "00000000-0000-4000-8000-00000000000b";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Carré", "uuid": carre,
        "id": "image_source", "versioned_id": "image_source",
        "settings": {"file": png.to_string_lossy()},
        "filters": [{"name": "Récursion", "uuid": rec, "id": re::ID, "versioned_id": re::ID, "enabled": true,
            "settings": {"offset_x": 20.0, "offset_y": 20.0}}]}));
    json["sources"][1]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Carré", "source_uuid": carre, "id": 1, "visible": true, "locked": false}));
    json["sources"][0]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "B", "source_uuid": b, "id": 3, "visible": true, "locked": false}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let desc = |h: &Harness<'static, App>, n: &str| {
        h.state().hotkeys.hotkeys().into_iter().find(|i| i.name == n).map(|i| i.description.to_string())
    };
    assert_eq!(desc(&h, "RecursionEffect.Enable").as_deref(), Some("Activer Recursion Effect"));
    assert_eq!(desc(&h, "RecursionEffect.Disable").as_deref(), Some("Désactiver Recursion Effect"));
    let video = crate::video::Video::new(None);
    let Some(_) = &video else {
        eprintln!("pas de GPU : passé");
        return;
    };
    h.state_mut().video = video;
    let px = |h: &Harness<'static, App>, x: usize, y: usize| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (y * w as usize + x) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    // Une dizaine d'images vidéo.
    let frames = |h: &mut Harness<'static, App>| {
        for _ in 0..12 {
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(40));
        }
    };
    let set = |h: &mut Harness<'static, App>, json: &str| {
        let settings = obs_data::Data::from_json(json).unwrap();
        h.state_mut().doc.as_mut().unwrap().edit_source_quiet(carre, |s| s.filters[0].settings = settings);
        h.state_mut().refresh();
    };
    let toggle = |h: &mut Harness<'static, App>, on: bool| {
        h.state()
            .hk_queue
            .lock()
            .unwrap()
            .push(crate::scene_hotkeys::Action::FilterToggle { filter: rec.to_owned(), on });
        h.run_steps(2);
    };
    const RED: [u8; 3] = [255, 0, 0];
    const GRIS: [u8; 3] = [209, 209, 209];
    frames(&mut h);
    for k in 0..5 {
        assert_eq!(px(&h, 20 * k + 10, 20 * k + 10), RED, "carré {k}");
    }
    assert_eq!(px(&h, 30, 10), GRIS);
    assert_eq!(px(&h, 10, 30), GRIS);
    // Alpha 0,5 : chaque carré plus pâle que le précédent.
    set(&mut h, r#"{"offset_x": 20.0, "offset_y": 20.0, "alpha": 0.5}"#);
    frames(&mut h);
    let (c0, c1, c2) = (px(&h, 10, 10), px(&h, 30, 30), px(&h, 50, 50));
    assert_eq!(c0, RED);
    assert!(c1[1] > 20 && c1[1] < c2[1] && c2[1] < 209 && c1[0] > c2[0], "{c1:?} {c2:?}");
    // Sans remise à zéro : la traînée revient avec le filtre.
    set(&mut h, r#"{"offset_x": 20.0, "offset_y": 20.0}"#);
    frames(&mut h);
    toggle(&mut h, false);
    assert!(!h.state().loaded.as_ref().unwrap().source(carre).unwrap().filters[0].enabled);
    assert_eq!(px(&h, 50, 50), GRIS, "filtre désactivé");
    toggle(&mut h, true);
    assert_eq!(px(&h, 50, 50), RED, "traînée gardée");
    // Remise à zéro sur l'activation : la cible seule au retour.
    set(&mut h, r#"{"offset_x": 20.0, "offset_y": 20.0, "reset_trigger": 5}"#);
    frames(&mut h);
    toggle(&mut h, false);
    h.state()
        .hk_queue
        .lock()
        .unwrap()
        .push(crate::scene_hotkeys::Action::FilterToggle { filter: rec.to_owned(), on: true });
    h.run_steps(1);
    assert_eq!(px(&h, 10, 10), RED);
    assert_eq!(px(&h, 90, 90), GRIS, "file vidée");
    frames(&mut h);
    assert_eq!(px(&h, 90, 90), RED, "traînée refaite");
}

/// Time Warp Scan dans l'application, sur le GPU : la ligne descend sur un
/// carré rouge qui passe au vert pendant le balayage ; au-dessus de la
/// ligne, ce qu'elle a vu reste figé (rouge puis vert), la ligne a sa
/// couleur, sous elle la cible vivante ; à la fin, l'image reste figée ;
/// paire de raccourcis « tws.Enable » / « tws.Disable » sur la source.
#[test]
fn time_warp_scan_reel() {
    use crate::time_warp_scan as tw;
    use std::time::{Duration, Instant};
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = "00000000-0000-4000-8000-000000000e51";
    let scan = "00000000-0000-4000-8000-000000000e52";
    let b = "00000000-0000-4000-8000-00000000000b";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Carré", "uuid": carre,
        "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100},
        "filters": [{"name": "Balayage", "uuid": scan, "id": tw::ID, "versioned_id": tw::ID, "enabled": true,
            "settings": {"scan_duration": 1000}}]}));
    json["sources"][1]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Carré", "source_uuid": carre, "id": 1, "visible": true, "locked": false}));
    json["sources"][0]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "B", "source_uuid": b, "id": 3, "visible": true, "locked": false}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let desc = |h: &Harness<'static, App>, n: &str| {
        h.state().hotkeys.hotkeys().into_iter().find(|i| i.name == n).map(|i| i.description.to_string())
    };
    assert_eq!(desc(&h, "tws.Enable").as_deref(), Some("Activer Time Warp Scan"));
    assert_eq!(desc(&h, "tws.Disable").as_deref(), Some("Désactiver Time Warp Scan"));
    let video = crate::video::Video::new(None);
    let Some(_) = &video else {
        eprintln!("pas de GPU : passé");
        return;
    };
    h.state_mut().video = video;
    let column = |h: &Harness<'static, App>| -> Vec<[u8; 3]> {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        (0..100)
            .map(|y| {
                let i = (y * w as usize + 50) * 4;
                [img[i], img[i + 1], img[i + 2]]
            })
            .collect()
    };
    let near = |p: [u8; 3], c: [u8; 3]| p.iter().zip(c).all(|(a, b)| a.abs_diff(b) <= 2);
    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const LINE: [u8; 3] = [0x55, 255, 255];
    let run_until = |h: &mut Harness<'static, App>, start: Instant, ms: u64| {
        while start.elapsed() < Duration::from_millis(ms) {
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let start = Instant::now();
    run_until(&mut h, start, 350);
    h.state_mut().doc.as_mut().unwrap().edit_source_quiet(carre, |s| s.settings.set_int("color", 0xFF00_FF00));
    h.state_mut().refresh();
    run_until(&mut h, start, 650);
    // Pendant le balayage : rouge figé en haut, la ligne, le vert vivant
    // sous elle (la cible est lue deux fois en bilinéaire à un décalage
    // fractionnaire, comme dans le module : la dernière rangée et la
    // rangée du changement de couleur sont mêlées).
    let col = column(&h);
    let line = col.iter().position(|p| near(*p, LINE)).unwrap_or_else(|| panic!("pas de ligne : {col:?}"));
    assert!(near(col[1], RED), "{:?}", col[1]);
    assert!(line > 20 && line < 97, "ligne à {line}");
    assert!(col[line + 3..99].iter().all(|p| near(*p, GREEN)), "sous la ligne : {:?}", &col[line..]);
    let first_green = col.iter().position(|p| near(*p, GREEN)).unwrap();
    assert!(first_green > 5 && first_green <= line, "{first_green} {line}");
    assert!(col[..first_green - 1].iter().all(|p| near(*p, RED)), "{:?}", &col[..first_green]);
    // Fin du balayage : l'image ne change plus, même quand la cible change.
    run_until(&mut h, start, 1500);
    let done = column(&h);
    assert!(near(done[1], RED) && near(done[first_green + 1], GREEN), "{done:?}");
    h.state_mut().doc.as_mut().unwrap().edit_source_quiet(carre, |s| s.settings.set_int("color", 0xFFFF_0000));
    h.state_mut().refresh();
    h.run_steps(3);
    assert_eq!(column(&h), done, "figé après le balayage");
    // « Désactiver » par la paire : la cible (bleue) revient.
    h.state()
        .hk_queue
        .lock()
        .unwrap()
        .push(crate::scene_hotkeys::Action::FilterToggle { filter: scan.to_owned(), on: false });
    h.run_steps(3);
    assert!(!h.state().loaded.as_ref().unwrap().source(carre).unwrap().filters[0].enabled);
    assert!(column(&h).iter().all(|p| near(*p, [0, 0, 255])), "{:?}", column(&h));
}

/// Composite Blur dans l'application : la scène B (un carré rouge) floutée
/// sur le GPU au-dessus du fond gris de A par chaque algorithme (bord du
/// carré mêlé, loin du bord intact), masque de rognage qui rend la cible au
/// bord, origine posée au milieu de la cible, paire de raccourcis sur la
/// scène (filtre désactivé, descriptions suivant le nom).
#[test]
fn composite_blur_reel() {
    use crate::composite_blur as cb;
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = "00000000-0000-4000-8000-000000000e01";
    let flou = "00000000-0000-4000-8000-000000000e02";
    let b = "00000000-0000-4000-8000-00000000000b";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Carré", "uuid": carre,
        "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100}}));
    json["sources"][1]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Carré", "source_uuid": carre, "id": 1, "visible": true, "locked": false}));
    json["sources"][0]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "B", "source_uuid": b, "id": 3, "visible": true, "locked": false}));
    json["sources"][1]["filters"] = serde_json::json!([{"name": "Flou", "uuid": flou, "id": cb::ID,
        "versioned_id": cb::ID, "enabled": true,
        "settings": {"blur_algorithm": 1, "blur_type": 1, "radius": 10.0}}]);
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let video = crate::video::Video::new(None);
    let gpu = video.is_some();
    h.state_mut().video = video;
    h.run_steps(3);
    let px = |h: &Harness<'static, App>, x: usize, y: usize| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (y * w as usize + x) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    let set = |h: &mut Harness<'static, App>, json: &str| {
        let settings = obs_data::Data::from_json(json).unwrap();
        h.state_mut().doc.as_mut().unwrap().edit_source_quiet(b, |s| {
            s.filters[0].settings = settings;
        });
        h.state_mut().refresh();
        h.run_steps(3);
    };
    const GRIS: [u8; 3] = [209, 209, 209];
    // Bord du carré mêlé au fond ; centre rouge ; loin du bord, le fond.
    // Le module floute des couleurs en alpha droit (bord assombri, comme
    // dans OBS) : à x = 100, alpha 0,46 → (174, 156, 156) sur le gris.
    let blurred = |p: [u8; 3]| p[0] > p[1] + 5 && (40..200).contains(&p[1]) && p[1] == p[2];
    let red = |p: [u8; 3]| p[0] >= 250 && p[1] <= 6;
    // Origine et centre posés au milieu de la cible (`video_tick`).
    let origin = |h: &Harness<'static, App>| {
        let l = h.state().loaded.as_ref().unwrap();
        let f = &l.source(b).unwrap().filters[0];
        (f.settings.get_double("pixelate_origin_x"), f.settings.get_double("center_y"))
    };
    assert_eq!(origin(&h), (960.0, 540.0));
    if gpu {
        assert!(red(px(&h, 50, 50)), "{:?}", px(&h, 50, 50));
        assert!(blurred(px(&h, 100, 50)), "gaussien {:?}", px(&h, 100, 50));
        assert_eq!(px(&h, 140, 50), GRIS);
    }
    // Boîte, Dual Kawase : bord mêlé aussi.
    for (name, s) in [
        ("boîte", r#"{"blur_algorithm": 2, "blur_type": 1, "radius": 10.0, "passes": 2}"#),
        ("kawase", r#"{"blur_algorithm": 3, "kawase_passes": 10.0}"#),
        ("tilt-shift", r#"{"blur_algorithm": 2, "blur_type": 5, "radius": 10.0, "tilt_shift_width": 0.1}"#),
    ] {
        set(&mut h, s);
        if gpu {
            assert!(red(px(&h, 50, 50)), "{name} {:?}", px(&h, 50, 50));
            assert!(blurred(px(&h, 100, 50)), "{name} {:?}", px(&h, 100, 50));
        }
    }
    // Pixellisation en carrés de 40 depuis le milieu (960, 540) : avec le
    // `mod` du module, la case de x 120 à 160 lit le centre x = 100 (le
    // bord), d'un bout à l'autre.
    set(&mut h, r#"{"blur_algorithm": 4, "radius": 40.0, "pixelate_origin_x": 960.0, "pixelate_origin_y": 540.0}"#);
    if gpu {
        let (l, r) = (px(&h, 125, 40), px(&h, 155, 40));
        assert_eq!(l, r);
        assert!(blurred(l), "pixellisation {l:?}");
    }
    // Temporel : l'image tenue rejoint la cible.
    set(&mut h, r#"{"blur_algorithm": 5}"#);
    h.run_steps(4);
    if gpu {
        assert!(red(px(&h, 50, 50)), "temporel {:?}", px(&h, 50, 50));
    }
    // Masque de rognage (20 % de chaque côté) : au bord, la cible nette.
    set(&mut h, r#"{"blur_algorithm": 1, "blur_type": 1, "radius": 10.0, "effect_mask": 1}"#);
    if gpu {
        assert_eq!(px(&h, 100, 50), GRIS);
        assert!(red(px(&h, 99, 50)));
    }
    set(&mut h, r#"{"blur_algorithm": 1, "blur_type": 1, "radius": 10.0}"#);
    // La paire de raccourcis vit sur la scène B.
    let desc = |h: &Harness<'static, App>, n: &str| {
        h.state().hotkeys.hotkeys().into_iter().find(|i| i.name == n).map(|i| i.description.to_string())
    };
    assert_eq!(desc(&h, "CompositeBlur.Enable").as_deref(), Some("Activer Flou"));
    assert_eq!(desc(&h, "CompositeBlur.Disable").as_deref(), Some("Désactiver Flou"));
    h.state()
        .hk_queue
        .lock()
        .unwrap()
        .push(crate::scene_hotkeys::Action::CompositeBlur { filter: flou.to_owned(), on: false });
    h.run_steps(3);
    assert!(!h.state().loaded.as_ref().unwrap().source(b).unwrap().filters[0].enabled);
    if gpu {
        assert_eq!(px(&h, 100, 50), GRIS);
    }
    // Renommé : descriptions reprises.
    h.state_mut().doc.as_mut().unwrap().edit_source_quiet(b, |s| s.filters[0].name = "Doux".into());
    h.state_mut().refresh();
    h.run_steps(2);
    assert_eq!(desc(&h, "CompositeBlur.Enable").as_deref(), Some("Activer Doux"));
}

/// Stroke Glow Shadow dans l'application, au pixel sur le GPU : contour
/// extérieur, décalé, intérieur, en lignes ; ombre ; lueur extérieure et
/// intérieure ; marge qui agrandit la source ; remplissage par une source
/// affichée nulle part ; source « Contour » autour d'une autre, avec et sans
/// l'intérieur ; propriétés affichées.
#[test]
fn stroke_glow_shadow_reel() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = "00000000-0000-4000-8000-000000000f01";
    let vert = "00000000-0000-4000-8000-000000000f02";
    let trait_ = "00000000-0000-4000-8000-000000000f03";
    let b = "00000000-0000-4000-8000-00000000000b";
    let color = |name: &str, uuid: &str, c: u32| {
        serde_json::json!({"name": name, "uuid": uuid, "id": "color_source", "versioned_id": "color_source_v3",
            "settings": {"color": c, "width": 100, "height": 100}})
    };
    json["sources"].as_array_mut().unwrap().extend([
        color("Carré", carre, 0xFF00_00FF),
        color("Vert", vert, 0xFF00_FF00),
        serde_json::json!({"name": "Trait", "uuid": trait_, "id": "obs_stroke_source",
            "versioned_id": "obs_stroke_source", "settings": {}}),
    ]);
    json["sources"][1]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!({"name": "Carré",
        "source_uuid": carre, "id": 1, "visible": true, "locked": false, "pos": {"x": 200.0, "y": 200.0}}));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().extend([
        serde_json::json!({"name": "B", "source_uuid": b, "id": 3, "visible": true, "locked": false}),
        serde_json::json!({"name": "Trait", "source_uuid": trait_, "id": 4, "visible": true, "locked": false,
            "pos": {"x": 600.0, "y": 200.0}}),
    ]);
    json["sources"][1]["filters"] = serde_json::json!([{"name": "Effet", "uuid":
        "00000000-0000-4000-8000-000000000f04", "id": "obs_stroke_filter",
        "versioned_id": "obs_stroke_filter", "enabled": true, "settings": {}}]);
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(3);
    let px = |h: &Harness<'static, App>, x: usize, y: usize| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (y * w as usize + x) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    let near = |p: [u8; 3], q: [u8; 3]| p.iter().zip(q).all(|(a, b)| a.abs_diff(b) <= 3);
    // Filtre de la scène B : type et réglages.
    let filter = |h: &mut Harness<'static, App>, id: &str, json: &str| {
        let settings = obs_data::Data::from_json(json).unwrap();
        h.state_mut().doc.as_mut().unwrap().edit_source_quiet(b, |s| {
            s.filters[0].id = id.to_owned();
            s.filters[0].versioned_id = id.to_owned();
            s.filters[0].settings = settings;
        });
        h.state_mut().refresh();
        h.run_steps(3);
    };
    let check = |h: &Harness<'static, App>, what: &str, list: &[(usize, usize, [u8; 3])]| {
        for &(x, y, q) in list {
            assert!(near(px(h, x, y), q), "{what} ({x}, {y}) : {:?} au lieu de {q:?}", px(h, x, y));
        }
    };
    const GRIS: [u8; 3] = [209, 209, 209];
    const ROUGE: [u8; 3] = [255, 0, 0];
    const BLEU: [u8; 3] = [0, 0, 255];
    const VERT: [u8; 3] = [0, 255, 0];
    let blue = 0xFFFF_0000u32;
    // Trait extérieur de 10 : la distance part du dernier pixel du carré
    // (299), les coins sont ronds.
    let s = format!(r#"{{"stroke_size": 10.0, "stroke_fill_color": {blue}}}"#);
    filter(&mut h, "obs_stroke_filter", &s);
    check(&h, "trait", &[(250, 250, ROUGE), (299, 250, ROUGE), (300, 250, BLEU), (307, 250, BLEU), (192, 250, BLEU)]);
    check(&h, "trait", &[(250, 192, BLEU), (250, 307, BLEU), (304, 304, BLEU), (308, 308, GRIS), (311, 250, GRIS)]);
    // Décalé de 5 : le fond entre le carré et le trait.
    let s = format!(r#"{{"stroke_size": 5.0, "stroke_offset": 5.0, "stroke_fill_color": {blue}}}"#);
    filter(&mut h, "obs_stroke_filter", &s);
    check(&h, "décalé", &[(299, 250, ROUGE), (302, 250, GRIS), (307, 250, BLEU), (312, 250, GRIS)]);
    // Intérieur.
    let s = format!(r#"{{"stroke_position": 2, "stroke_size": 10.0, "stroke_fill_color": {blue}}}"#);
    filter(&mut h, "obs_stroke_filter", &s);
    check(
        &h,
        "intérieur",
        &[(250, 250, ROUGE), (295, 250, BLEU), (204, 250, BLEU), (287, 250, ROUGE), (302, 250, GRIS)],
    );
    // Lignes de 4 espacées de 6.
    let s =
        format!(r#"{{"stroke_position": 3, "stroke_size": 4.0, "contour_spacing": 6.0, "stroke_fill_color": {blue}}}"#);
    filter(&mut h, "obs_stroke_filter", &s);
    check(&h, "lignes", &[(250, 250, ROUGE), (301, 250, BLEU), (306, 250, GRIS), (311, 250, BLEU), (316, 250, GRIS)]);
    // Remplissage par une source affichée nulle part.
    filter(
        &mut h,
        "obs_stroke_filter",
        r#"{"stroke_size": 10.0, "stroke_fill_type": 2, "stroke_fill_source": "Vert"}"#,
    );
    check(&h, "source", &[(250, 250, ROUGE), (305, 250, VERT), (315, 250, GRIS)]);
    // Remplissage introuvable : rien autour.
    filter(
        &mut h,
        "obs_stroke_filter",
        r#"{"stroke_size": 10.0, "stroke_fill_type": 2, "stroke_fill_source": "Rien"}"#,
    );
    check(&h, "introuvable", &[(250, 250, ROUGE), (305, 250, GRIS)]);
    // Ombre de 20 vers la droite.
    filter(
        &mut h,
        "obs_shadow_filter",
        r#"{"glow_size": 1.0, "glow_offset_angle": 0.0, "glow_offset_distance": 20.0}"#,
    );
    check(&h, "ombre", &[(250, 250, ROUGE), (310, 250, [17; 3]), (190, 250, GRIS), (325, 250, GRIS)]);
    // Lueur verte : elle faiblit en s'éloignant.
    let green = 0xFF00_FF00u32;
    for blur in [1, 2] {
        let s = format!(r#"{{"blur_type": {blur}, "glow_size": 12.0, "glow_fill_color": {green}}}"#);
        filter(&mut h, "obs_glow_filter", &s);
        check(&h, "lueur", &[(250, 250, ROUGE), (360, 250, GRIS)]);
        let (a, b) = (px(&h, 301, 250), px(&h, 306, 250));
        assert!(a[0] < b[0] && b[0] < 209 && a[1] > 209 && a[0] == a[2], "flou {blur} : {a:?} {b:?}");
    }
    // Lueur intérieure : le bord s'éclaire, le milieu et le fond restent.
    let s = format!(r#"{{"blur_type": 1, "glow_position": 2, "glow_size": 12.0, "glow_fill_color": {green}}}"#);
    filter(&mut h, "obs_glow_filter", &s);
    check(&h, "lueur intérieure", &[(250, 250, ROUGE), (305, 250, GRIS)]);
    let p = px(&h, 298, 250);
    assert!(p[1] > 60 && p[0] < 250, "{p:?}");
    // Source « Contour » : marge de 10, autour du carré de 100.
    let source = |h: &mut Harness<'static, App>, fill: bool| {
        h.state_mut().doc.as_mut().unwrap().edit_source_quiet(trait_, |s| {
            s.settings = obs_data::Data::from_json(&format!(
                r#"{{"stroke_source": "Carré", "stroke_size": 8.0, "stroke_padding": 2, "padding_amount": 10,
                    "fill": {fill}, "stroke_fill_color": {blue}}}"#
            ))
            .unwrap();
        });
        h.state_mut().refresh();
        h.run_steps(3);
    };
    source(&mut h, true);
    assert_eq!(h.state().video.as_ref().unwrap().sizes().get(trait_), Some(&(120, 120)));
    check(&h, "source", &[(605, 260, BLEU), (660, 260, BLEU), (600, 260, GRIS), (715, 260, BLEU)]);
    source(&mut h, false);
    check(&h, "sans l'intérieur", &[(605, 260, BLEU), (660, 260, GRIS)]);
    // Marge automatique d'un filtre : la source grandit.
    h.state_mut().doc.as_mut().unwrap().edit_source_quiet(carre, |s| {
        let mut f = s.clone();
        f.id = "obs_stroke_filter".into();
        f.versioned_id = "obs_stroke_filter".into();
        f.uuid = "00000000-0000-4000-8000-000000000f05".into();
        f.settings = obs_data::Data::from_json(r#"{"stroke_padding": 1, "stroke_size": 10.0}"#).unwrap();
        s.filters.push(f);
    });
    h.state_mut().refresh();
    h.run_steps(3);
    assert_eq!(h.state().video.as_ref().unwrap().sizes().get(carre), Some(&(120, 120)));
    // Propriétés de la source.
    h.state_mut().open_properties(trait_);
    h.run_steps(4);
    for label in ["Position", "Épaisseur du trait", "Remplissage", "Taille de la marge"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "{label}");
    }
}

/// « Source Clone » dans l'application : la cible (hors de toute scène)
/// est dessinée à l'écran et suit ses changements, réduite par le tampon
/// vidéo, suivie après un renommage ; elle est montrée avec le clone et
/// active seulement avec « Clone actif » ; « Scène actuelle » suit le
/// programme ; le son d'une source reprise passe par la tranche du clone ;
/// propriétés affichées.
#[test]
fn source_clone_reel() {
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = "00000000-0000-4000-8000-000000000c01";
    let son = "00000000-0000-4000-8000-000000000c02";
    let clone = "00000000-0000-4000-8000-000000000c03";
    json["sources"].as_array_mut().unwrap().extend([
        serde_json::json!({"name": "Carré", "uuid": carre, "id": "color_source", "versioned_id": "color_source_v3",
            "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100}}),
        serde_json::json!({"name": "Son", "uuid": son, "id": "ffmpeg_source", "versioned_id": "ffmpeg_source",
            "settings": {}}),
        serde_json::json!({"name": "Clone", "uuid": clone, "id": "source-clone", "versioned_id": "source-clone",
            "settings": {"clone": "Carré"}}),
    ]);
    let items = json["sources"][0]["settings"]["items"].as_array_mut().unwrap();
    items.push(serde_json::json!({"name": "Son", "source_uuid": son, "id": 5, "visible": true, "locked": false}));
    items.push(serde_json::json!({"name": "Clone", "source_uuid": clone, "id": 6, "visible": true, "locked": false}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(3);
    let px = |h: &Harness<'static, App>, x: usize, y: usize| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (y * w as usize + x) * 4;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    let set = |h: &mut Harness<'static, App>, uuid: &str, f_: &dyn Fn(&mut obs_data::Data)| {
        let app = h.state_mut();
        app.doc.as_mut().unwrap().edit_source_quiet(uuid, |s| f_(&mut s.settings));
        app.refresh();
        h.run_steps(3);
    };
    let target = |h: &Harness<'static, App>| h.state().video.as_ref().unwrap().clone_targets().remove(clone);
    let size = |h: &Harness<'static, App>| h.state().video.as_ref().unwrap().sizes().get(clone).copied();
    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    assert_eq!(px(&h, 50, 50), RED);
    assert_eq!(target(&h), Some((carre.to_owned(), false)));
    assert_eq!(size(&h), Some((100, 100)));
    // Montrée avec le clone ; active seulement avec « Clone actif ».
    let (active, showing) = h.state().active_sets();
    assert!(showing.iter().any(|u| u == carre) && !active.iter().any(|u| u == carre));
    set(&mut h, clone, &|s| s.set_bool("active_clone", true));
    assert!(h.state().active_sets().0.iter().any(|u| u == carre));
    // La cible change : le clone suit.
    set(&mut h, carre, &|s| s.set_int("color", 0xFF00_FF00));
    assert_eq!(px(&h, 50, 50), GREEN);
    // Tampon « Moitié » : 50 × 50.
    set(&mut h, clone, &|s| s.set_int("buffer_frame", 2));
    assert_eq!(size(&h), Some((50, 50)));
    assert_eq!(px(&h, 25, 25), GREEN);
    assert_ne!(px(&h, 75, 75), GREEN);
    // Renommage de la cible : le réglage suit.
    h.state_mut().doc.as_mut().unwrap().rename(carre, "Carré vert").unwrap();
    h.state_mut().refresh();
    h.run_steps(3);
    let l = h.state().loaded.as_ref().unwrap();
    assert_eq!(l.source(clone).unwrap().settings.get_string("clone"), "Carré vert");
    assert_eq!(target(&h).map(|t| t.0), Some(carre.to_owned()));
    // Scène actuelle : la scène au programme, à sa taille.
    set(&mut h, clone, &|s| {
        s.set_int("clone_type", crate::source_clone::CLONE_CURRENT_SCENE);
        s.set_int("buffer_frame", 0);
    });
    let (scene, base) = {
        let l = h.state().loaded.as_ref().unwrap();
        (l.scene(&h.state().program).unwrap().0.uuid.clone(), (l.base.width, l.base.height))
    };
    assert_eq!(target(&h).map(|t| t.0), Some(scene));
    assert_eq!(size(&h), Some(base));
    // Son : la tranche du clone reprend celui de « Son ».
    set(&mut h, clone, &|s| {
        s.set_int("clone_type", crate::source_clone::CLONE_SOURCE);
        s.set_string("clone", "Son");
        s.set_bool("audio", true);
    });
    let strip = h.state().strips.iter().find(|s| s.uuid == clone).map(|s| s.clone_target().map(str::to_owned));
    assert_eq!(strip, Some(Some(son.to_owned())), "tranche du clone");
    let a = vec![0.5f32; 480];
    crate::audio::feed(son).unwrap().push(vec![a.clone(), a], 48000);
    let peak = crate::audio::latest_levels(clone).unwrap().peak[0];
    assert!((peak - obs_audio::mul_to_db(0.5)).abs() < 0.05, "{peak}");
    // Sans « Audio » : plus de tranche.
    set(&mut h, clone, &|s| s.set_bool("audio", false));
    assert!(!h.state().strips.iter().any(|s| s.uuid == clone));
    // Propriétés du module.
    h.state_mut().open_properties(clone);
    h.run_steps(4);
    for label in ["Type de clone", "Canevas", "Tampon vidéo", "Clone actif", "Source Clone"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "{label}");
    }
}

/// Filtre « Freeze » dans le rendu : activé par son raccourci, il fige
/// l'image du moment (la source peut changer derrière) ; avec un masque,
/// seule la bande gauche reste figée ; désactivé seul au bout de sa durée
/// maximale ; délai avant le gel ; capture d'écran du filtre.
#[test]
fn filtre_freeze_reel() {
    use crate::scene_hotkeys::{Action, FreezeOp};
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let uuid = "00000000-0000-4000-8000-000000000e01";
    let f = "00000000-0000-4000-8000-000000000e02";
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Carré", "uuid": uuid, "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100},
        "filters": [{"name": "Gel", "uuid": f, "id": "freeze_filter", "versioned_id": "freeze_filter",
            "enabled": false, "settings": {}}]
    }));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Carré", "source_uuid": uuid, "id": 4, "visible": true, "locked": false}
    ));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(3);
    let px = |h: &Harness<'static, App>, x: usize, y: usize| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (y * w as usize + x) * 4;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    let set = |h: &mut Harness<'static, App>, f_: &dyn Fn(&mut obs_scene::Source)| {
        let app = h.state_mut();
        app.doc.as_mut().unwrap().edit_source_quiet(uuid, f_);
        app.refresh();
    };
    let color = |h: &mut Harness<'static, App>, c: u32| {
        set(h, &|s| s.settings.set_int("color", i64::from(c)));
        h.run_steps(2);
    };
    let enabled = |h: &Harness<'static, App>| {
        let l = h.state().loaded.as_ref().unwrap();
        l.source(uuid).unwrap().filters[0].enabled
    };
    let key = |h: &mut Harness<'static, App>, op: FreezeOp| {
        h.state().hk_queue.lock().unwrap().push(Action::Freeze { filter: f.to_owned(), op });
        h.run_steps(3);
    };
    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    assert_eq!(px(&h, 50, 50), RED);
    // Raccourcis inscrits sur la source.
    let names: Vec<String> = h.state().hotkeys.hotkeys().iter().map(|i| i.name.to_string()).collect();
    for n in ["Freeze.Enable", "Freeze.Disable", "Freeze.Screenshot"] {
        assert!(names.iter().any(|x| x == n), "{n} : {names:?}");
    }
    key(&mut h, FreezeOp::Enable);
    assert!(enabled(&h));
    color(&mut h, 0xFF00_FF00);
    assert_eq!(px(&h, 50, 50), RED, "image figée");
    // « Désactiver » : de nouveau la source.
    key(&mut h, FreezeOp::Disable);
    assert!(!enabled(&h));
    assert_eq!(px(&h, 50, 50), GREEN);
    // Masque à gauche (30 %) : la bande gauche figée, le reste vivant.
    set(&mut h, &|s| {
        s.filters[0].settings.set_bool("mask", true);
        s.filters[0].settings.set_double("mask_left", 30.0);
    });
    key(&mut h, FreezeOp::Enable);
    color(&mut h, 0xFFFF_0000);
    assert_eq!((px(&h, 10, 50), px(&h, 80, 50)), (GREEN, BLUE), "masque");
    // Capture d'écran du filtre (sans profil ici, rien n'est écrit) : la
    // source rendue jusqu'à lui.
    key(&mut h, FreezeOp::Screenshot);
    let st = h.state_mut();
    let (Ok(l), Some(v)) = (&st.loaded, st.video.as_mut()) else { panic!("rendu") };
    let (w, hh, img) = v.source_rgba(l, f).unwrap();
    assert_eq!((w, hh), (100, 100));
    let at = |x: usize, y: usize| img[(y * 100 + x) * 4..(y * 100 + x) * 4 + 4].to_vec();
    assert_eq!((at(10, 50), at(80, 50)), (GREEN.to_vec(), BLUE.to_vec()));
    // Durée maximale : désactivé seul (compte repris à zéro).
    key(&mut h, FreezeOp::Disable);
    set(&mut h, &|s| {
        s.filters[0].settings.set_int("duration", 100);
        s.filters[0].enabled = true;
    });
    h.state_mut().freeze_tick(0.05);
    assert!(enabled(&h));
    h.state_mut().freeze_tick(0.06);
    assert!(!enabled(&h), "durée maximale dépassée");
    // Délai avant le gel.
    set(&mut h, &|s| {
        s.filters[0].settings.set_int("start_delay", 500);
        s.filters[0].settings.set_int("duration", 0);
    });
    h.state_mut().freeze_tick(0.0);
    key(&mut h, FreezeOp::Enable);
    assert!(!enabled(&h));
    assert_eq!(h.state().freeze_state(f).map(|s| s.1), Some(crate::freeze_filter::ACTION_ENABLE));
    h.state_mut().freeze_tick(0.6);
    assert!(enabled(&h), "gel après le délai");
    // Fenêtre des filtres : propriétés du module.
    h.state_mut().open_filters(uuid);
    h.run_steps(4);
    for label in ["Durée maximale", "Intervalle de rafraîchissement", "Masque", "Activation"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "{label}");
    }
}

/// Première ouverture sur un ordinateur neuf : toutes les pages, une vraie
/// connexion à un site d'essai, les scènes, les réglages, puis la visite.
/// `OBS_RS_TEST_SHOT` : dossier des captures.
#[test]
fn accueil_de_la_premiere_ouverture() {
    use crate::account::State;
    use crate::accueil::Step;
    if crate::outputs::bin_dir().is_none() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("obs-rs-accueil-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let pc = crate::first_run::Machine { screen: (1920, 1080), desktop_audio: false, input_audio: false };
    assert!(crate::first_run::prepare(&dir, || pc).unwrap());
    let mut h = harness_dt(&dir, 0.05);
    let ms = std::time::Duration::from_millis;
    let shot = |h: &mut Harness<'static, App>, name: &str| {
        if let Some(d) = std::env::var_os("OBS_RS_TEST_SHOT") {
            std::thread::sleep(ms(400));
            h.run_steps(3);
            let p = std::path::Path::new(&d).join(format!("{name}.png"));
            h.render().expect("rendu wgpu").save(p).unwrap();
        }
    };
    let click = |h: &mut Harness<'static, App>, label: &str| {
        h.get_by_label(label).click();
        h.run_steps(3);
    };
    let step = |h: &Harness<'static, App>| h.state().accueil.as_ref().map(|a| a.step);
    h.state_mut().autoconfig_durations = (ms(300), ms(300), ms(300));
    let settings = h.state().alerts_ui.settings.clone();
    h.state_mut().alerts_ui.server = Some(crate::overlay::Server::start(0, settings).unwrap());
    h.state_mut().open_accueil(None);
    h.run_steps(3);
    // Rien du logiciel derrière : ni menus ni blocs.
    assert!(h.query_by_label("Que voulez-vous faire ?").is_some());
    assert!(h.query_by_label("Outils").is_none());
    shot(&mut h, "1-bienvenue");
    click(&mut h, "Enregistrer des vidéos");
    assert!(h.query_by_label("Plateforme").is_none(), "pas de diffusion : pas de plateforme");
    click(&mut h, "Diffuser en direct");
    click(&mut h, "Continuer");
    assert_eq!(step(&h), Some(Step::Account));

    // Connexion : sans adresse du site, les boutons ne font rien.
    click(&mut h, "Continuer avec Twitch");
    assert_eq!(h.state().account.state, State::SignedOut);
    let site = crate::account::tests::FakeSite::start();
    h.state_mut().account.site_edit = site.url.clone();
    h.run_steps(2);
    shot(&mut h, "2-connexion");
    click(&mut h, "Continuer avec Twitch");
    let start = std::time::Instant::now();
    let url = loop {
        assert!(start.elapsed() < ms(10_000), "{:?}", h.state().account.state);
        h.run_steps(2);
        if let State::Browser { url } = &h.state().account.state {
            break url.clone();
        }
        std::thread::sleep(ms(20));
    };
    h.run_steps(2);
    shot(&mut h, "2-connexion-attente");
    crate::account::tests::browser(&url, |state, want| format!("code=bon-{want}&state={state}"));
    while h.state().account.profile().is_none() {
        assert!(start.elapsed() < ms(20_000), "{:?}", h.state().account.state);
        h.run_steps(2);
        std::thread::sleep(ms(20));
    }
    h.run_steps(2);
    assert!(h.query_by_label("Kisiloff").is_some());
    shot(&mut h, "2-connexion-faite");
    click(&mut h, "Continuer");
    assert_eq!(step(&h), Some(Step::Stream));

    // Plateforme : Kick demande une adresse, Twitch seulement une clé.
    click(&mut h, "Kick");
    assert!(h.query_by_role_and_label(egui::Role::TextInput, "Adresse du serveur").is_some());
    click(&mut h, "Continuer");
    assert_eq!(step(&h), Some(Step::Stream), "rien n'est rempli");
    click(&mut h, "Twitch");
    assert!(h.query_by_role_and_label(egui::Role::TextInput, "Adresse du serveur").is_none());
    h.get_by_role_and_label(egui::Role::PasswordInput, "Clé de stream").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::Role::PasswordInput, "Clé de stream").type_text(" cle-essai ");
    h.run_steps(2);
    shot(&mut h, "3-plateforme");
    click(&mut h, "Continuer");
    assert_eq!(step(&h), Some(Step::Devices));
    let prof = h.state().profile_ini().unwrap().parent().unwrap().to_owned();
    let s = obs_data::Data::from_json_file(prof.join("service.json")).unwrap();
    assert_eq!(s.get_string("type"), "rtmp_common");
    let set = s.get_obj("settings").unwrap();
    assert_eq!((set.get_string("service"), set.get_string("key")), ("Twitch", "cle-essai"));

    // Micro et caméra (périphériques d'essai : rien ne s'ouvre).
    let start = std::time::Instant::now();
    while h.query_by_role_and_label(egui::Role::ComboBox, "Micro").is_none() {
        assert!(start.elapsed() < ms(10_000));
        h.run_steps(2);
        std::thread::sleep(ms(20));
    }
    for (list, value) in [("Micro", "Micro d'essai"), ("Caméra", "Caméra d'essai")] {
        h.get_by_role_and_label(egui::Role::ComboBox, list).click();
        h.run_steps(3);
        click(&mut h, value);
    }
    {
        let l = h.state().loaded.as_ref().unwrap();
        let mic = l.globals.iter().find(|(k, _)| k == "AuxAudioDevice1").expect("micro");
        assert_eq!(mic.1.settings.get_string("device_id"), "essai-micro");
        let cam = l.sources.iter().find(|s| s.id == "dshow_input").expect("caméra");
        assert_eq!(cam.settings.get_string("video_device_id"), "Caméra d'essai:essai");
    }
    shot(&mut h, "4-micro-camera");
    click(&mut h, "Continuer");
    assert_eq!(step(&h), Some(Step::Scenes));

    // Scènes : « Sobre » est proposé.
    shot(&mut h, "5-scenes");
    click(&mut h, "Continuer");
    assert_eq!(step(&h), Some(Step::Optimize));
    {
        let l = h.state().loaded.as_ref().unwrap();
        assert_eq!(l.order, ["Démarrage (Sobre)", "En direct (Sobre)", "Pause (Sobre)", "Fin (Sobre)"]);
        assert_eq!(h.state().scene, "En direct (Sobre)");
        let (_, live) = l.scenes.iter().find(|(s, _)| s.name == "En direct (Sobre)").unwrap();
        let names: Vec<&str> = live.items.iter().take(3).map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["Jeu", "Caméra", "Habillage (Sobre)"]);
        let cam = &live.items[1];
        let canvas = live.canvas(l.base);
        let pos = obs_scene::item::pos_to_absolute(cam.pos, canvas, true);
        assert_eq!((pos.x, pos.y), (40.0, 690.0));
        let b = cam.absolute_bounds(canvas);
        assert_eq!((b.x.round(), b.y.round()), (560.0, 315.0));
        assert!(cam.crop_to_bounds);
    }

    // Optimisation : sans l'essai de connexion (rien ne part vers Twitch).
    h.state_mut().autoconfig.as_mut().unwrap().st.bandwidth = false;
    h.run_steps(2);
    shot(&mut h, "6-optimisation");
    click(&mut h, "Lancer l'analyse");
    let start = std::time::Instant::now();
    while h.query_by_label("Appliquer et continuer").is_none() {
        assert!(start.elapsed() < ms(60_000), "essais trop longs");
        assert!(h.query_by_label("Recommencer").is_none(), "essais ratés");
        h.run_steps(2);
        std::thread::sleep(ms(40));
    }
    shot(&mut h, "6-optimisation-faite");
    click(&mut h, "Appliquer et continuer");
    assert_eq!(step(&h), Some(Step::Done));
    let c = obs_config::Config::open(prof.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(c.get_string("Output", "Mode"), Some("Simple"));
    assert!(c.get_int("SimpleOutput", "VBitrate") > 0);

    // Le bilan, un retour sur une page, puis le logiciel et sa visite.
    shot(&mut h, "7-pret");
    click(&mut h, "Revenir à « Plateforme »");
    assert_eq!(step(&h), Some(Step::Stream));
    click(&mut h, "C'est prêt");
    assert_eq!(step(&h), Some(Step::Done));
    click(&mut h, "Ouvrir le logiciel");
    h.run_steps(6);
    assert!(h.state().accueil.is_none() && h.state().autoconfig.is_none());
    assert!(h.query_by_label("Outils").is_some());
    for (i, title) in ["Votre image", "Vos scènes", "Vos sources", "Votre son"].into_iter().enumerate() {
        assert!(h.query_by_label(title).is_some(), "{title}");
        shot(&mut h, &format!("8-visite-{i}"));
        click(&mut h, "Suivant");
    }
    click(&mut h, "Terminer");
    assert!(h.state().tour.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// L'accueil sur un ordinateur où OBS a déjà des scènes : elles restent, et
/// « Passer l'accueil » ne change rien.
#[test]
fn accueil_avec_des_scenes_d_obs() {
    let dir = autoconfig_fixture();
    let mut h = harness_dt(&dir, 0.05);
    let file = dir.join("basic/scenes/Essai.json");
    let before = h.state().loaded.as_ref().unwrap().order.clone();
    h.state_mut().open_accueil(None);
    h.run_steps(3);
    assert!(h.query_by_label("Vos scènes d'OBS sont déjà là").is_some());
    h.get_by_label("Enregistrer des vidéos").click();
    h.run_steps(3);
    for _ in 0..2 {
        h.get_by_label("Continuer").click();
        h.run_steps(3);
    }
    assert!(h.query_by_label("Garder mes scènes").is_some());
    h.get_by_label("Continuer").click();
    h.run_steps(3);
    assert_eq!(h.state().loaded.as_ref().unwrap().order, before);
    h.get_by_label("Passer l'accueil").click();
    h.run_steps(6);
    assert!(h.state().accueil.is_none());
    h.get_by_label("Passer la visite").click();
    h.run_steps(3);
    assert!(h.state().tour.is_none());
    assert!(!dir.join("basic/profiles/Essai/service.json").exists());
    assert!(file.exists());
}

/// « Source Record » de bout en bout : une source enregistrée seule, à sa
/// taille, qui repart dans un autre fichier quand sa taille change ; une
/// scène hors du programme enregistrée avec le son de sa source quand
/// l'enregistrement principal tourne, pause comprise ; relecture ; ProRes
/// avec transparence ; requêtes d'obs-websocket ; fenêtre des filtres.
#[test]
fn source_record_reel() {
    use obs_platform::encode::{MediaFrame, MediaReader};
    let Some(bin) = crate::outputs::bin_dir() else {
        eprintln!("OBS introuvable : test sauté");
        return;
    };
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    let rec = dir.join("videos");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::create_dir_all(&rec).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        format!(
            "[General]\nName=Essai\n\n[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=320\nOutputCY=180\nFPSCommon=30\n\n\
             [Output]\nMode=Simple\nFilenameFormatting=principal\n\n[SimpleOutput]\nFilePath={}\n\
             RecQuality=Small\nRecEncoder=x264\nRecFormat2=mkv\nStreamEncoder=x264\nVBitrate=600\nABitrate=128\n",
            rec.to_string_lossy()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let (rouge, son) = ("00000000-0000-4000-8000-0000000000f1", "00000000-0000-4000-8000-0000000000f2");
    let (f1, f2) = ("00000000-0000-4000-8000-0000000000f3", "00000000-0000-4000-8000-0000000000f4");
    let filtre = |name: &str, uuid: &str, mode: i64, file: &str| {
        serde_json::json!([{"name": name, "uuid": uuid, "id": "source_record_filter",
            "versioned_id": "source_record_filter", "enabled": true,
            "settings": {"record_mode": mode, "path": rec.to_string_lossy(), "filename_formatting": file,
                "replay_filename_formatting": format!("{file} relecture"), "rec_format": "mkv", "encoder": "x264"}}])
    };
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Rouge", "uuid": rouge, "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 101, "height": 59},
        "filters": filtre("Source Record", f1, 1, "rouge")}));
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({
        "name": "Son", "uuid": son, "id": "ffmpeg_source", "versioned_id": "ffmpeg_source", "settings": {}}));
    json["sources"][1]["filters"] = filtre("Scène à part", f2, 3, "scene");
    json["sources"][1]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Son", "source_uuid": son, "id": 1, "visible": true, "locked": false}));
    json["sources"][1]["settings"]["items"].as_array_mut().unwrap().push(serde_json::json!(
        {"name": "Rouge", "source_uuid": rouge, "id": 2, "visible": true, "locked": false}));
    std::fs::write(&path, json.to_string()).unwrap();

    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    // Images pendant `ms`, avec un son posé sur la source « Son ».
    let run = |h: &mut Harness<'static, App>, ms: u64| {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        let mut k = 0usize;
        while std::time::Instant::now() < end {
            let tone: Vec<f32> = (0..960).map(|i| ((k + i) as f32 * 0.05).sin() * 0.5).collect();
            k += 960;
            crate::mixbus::global().push(son, &[tone.clone(), tone], 960, 48000, false);
            h.run_steps(1);
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    };
    let set = |h: &mut Harness<'static, App>, f: &dyn Fn(&mut obs_scene::Source)| {
        let app = h.state_mut();
        app.doc.as_mut().unwrap().edit_source_quiet(rouge, f);
        app.refresh();
    };
    let call = |h: &mut Harness<'static, App>, kind: &str, data: serde_json::Value| {
        let r = h.state_mut().ws_call(
            "CallVendorRequest",
            serde_json::json!({"vendorName": "source-record", "requestType": kind, "requestData": data}),
        );
        r.data.unwrap_or_default()["responseData"].clone()
    };
    // « Toujours » part seul ; « pendant l'enregistrement » attend.
    run(&mut h, 900);
    assert_eq!(h.state().source_record_files(f1).len(), 1, "{:?}", h.state().source_record_state(f1));
    assert!(h.state().source_record_files(f2).is_empty());
    // Fenêtre des filtres.
    h.state_mut().open_filters(rouge);
    h.run_steps(4);
    for label in ["Enregistre dans", "Enregistrer", "Dossier", "Tampon de relecture", "Autre son"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "{label}");
    }
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.hover_at(egui::pos2(900.0, 620.0));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -620.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        h.run_steps(12);
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.key_press(egui::Key::Escape);
    // La source change de taille : un deuxième fichier à la nouvelle.
    set(&mut h, &|s| {
        s.settings.set_int("width", 64);
        s.settings.set_int("height", 48);
    });
    run(&mut h, 700);
    // L'enregistrement principal emmène la scène B, son compris.
    h.state_mut().record_clicked();
    run(&mut h, 1500);
    assert_eq!(h.state().source_record_files(f2).len(), 1, "{:?}", h.state().source_record_state(f2));
    assert!(h.state().source_record_heard().iter().any(|u| u == son));
    h.state_mut().set_record_paused(true);
    run(&mut h, 100);
    if h.state().rec_ui.rec.as_ref().is_some_and(|r| r.is_paused()) {
        assert!(h.state().source_record_state(f2).contains("pause"));
        h.state_mut().set_record_paused(false);
        run(&mut h, 100);
        assert!(!h.state().source_record_state(f2).contains("pause"));
    }
    h.state_mut().stop_recording();
    run(&mut h, 200);
    assert!(h.state().source_record_files(f2).is_empty(), "arrêté avec le principal");
    // Relecture, par les requêtes du module.
    let r = call(&mut h, "replay_buffer_start", serde_json::json!({"source": "Rouge", "filter": "Source Record"}));
    assert_eq!(r["success"], true, "{r}");
    run(&mut h, 900);
    let r = call(&mut h, "replay_buffer_save", serde_json::json!({"source": "Rouge"}));
    assert_eq!(r["success"], true, "{r}");
    run(&mut h, 900);
    assert!(rec.join("rouge relecture.mkv").is_file(), "{:?}", std::fs::read_dir(&rec).unwrap().collect::<Vec<_>>());
    let r = call(&mut h, "replay_buffer_stop", serde_json::json!({"source": "Rouge"}));
    assert_eq!(r["success"], true);
    let r = call(&mut h, "record_stop", serde_json::json!({"source": "Rouge"}));
    assert_eq!(r["success"], true);
    run(&mut h, 200);
    assert!(!h.state().source_record_active());
    assert_eq!(call(&mut h, "record_stop", serde_json::json!({"source": "absente"}))["success"], false);
    // Un filtre créé par la demande part avec son enregistrement.
    let r = call(&mut h, "record_start", serde_json::json!({"source": "Rouge", "filter": "absent"}));
    assert_eq!(r["error"], "filter not found");
    let r = call(&mut h, "record_start", serde_json::json!({"source": "Fond", "filename": "fond"}));
    assert_eq!(r["success"], true, "{r}");
    run(&mut h, 900);
    let filters = |h: &Harness<'static, App>| {
        h.state().loaded.as_ref().unwrap().source("00000000-0000-4000-8000-0000000000c1").unwrap().filters.len()
    };
    assert_eq!(filters(&h), 1);
    call(&mut h, "record_stop", serde_json::json!({"source": "Fond"}));
    run(&mut h, 200);
    assert_eq!(filters(&h), 0, "remove_after_record");
    // ProRes 4444 : la transparence de la source reste dans le fichier.
    set(&mut h, &|s| {
        s.settings.set_int("color", 0x8000_FF00);
        let d = &mut s.filters[0].settings;
        d.set_string("filename_formatting", "transparent");
        d.set_string("rec_format", "mov");
        d.set_bool("custom_ffmpeg_output", true);
        d.set_int("record_mode", 1);
        d.set_int("record_max_seconds", 1);
    });
    run(&mut h, 2500);
    assert!(!h.state().source_record_active(), "durée maximale atteinte");

    let first = |f: &str| {
        let p = rec.join(f);
        obs_platform::encode::first_frame(&bin, &p.to_string_lossy()).unwrap_or_else(|| panic!("{f}"))
    };
    let (w, hh, img) = first("rouge.mkv");
    assert_eq!((w, hh), (102, 60));
    let at = |img: &[u8], w: u32, x: u32, y: u32| img[((y * w + x) * 4) as usize..][..4].to_vec();
    let p = at(&img, w, 50, 30);
    assert!(p[0] > 200 && p[1] < 40 && p[2] < 40, "{p:?}");
    let (w, hh, _) = first("rouge (2).mkv");
    assert_eq!((w, hh), (64, 48));
    let (w, hh, img) = first("scene.mkv");
    assert_eq!((w, hh), (320, 180));
    let (p, q) = (at(&img, w, 20, 20), at(&img, w, 200, 120));
    assert!(p[0] > 200 && q[0] < 30, "{p:?} {q:?}");
    let (w, hh, img) = first("transparent.mov");
    assert_eq!((w, hh), (64, 48));
    let p = at(&img, w, 30, 20);
    assert!((118..=138).contains(&p[3]) && p[0] < 20, "{p:?}");
    let (codec, _) = obs_platform::encode::probe(&bin, &rec.join("transparent.mov").to_string_lossy()).unwrap();
    eprintln!("ProRes : {codec}");
    // Le son de la scène cachée est dans son fichier, pas dans l'autre.
    let peak = |f: &str| {
        let mut r = MediaReader::open(&bin, &rec.join(f).to_string_lossy(), "", "", None).unwrap();
        let mut m = 0.0f32;
        while let Some(x) = r.next(false) {
            if let MediaFrame::Audio { planes, .. } = x {
                m = planes[0].iter().fold(m, |m, v| m.max(v.abs()));
            }
        }
        m
    };
    let (a, b) = (peak("scene.mkv"), peak("rouge.mkv"));
    assert!(a > 0.2 && b < 0.01, "son : scène {a}, source {b}");
}

/// Les survols s'allument (mesuré sur l'image), la barre latérale se
/// choisit, les pages suivent.
#[test]
fn couleurs_et_survols() {
    use egui::accesskit::Role;
    let dir = fixture();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::write(prof.join("basic.ini"), "[General]\nName=Essai\n").unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.set_size(egui::vec2(1500.0, 920.0));
    h.run_steps(6);
    // Sans choix de la personne : le thème du programme.
    assert_eq!(h.state().appearance.theme, crate::themes::OWN_DEFAULT);
    let pixel = |h: &mut Harness<'static, App>, at: egui::Pos2| -> [u8; 4] {
        h.render().expect("rendu wgpu").get_pixel(at.x as u32, at.y as u32).0
    };
    let far = |a: [u8; 4], b: [u8; 4]| (0..3).map(|i| a[i].abs_diff(b[i]) as u32).max().unwrap_or(0);
    // Boutons du bloc Commandes, entrée du menu et ligne de scène : le fond
    // change franchement sous la souris.
    for (role, name, dx) in [
        (Role::Button, "Démarrer l'enregistrement", -0.45),
        (Role::Button, "Commencer le streaming", -0.45),
        (Role::Button, "Moments forts", -0.2),
    ] {
        let r = h.get_by_role_and_label(role, name).rect();
        let at = r.center() + egui::vec2(r.width() * dx, r.height() * 0.28);
        h.hover_at(egui::pos2(700.0, 20.0));
        h.run_steps(10);
        let rest = pixel(&mut h, at);
        h.hover_at(r.center());
        h.run_steps(10);
        let lit = pixel(&mut h, at);
        assert!(far(rest, lit) >= 14, "{name} : {rest:?} puis {lit:?}");
    }
    // Barre ouverte.
    h.state_mut().nav_open = true;
    h.run_steps(16);
    let at = h.get_by_role_and_label(Role::Button, "Alertes et widgets").rect().center();
    h.hover_at(at);
    h.run_steps(10);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    // Une entrée décochée disparaît.
    assert!(h.query_by_role_and_label(Role::Button, "Code source").is_none());
    assert!(h.query_by_role_and_label(Role::Button, "Collab Cam").is_some());
    h.state_mut().interface.nav_hidden |= 1 << crate::nav::Key::Collab as u32;
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Button, "Collab Cam").is_none());
    // Couleur d'accent : prise aussitôt, rangée à part de celle d'OBS.
    h.state_mut().page = crate::Page::Settings;
    h.run_steps(4);
    h.get_by_label("Apparence").click();
    h.run_steps(4);
    let before = crate::theme::ACCENT();
    h.get_by_label("Couleur Rose").click();
    h.run_steps(3);
    assert_ne!(crate::theme::ACCENT(), before);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT2") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Annuler").click();
    h.run_steps(3);
    assert_eq!(crate::theme::ACCENT(), before);
    h.get_by_label("Thème Ardoise").click();
    h.get_by_label("Couleur Vert").click();
    h.run_steps(2);
    h.get_by_label("Appliquer").click();
    h.run_steps(3);
    let u = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Existing).unwrap();
    assert_eq!(u.get_string("Appearance", "ObsRsTheme"), Some("obs-rs.Ardoise"));
    assert_eq!(u.get_string("Appearance", "ObsRsAccent"), Some("vert"));
    assert!(!u.has_user_value("Appearance", "Theme"), "le thème d'OBS ne change pas");
}

/// Page Enregistrements : vignette et durée lues, changement de nom, envoi
/// aux Moments forts.
#[test]
fn page_enregistrements() {
    use egui::accesskit::Role;
    use obs_platform::encode::{ColorSpace, Spec, VideoSpec, Writer};
    let Some(bin) = crate::replay::bin_dir() else {
        eprintln!("FFmpeg d'OBS absent : essai sauté");
        return;
    };
    let dir = fixture();
    let videos = dir.join("videos");
    std::fs::create_dir_all(&videos).unwrap();
    let spec = Spec {
        url: videos.join("Partie.mkv").to_string_lossy().into_owned(),
        format: None,
        muxer: String::new(),
        video: Some(VideoSpec {
            codec: "libx264".into(),
            width: 320,
            height: 180,
            fps: (30, 1),
            options: vec![("preset".into(), "ultrafast".into())],
            color: ColorSpace::Bt709,
            full_range: false,
            pix_fmt: "yuv420p".into(),
        }),
        audio: Vec::new(),
    };
    let mut w = Writer::open(&bin, &spec).unwrap();
    for f in 0..90 {
        w.video(&[40, 160, 90, 255].repeat(320 * 180), 320, 180, f).unwrap();
    }
    w.finish().unwrap();
    std::fs::write(videos.join("notes.txt"), "rien").unwrap();
    let prof = dir.join("basic/profiles/Essai");
    std::fs::create_dir_all(&prof).unwrap();
    let path = videos.to_string_lossy().replace('\\', "/");
    std::fs::write(prof.join("basic.ini"), format!("[General]\nName=Essai\n[SimpleOutput]\nFilePath={path}\n"))
        .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    let mut h = harness_dt(&dir, 0.05);
    h.get_by_role_and_label(Role::Button, "Enregistrements").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("1 vidéo").is_some());
    let start = std::time::Instant::now();
    while h.query_by_label_contains("0:03").is_none() {
        h.run_steps(1);
        assert!(start.elapsed().as_secs() < 20, "durée jamais lue");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let at = h.get_by_label("Lire Partie.mkv").rect().center();
    h.hover_at(at);
    h.run_steps(8);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label("Renommer : Partie.mkv").click();
    h.run_steps(2);
    let f = h.get_by_role_and_label(Role::TextInput, "Nouveau nom");
    f.focus();
    h.run_steps(1);
    h.get_by_role_and_label(Role::TextInput, "Nouveau nom").type_text(" 1");
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Renommer").click();
    h.run_steps(3);
    let names: Vec<String> = crate::recordings::list(&videos).iter().map(|e| e.name()).collect();
    assert_eq!(names.len(), 1);
    assert!(names[0].contains(" 1") && names[0].ends_with(".mkv"), "{names:?}");
    h.get_by_label(&format!("Envoyer aux Moments forts : {}", names[0])).click();
    h.run_steps(2);
    assert_eq!(h.state().highlights.clips.len(), 1);
    assert!(h.state().page == crate::Page::Highlights);
}

/// Profil « Essai » en sortie simple, vidéos rangées dans `videos`.
fn profil_d_enregistrement(dir: &Path, format: &str) -> PathBuf {
    let prof = dir.join("basic/profiles/Essai");
    let rec = dir.join("videos");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::create_dir_all(&rec).unwrap();
    std::fs::write(
        prof.join("basic.ini"),
        format!(
            "[General]\nName=Essai\n\n[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=160\nOutputCY=90\nFPSCommon=30\n\
             AutoRemux=false\n\n[Output]\nMode=Simple\nFilenameFormatting=essai %CCYY\n\n[SimpleOutput]\n\
             FilePath={}\nRecQuality=Small\nRecEncoder=x264\nRecFormat2={format}\nRecTracks=1\n",
            rec.to_string_lossy()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("user.ini"),
        "[Basic]\nSceneCollection=Essai\nSceneCollectionFile=Essai\nProfile=Essai\nProfileDir=Essai\n",
    )
    .unwrap();
    rec
}

/// Repères pendant un enregistrement : bouton du dock, requête
/// `CreateRecordChapter`, raccourci nommé ; chapitres dans le MP4 hybride,
/// fichier à côté, liste dans la page Enregistrements.
#[test]
fn reperes_dans_la_video() {
    use egui::accesskit::Role;
    if crate::outputs::bin_dir().is_none() {
        eprintln!("OBS introuvable : test sauté");
        return;
    }
    let dir = fixture();
    let rec = profil_d_enregistrement(&dir, "hybrid_mp4");
    let mut h = harness(&dir);
    let Some(v) = crate::video::Video::new(None) else {
        eprintln!("pas de GPU : test sauté");
        return;
    };
    h.state_mut().video = Some(v);
    h.run_steps(2);
    let r = h.state_mut().ws_call("CreateRecordChapter", serde_json::json!({}));
    assert_eq!(r.code, crate::ws_server::status::OUTPUT_NOT_RUNNING);
    assert!(h.query_by_label("Ajouter un repère").is_none());
    h.get_by_label("Démarrer l'enregistrement").click();
    h.run_steps(1);
    let turn = |h: &mut Harness<'static, App>| {
        for _ in 0..14 {
            std::thread::sleep(std::time::Duration::from_millis(25));
            h.run_steps(1);
        }
    };
    turn(&mut h);
    h.get_by_label("Ajouter un repère").click();
    turn(&mut h);
    let r = h.state_mut().ws_call("CreateRecordChapter", serde_json::json!({"chapterName": "Beau but"}));
    assert_eq!(r.code, crate::ws_server::status::SUCCESS);
    turn(&mut h);
    let r = h.state_mut().ws_call("TriggerHotkeyByName", serde_json::json!({"hotkeyName": "ObsRs.Marker2"}));
    assert_eq!(r.code, crate::ws_server::status::SUCCESS);
    turn(&mut h);
    h.get_by_label("Arrêter l'enregistrement").click();
    h.run_steps(1);
    assert!(h.state().rec_ui.error.is_none(), "{:?}", h.state().rec_ui.error);
    let year = chrono::Local::now().format("%Y").to_string();
    let file = rec.join(format!("essai {year}.mp4"));
    let marks = crate::markers::read(&file);
    let names: Vec<&str> = marks.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Sans nom 1", "Beau but", "Drôle"]);
    assert!(marks[0].at > 0.1 && marks[0].at < marks[1].at && marks[1].at < marks[2].at, "{marks:?}");
    let bytes = std::fs::read(&file).unwrap();
    assert!(bytes.windows(8).any(|w| w == b"Beau but"));
    assert!(bytes.windows(4).any(|w| w == b"chpl"));
    h.get_by_role_and_label(Role::Button, "Enregistrements").click();
    h.run_steps(3);
    h.get_by_label(&format!("Repères : essai {year}.mp4")).click();
    h.run_steps(3);
    assert!(h.query_by_label("Beau but").is_some());
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().expect("rendu wgpu").save(p).unwrap();
    }
    h.get_by_label_contains("Exporter pour DaVinci Resolve");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Requêtes d'obs-websocket de `ws_requests/more.rs`.
#[test]
fn requetes_websocket_suite() {
    use crate::ws_server::status;
    use serde_json::{Value, json};
    let dir = fixture();
    let rec = profil_d_enregistrement(&dir, "mkv");
    let mut h = harness(&dir);
    h.state_mut().video = crate::video::Video::new(None);
    h.run_steps(2);
    let ask = |h: &mut Harness<'static, App>, kind: &str, data: Value| {
        let r = h.state_mut().ws_call(kind, data);
        (r.code, r.data.unwrap_or(Value::Null))
    };
    // Toutes les requêtes annoncées ont une réponse.
    for k in crate::ws_requests::REQUESTS.iter().filter(|k| k.starts_with("Get")) {
        let (code, _) = ask(&mut h, k, json!({}));
        assert_ne!(code, status::UNKNOWN_REQUEST_TYPE, "{k}");
    }
    let (_, d) = ask(&mut h, "GetHotkeyList", json!({}));
    let l = d["hotkeys"].as_array().unwrap();
    assert!(l.contains(&json!("OBSBasic.StartStreaming")) && l.contains(&json!("OBSBasic.AddChapterMarker")));
    let (code, _) = ask(&mut h, "TriggerHotkeyByName", json!({"hotkeyName": "Rien"}));
    assert_eq!(code, status::RESOURCE_NOT_FOUND);
    let (code, _) = ask(&mut h, "TriggerHotkeyByKeySequence", json!({}));
    assert_eq!(code, status::CANNOT_ACT);
    let (code, _) = ask(&mut h, "TriggerHotkeyByKeySequence", json!({"keyId": "OBS_KEY_F9"}));
    assert_eq!(code, status::SUCCESS);

    // Profil.
    let p = json!({"parameterCategory": "Output", "parameterName": "Mode"});
    let (_, d) = ask(&mut h, "GetProfileParameter", p);
    assert_eq!(d, json!({"parameterValue": "Simple", "defaultParameterValue": "Simple"}));
    let set = |v: Value| json!({"parameterCategory": "Essai", "parameterName": "Cle", "parameterValue": v});
    assert_eq!(ask(&mut h, "SetProfileParameter", set(json!("ok"))).0, status::SUCCESS);
    let (_, d) = ask(&mut h, "GetProfileParameter", set(Value::Null));
    assert_eq!(d, json!({"parameterValue": "ok", "defaultParameterValue": null}));
    assert_eq!(ask(&mut h, "SetProfileParameter", set(json!(3))).0, status::INVALID_REQUEST_FIELD_TYPE);
    assert_eq!(ask(&mut h, "SetProfileParameter", set(Value::Null)).0, status::SUCCESS);
    assert_eq!(ask(&mut h, "SetProfileParameter", set(Value::Null)).0, status::RESOURCE_NOT_FOUND);
    // Un jeton de compte n'est jamais donné.
    let secret = json!({"parameterCategory": "Twitch", "parameterName": "Token", "parameterValue": "secret"});
    ask(&mut h, "SetProfileParameter", secret.clone());
    assert_eq!(ask(&mut h, "GetProfileParameter", secret).1["parameterValue"], Value::Null);
    assert_eq!(ask(&mut h, "SetVideoSettings", json!({})).0, status::MISSING_REQUEST_FIELD);
    let v = json!({"outputWidth": 192, "outputHeight": 108, "fpsNumerator": 60, "fpsDenominator": 1});
    assert_eq!(ask(&mut h, "SetVideoSettings", v).0, status::SUCCESS);
    let (_, d) = ask(&mut h, "GetVideoSettings", json!({}));
    assert_eq!((&d["outputWidth"], &d["fpsNumerator"], &d["baseWidth"]), (&json!(192), &json!(60), &json!(320)));
    let other = dir.join("autre").to_string_lossy().replace('\\', "/");
    ask(&mut h, "SetRecordDirectory", json!({"recordDirectory": other}));
    assert_eq!(ask(&mut h, "GetRecordDirectory", json!({})).1["recordDirectory"], json!(other));
    let (_, d) = ask(&mut h, "GetCanvasList", json!({}));
    assert_eq!(d["canvases"][0]["canvasName"], "Main");
    assert_eq!(d["canvases"][0]["canvasFlags"]["MAIN"], true);
    assert_eq!(d["canvases"][0]["canvasVideoSettings"]["outputWidth"], 192);
    let s = json!({"streamServiceType": "rtmp_custom", "streamServiceSettings": {"server": "rtmp://localhost/live"}});
    assert_eq!(ask(&mut h, "SetStreamServiceSettings", s).0, status::SUCCESS);
    let (_, d) = ask(&mut h, "GetStreamServiceSettings", json!({}));
    assert_eq!(d["streamServiceType"], "rtmp_custom");
    assert_eq!(d["streamServiceSettings"]["server"], "rtmp://localhost/live");
    let bad = json!({"streamServiceType": "inconnu", "streamServiceSettings": {"a": 1}});
    assert_eq!(ask(&mut h, "SetStreamServiceSettings", bad).0, status::RESOURCE_CREATION_FAILED);

    // Réglages privés et propriétés.
    let p = json!({"sourceName": "Fond", "sourceSettings": {"cle": 5}});
    assert_eq!(ask(&mut h, "SetSourcePrivateSettings", p).0, status::SUCCESS);
    let (_, d) = ask(&mut h, "GetSourcePrivateSettings", json!({"sourceName": "Fond"}));
    assert_eq!(d["sourceSettings"]["cle"], 5);
    let (_, d) = ask(&mut h, "GetSceneItemId", json!({"sceneName": "A", "sourceName": "Fond"}));
    let id = d["sceneItemId"].clone();
    let p = json!({"sceneName": "A", "sceneItemId": id, "sceneItemSettings": {"cle": 7}});
    assert_eq!(ask(&mut h, "SetSceneItemPrivateSettings", p.clone()).0, status::SUCCESS);
    assert_eq!(ask(&mut h, "GetSceneItemPrivateSettings", p).1["sceneItemSettings"]["cle"], 7);
    let p = json!({"inputName": "Fond", "propertyName": "color"});
    assert_eq!(ask(&mut h, "GetInputPropertiesListPropertyItems", p.clone()).0, status::INVALID_RESOURCE_TYPE);
    assert_eq!(ask(&mut h, "PressInputPropertiesButton", p).0, status::INVALID_RESOURCE_TYPE);
    let m = json!({"sceneName": "A", "inputName": "Texte WS", "inputKind": "text_gdiplus_v3", "inputSettings": {}});
    assert_eq!(ask(&mut h, "CreateInput", m).0, status::SUCCESS);
    let p = json!({"inputName": "Texte WS", "propertyName": "align"});
    let (code, d) = ask(&mut h, "GetInputPropertiesListPropertyItems", p);
    assert_eq!((code, d["propertyItems"][0]["itemValue"].clone()), (status::SUCCESS, json!("left")));
    assert_eq!(ask(&mut h, "OpenInputInteractDialog", json!({"inputName": "Fond"})).0, status::INVALID_RESOURCE_STATE);

    // Sorties.
    let (_, d) = ask(&mut h, "GetOutputList", json!({}));
    let names: Vec<&str> = d["outputs"].as_array().unwrap().iter().filter_map(|o| o["outputName"].as_str()).collect();
    assert!(names.contains(&"simple_stream") && names.contains(&"simple_file_output"), "{names:?}");
    let o = json!({"outputName": "simple_file_output"});
    assert_eq!(ask(&mut h, "GetOutputStatus", o.clone()).1["outputActive"], false);
    assert_eq!(ask(&mut h, "StopOutput", o).0, status::OUTPUT_NOT_RUNNING);
    assert_eq!(ask(&mut h, "StartOutput", json!({"outputName": "x"})).0, status::RESOURCE_NOT_FOUND);
    assert_eq!(ask(&mut h, "SendStreamCaption", json!({"captionText": "a"})).0, status::OUTPUT_NOT_RUNNING);

    // Transition.
    assert_eq!(ask(&mut h, "GetCurrentSceneTransitionCursor", json!({})).1["transitionCursor"], 1.0);
    assert_eq!(ask(&mut h, "SetTBarPosition", json!({"position": 0.5})).0, status::STUDIO_MODE_NOT_ACTIVE);
    if h.state().video.is_none() {
        eprintln!("pas de GPU : captures sautées");
        return;
    }
    h.state_mut().set_studio(true);
    h.run_steps(2);
    h.state_mut().pick_scene("B".into());
    h.run_steps(1);
    let p = json!({"position": 0.5, "release": false});
    assert_eq!(ask(&mut h, "SetTBarPosition", p).0, status::SUCCESS);
    // La transition rejoint la barre en douceur, comme dans OBS.
    h.state_mut().video.as_mut().unwrap().rewind(std::time::Duration::from_millis(2000));
    h.run_steps(1);
    let t = ask(&mut h, "GetCurrentSceneTransitionCursor", json!({})).1["transitionCursor"].as_f64().unwrap();
    assert!((t - 0.5).abs() < 0.01, "{t}");
    ask(&mut h, "SetTBarPosition", json!({"position": 0.0}));

    // Captures d'image.
    let p = json!({"sourceName": "A", "imageFormat": "png", "imageWidth": 64});
    let (code, d) = ask(&mut h, "GetSourceScreenshot", p);
    assert_eq!(code, status::SUCCESS);
    let b64 = d["imageData"].as_str().unwrap().strip_prefix("data:image/png;base64,").unwrap();
    use base64::Engine as _;
    let png = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
    let img = image::load_from_memory(&png).unwrap().to_rgba8();
    assert_eq!(img.width(), 64);
    let c = img.get_pixel(32, img.height() / 2);
    assert!(c.0[..3].iter().all(|v| v.abs_diff(0xD1) <= 2), "{c:?}");
    let to = rec.join("vue.jpg");
    let p = json!({"sourceName": "A", "imageFormat": "jpg", "imageFilePath": to.to_string_lossy()});
    assert_eq!(ask(&mut h, "SaveSourceScreenshot", p).0, status::SUCCESS);
    assert!(image::open(&to).is_ok());
    let p = json!({"sourceName": "A", "imageFormat": "psd"});
    assert_eq!(ask(&mut h, "GetSourceScreenshot", p).0, status::INVALID_REQUEST_FIELD);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Télécommande : la page du téléphone lit l'état, change de scène, coupe
/// un son, cache une source et pose la pause des alertes ; sans la clé,
/// rien. Dans les essais, le serveur n'écoute que 127.0.0.1.
#[test]
fn telecommande() {
    use egui::accesskit::Role;
    use std::io::{Read, Write};
    let dir = fixture();
    let mut h = harness(&dir);
    let ask = |port: u16, method: &str, path: &str, key: &str, body: &str| -> (u16, String) {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: x\r\nX-Cle: {key}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut t = String::new();
        s.read_to_string(&mut t).unwrap();
        (t.split_whitespace().nth(1).unwrap().parse().unwrap(), t.split_once("\r\n\r\n").unwrap().1.to_owned())
    };
    h.state_mut().remote.open = true;
    h.run_steps(3);
    h.get_by_role_and_label(Role::CheckBox, "Activer la télécommande").click();
    h.run_steps(3);
    let (port, key) = {
        let r = &h.state().remote;
        (r.server.as_ref().expect("serveur lancé").port, r.settings.key.clone())
    };
    assert_eq!(key.len(), 32);
    assert!(h.query_by_label_contains(&key).is_none(), "la clé n'est pas montrée d'office");
    assert_eq!(ask(port, "GET", "/etat", "mauvaise", "").0, 403);
    // L'état n'est fait que pour un téléphone qui le demande.
    ask(port, "GET", "/etat", &key, "");
    h.run_steps(3);
    let state: serde_json::Value = serde_json::from_str(&ask(port, "GET", "/etat", &key, "").1).unwrap();
    assert_eq!(state["scene"], "A");
    assert_eq!(state["scenes"], serde_json::json!(["A", "B", "C"]));
    assert!(h.query_by_label_contains("1 téléphone connecté").is_some());
    if let Some(a) = state["audio"].as_array().and_then(|l| l.first()) {
        let name = a["name"].as_str().unwrap().to_owned();
        let before = h.state().strips.iter().find(|s| s.name == name).unwrap().muted;
        ask(port, "POST", "/faire", &key, &serde_json::json!({"a": "mute", "v": name}).to_string());
        h.run_steps(3);
        assert_ne!(h.state().strips.iter().find(|s| s.name == name).unwrap().muted, before);
    }
    if let Some(s) = state["sources"].as_array().and_then(|l| l.first()) {
        assert_eq!(state["sources"].as_array().unwrap().len(), 2);
        let v = serde_json::json!({"a": "source", "id": s["id"], "on": false});
        ask(port, "POST", "/faire", &key, &v.to_string());
        h.run_steps(3);
        let st: serde_json::Value = serde_json::from_str(&ask(port, "GET", "/etat", &key, "").1).unwrap();
        assert_eq!(st["sources"][0]["on"], false);
    }
    assert_eq!(ask(port, "POST", "/faire", &key, r#"{"a":"scene","v":"B"}"#).0, 204);
    assert_eq!(ask(port, "POST", "/faire", &key, r#"{"a":"inconnue"}"#).0, 204);
    h.run_steps(3);
    assert_eq!(h.state().scene, "B");
    let st: serde_json::Value = serde_json::from_str(&ask(port, "GET", "/etat", &key, "").1).unwrap();
    assert_eq!(st["scene"], "B");
    h.get_by_label_contains("Montrer le code à scanner").click();
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().unwrap().save(p).unwrap();
    }
    h.get_by_role_and_label(Role::Button, "Nouvelle clé").click();
    h.run_steps(2);
    assert_eq!(ask(port, "GET", "/etat", &key, "").0, 403, "ancienne clé refusée");
    h.get_by_role_and_label(Role::CheckBox, "Activer la télécommande").click();
    h.run_steps(2);
    assert!(h.state().remote.server.is_none());
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err(), "serveur arrêté");
}

/// Étiquettes : l'onglet montre leurs valeurs ; « Ajouter à la scène » écrit
/// le fichier et ajoute une source Texte qui le lit.
#[test]
fn etiquettes_dans_la_scene() {
    use egui::accesskit::Role;
    use obs_chat::{Event, EventKind, Item, Platform};
    let dir = fixture();
    let labels = dir.join("etiquettes");
    let mut h = harness(&dir);
    {
        let app = h.state_mut();
        app.labels.dir = Some(labels.clone());
        app.alerts_ui.server = Some(crate::overlay::Server::start(0, Default::default()).unwrap());
        app.alerts_ui.open = true;
        app.chat.follow_offline("chaine");
        app.chat.apply(Item::Event(Event {
            platform: Platform::Twitch,
            channel: "chaine".into(),
            user: "Léa".into(),
            kind: EventKind::Follow,
            message: String::new(),
            time: std::time::SystemTime::now(),
        }));
    }
    h.run_steps(3);
    h.get_by_role_and_label(Role::Tab, "Onglet Étiquettes").click();
    h.run_steps(3);
    assert!(h.query_by_label("Léa").is_some());
    assert!(!labels.join("dernier_follow.txt").exists(), "rien d'écrit avant");
    h.get_by_role_and_label(Role::Button, "Ajouter l'étiquette Dernier follow").click();
    h.run_steps(3);
    assert!(h.state().alerts_ui.settings.labels);
    assert_eq!(std::fs::read_to_string(labels.join("dernier_follow.txt")).unwrap(), "Léa");
    let doc = h.state().doc.as_ref().unwrap();
    let s = doc.coll.sources().into_iter().find(|s| s.name == "Dernier follow").expect("source ajoutée");
    assert!(s.settings.get_bool("read_from_file"));
    assert!(s.settings.get_string("file").ends_with("etiquettes/dernier_follow.txt"));
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().unwrap().save(p).unwrap();
    }
}

/// Affichage en jeu : chat, activité et état dans leur fenêtre, montrée et
/// cachée par son raccourci.
#[test]
fn affichage_en_jeu() {
    use egui::accesskit::Role;
    use obs_chat::{Event, EventKind, Item, Message, Part, Platform};
    let dir = fixture();
    let mut h = harness(&dir);
    {
        let app = h.state_mut();
        app.chat.follow_offline("chaine");
        app.chat.apply(Item::Message(Message {
            platform: Platform::Twitch,
            channel: "chaine".into(),
            id: "1".into(),
            user_id: "1".into(),
            user: "Zoé".into(),
            color: None,
            badges: Vec::new(),
            parts: vec![Part::Text("bien joué !".into())],
            bits: 0,
            time: std::time::SystemTime::now(),
        }));
        app.chat.apply(Item::Event(Event {
            platform: Platform::Twitch,
            channel: "chaine".into(),
            user: "Max".into(),
            kind: EventKind::Sub { tier: 1 },
            message: String::new(),
            time: std::time::SystemTime::now(),
        }));
    }
    h.get_by_role_and_label(Role::Button, "Affichage en jeu").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::CheckBox, "Afficher par-dessus le jeu").click();
    h.run_steps(4);
    assert!(h.state().game_overlay.settings.on);
    assert_eq!(h.query_all_by_label("bien joué !").count(), 2, "chat et affichage en jeu");
    assert!(h.query_all_by_label_contains("Hors ligne").count() >= 2);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().unwrap().save(p).unwrap();
    }
    // Le raccourci la cache.
    crate::scene_hotkeys::push(&h.state().hk_queue, crate::scene_hotkeys::Action::GameOverlay);
    h.run_steps(2);
    assert!(!h.state().game_overlay.settings.on);
    assert_eq!(h.query_all_by_label("bien joué !").count(), 1);
}

/// Dispositions nommées : la disposition actuelle gardée sous un nom,
/// reprise après en avoir changé.
#[test]
fn dispositions_nommees() {
    let dir = fixture();
    let mut h = harness(&dir);
    let tabs = |h: &Harness<'static, App>| -> usize { h.state().layout.dock.as_ref().unwrap().iter_all_tabs().count() };
    let before = tabs(&h);
    {
        let app = h.state_mut();
        let (v, n) = (app.mixer_vertical, app.nav_open);
        assert!(!app.layout.save_named("  ", v, n));
        assert!(app.layout.save_named("Jeu", v, n));
        app.layout.apply(crate::layout::Preset::BigMixer);
    }
    h.run_steps(2);
    assert_ne!(tabs(&h), before);
    h.get_by_label("Docks").click();
    h.run_steps(3);
    if let Some(p) = std::env::var_os("OBS_RS_TEST_SHOT") {
        h.render().unwrap().save(p).unwrap();
    }
    h.get_by_label(&format!("{}  Jeu", egui_phosphor::regular::LAYOUT)).click();
    h.run_steps(3);
    assert_eq!(tabs(&h), before);
    assert_eq!(h.state().layout.named.len(), 1);
}

/// Attend le fichier `ext` d'une « Replay Source » dans `dir`, écrit et
/// fermé.
fn replay_saved(h: &mut Harness<'static, App>, dir: &Path, uuid: &str, ext: &str) -> PathBuf {
    let start = std::time::Instant::now();
    loop {
        h.run_steps(1);
        let done = h.state().video.as_ref().unwrap().replays[uuid].saving == crate::replay_source::Saving::None;
        let f = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == ext));
        if let Some(f) = f.filter(|_| done) {
            return f;
        }
        assert!(start.elapsed().as_secs() < 20, "enregistrement {ext}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Replay Source dans l'application, sur le vrai GPU : le filtre est posé
/// sur une source cachée (rendue quand même), la relecture se charge par
/// raccourci et rejoue le rouge puis le vert, s'arrête sur la fin ; texte
/// écrit, vitesse changée ; le son d'un média repris par le filtre audio et
/// rejoué ; enregistrement dans un fichier ; source désactivée : filtre
/// retiré.
#[test]
fn replay_source_reel() {
    use crate::replay_source as rs;
    use std::time::Duration;
    let dir = fixture();
    let path = dir.join("basic/scenes/Essai.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let carre = "00000000-0000-4000-8000-000000000e91";
    let relecture = "00000000-0000-4000-8000-000000000e92";
    let texte = "00000000-0000-4000-8000-000000000e93";
    let clip = "00000000-0000-4000-8000-000000000e94";
    let son = "00000000-0000-4000-8000-000000000e95";
    let saves = dir.join("relectures");
    std::fs::create_dir_all(&saves).unwrap();
    let saves_s = saves.to_string_lossy().replace('\\', "/");
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Carré", "uuid": carre,
        "id": "color_source", "versioned_id": "color_source_v3",
        "settings": {"color": 0xFF00_00FFu32, "width": 100, "height": 100}}));
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Relecture", "uuid": relecture,
        "id": rs::ID, "versioned_id": rs::ID,
        "settings": {"source": "Carré", "duration": 1000, "end_action": rs::END_ACTION_PAUSE,
            "text_source": "Infos", "text": "%COUNT% %SPEED%", "directory": saves_s}}));
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Infos", "uuid": texte,
        "id": "text_gdiplus", "versioned_id": "text_gdiplus_v3", "settings": {"text": ""}}));
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Clip", "uuid": clip,
        "id": "ffmpeg_source", "versioned_id": "ffmpeg_source", "settings": {"local_file": ""}}));
    json["sources"].as_array_mut().unwrap().push(serde_json::json!({"name": "Son", "uuid": son,
        "id": rs::ID, "versioned_id": rs::ID, "settings": {"source_audio": "Clip", "duration": 1000}}));
    // La relecture est au programme (A) ; le carré n'est que dans C, qui
    // n'est pas affichée.
    json["sources"][0]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Son", "source_uuid": son, "id": 10, "visible": true, "locked": false}));
    json["sources"][0]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Clip", "source_uuid": clip, "id": 12, "visible": true, "locked": false}));
    json["sources"][0]["settings"]["items"].as_array_mut().unwrap().push(
        serde_json::json!({"name": "Relecture", "source_uuid": relecture, "id": 11, "visible": true, "locked": false}),
    );
    json["sources"][2]["settings"]["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name": "Carré", "source_uuid": carre, "id": 3, "visible": true, "locked": false}));
    std::fs::write(&path, json.to_string()).unwrap();
    let mut h = harness(&dir);
    let names: Vec<String> = h.state().hotkeys.hotkeys().into_iter().map(|i| i.name.to_string()).collect();
    for (n, _) in rs::HOTKEYS {
        assert!(names.iter().any(|x| x == n), "raccourci {n}");
    }
    let video = crate::video::Video::new(None);
    let Some(_) = &video else {
        eprintln!("pas de GPU : passé");
        return;
    };
    h.state_mut().video = video;
    let px = |h: &Harness<'static, App>| {
        let (w, _, img) = h.state().video.as_ref().unwrap().read(crate::video::Video::OUTPUT).unwrap();
        let i = (50 * w as usize + 50) * 4;
        [img[i], img[i + 1], img[i + 2]]
    };
    let src = |h: &Harness<'static, App>, uuid: &str| h.state().loaded.as_ref().unwrap().source(uuid).unwrap().clone();
    let run = |h: &mut Harness<'static, App>, ms: u64| {
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    let key = |h: &mut Harness<'static, App>, uuid: &str, index: usize| {
        h.state()
            .hk_queue
            .lock()
            .unwrap()
            .push(crate::scene_hotkeys::Action::SourceSingle { uuid: uuid.to_owned(), index });
        h.run_steps(1);
    };
    run(&mut h, 700);
    // Filtres posés par les sources : rendu sur le carré (réglages
    // repris), audio sur le média.
    let c = src(&h, carre);
    let f = c.filters.iter().find(|f| f.name == "Relecture").expect("filtre posé");
    assert_eq!(f.id, rs::FILTER_ID);
    assert_eq!(f.settings.get_int("duration"), 1000);
    let m = src(&h, clip);
    let fa = m.filters.iter().find(|f| f.name == "Son").expect("filtre audio posé");
    assert_eq!(fa.id, rs::FILTER_AUDIO_ID);
    // Le carré caché a quand même été capturé.
    let frames = rs::find_capture(&f.uuid).map_or(0, |c| c.lock().unwrap().video.len());
    assert!(frames >= 5, "images gardées : {frames}");
    // Le carré passe au vert, puis la relecture se charge.
    h.state_mut().doc.as_mut().unwrap().edit_source_quiet(carre, |s| s.settings.set_int("color", 0xFF00_FF00));
    h.state_mut().refresh();
    run(&mut h, 400);
    key(&mut h, relecture, rs::hk::LOAD);
    run(&mut h, 60);
    assert_eq!(px(&h), [255, 0, 0], "début de la relecture");
    assert_eq!(src(&h, texte).settings.get_string("text"), "1 100.0%");
    run(&mut h, 1600);
    assert_eq!(px(&h), [0, 255, 0], "fin de la relecture");
    assert_eq!(h.state().video.as_ref().unwrap().media_state(relecture), Some(crate::media::MediaState::Ended));
    // Demi-vitesse : le texte suit.
    key(&mut h, relecture, rs::hk::HALF);
    run(&mut h, 50);
    assert_eq!(src(&h, texte).settings.get_string("text"), "1 50.0%");
    // Son : des paquets du média sont gardés puis rejoués par « Son ».
    let feed = crate::audio::feed(clip).expect("voie du média");
    for _ in 0..40 {
        feed.push(vec![vec![0.25f32; 480], vec![-0.25f32; 480]], 48_000);
        h.run_steps(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    let kept = rs::find_capture(&fa.uuid).map_or(0, |c| c.lock().unwrap().audio.len());
    assert!(kept >= 30, "paquets gardés : {kept}");
    key(&mut h, son, rs::hk::LOAD);
    run(&mut h, 300);
    assert_eq!(crate::audio::feed_format(son), Some((48_000, 2)), "son rejoué");
    // Enregistrement de la relecture courante.
    if crate::outputs::bin_dir().is_some() {
        key(&mut h, relecture, rs::hk::SAVE);
        let file = replay_saved(&mut h, &saves, relecture, "flv");
        let size = std::fs::metadata(&file).unwrap().len();
        assert!(size > 1000, "fichier de {size} octets");
        // Première image du fichier : le carré rouge, à sa taille.
        let bin = crate::outputs::bin_dir().unwrap();
        let (w, fh, img) = obs_platform::encode::first_frame(&bin, &file.to_string_lossy()).expect("image");
        assert_eq!((w, fh), (100, 100));
        let p = &img[(50 * 100 + 50) * 4..][..3];
        assert!(p[0] > 230 && p[1] < 30 && p[2] < 30, "{p:?}");
        // Sans perte : UT Video en AVI, image exacte.
        h.state_mut().doc.as_mut().unwrap().edit_source_quiet(relecture, |s| s.settings.set_bool("lossless", true));
        h.state_mut().refresh();
        run(&mut h, 50);
        key(&mut h, relecture, rs::hk::SAVE);
        let avi = replay_saved(&mut h, &saves, relecture, "avi");
        let (_, _, img) = obs_platform::encode::first_frame(&bin, &avi.to_string_lossy()).expect("image");
        let p = &img[(50 * 100 + 50) * 4..][..3];
        assert!(p[0] > 250 && p[1] < 5 && p[2] < 5, "{p:?}");
    }
    // Désactivée : le filtre quitte le carré.
    key(&mut h, relecture, rs::hk::DISABLE);
    run(&mut h, 50);
    assert!(src(&h, carre).filters.iter().all(|f| f.name != "Relecture"), "filtre retiré");
}
