//! Les trois blocs sous l'aperçu : scènes, sources, mixeur audio.

use crate::App;
use crate::audio::{Capture, Strip};
use crate::doc::Move;
use crate::edit::{Cmd, Drag, DropRow, Rename, Tool, autoscroll, item_menu, list_toolbar, rename_widget, scene_menu};
use crate::filters_ui::StripAction;
use crate::item_color::ItemColor;
use crate::model::{self, Loaded};
use crate::theme::*;
use crate::widgets::{
    TICKS_H, TICKS_V, db_text, fader, header, icon_button, meter, meter_extent, row, row_ex, section_box, tile,
};
use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke};
use egui_phosphor::regular as icon;
use obs_scene::SceneItem;
use std::path::PathBuf;

pub fn source_icon(id: &str) -> &'static str {
    match id {
        "scene" => icon::FILM_SLATE,
        "group" => icon::FOLDER,
        "game_capture" => icon::GAME_CONTROLLER,
        "window_capture" => icon::APP_WINDOW,
        "monitor_capture" => icon::MONITOR,
        "browser_source" => icon::GLOBE,
        "image_source" | "slideshow" | "slideshow_v2" => icon::IMAGE,
        "dshow_input" => icon::VIDEO_CAMERA,
        "wasapi_input_capture" => icon::MICROPHONE,
        "wasapi_output_capture" | "wasapi_process_output_capture" => icon::SPEAKER_HIGH,
        "ffmpeg_source" | "vlc_source" => icon::FILM_STRIP,
        "color_source" => icon::PALETTE,
        "text_gdiplus" | "text_ft2_source" => icon::TEXT_T,
        crate::source_clone::ID => icon::COPY,
        // `OBS_ICON_TYPE_COLOR`
        crate::gradient_source::ID => icon::PALETTE,
        // `OBS_ICON_TYPE_MEDIA`
        crate::replay_source::ID => icon::FILM_STRIP,
        // `OBS_ICON_TYPE_COLOR`
        id if crate::stroke_glow::source(id).is_some() => icon::PALETTE,
        crate::downstream_keyer::OUTPUT_ID => icon::STACK_SIMPLE,
        _ => icon::SQUARE,
    }
}

pub(crate) fn filter_label(id: &str) -> &str {
    crate::props_filters::display_name(id)
}

/// Ce que la liste des sources demande à l'application.
#[derive(Default)]
struct SourceActions {
    select: Option<Option<String>>,
    toggle_group: Option<(String, i64)>,
    cmd: Option<Cmd>,
    rename: Option<bool>,
}

/// Un groupe est-il déplié ? (OBS enregistre `collapsed` dans les réglages
/// privés de l'élément ; un clic sur le triangle l'inverse ici.)
fn group_open(item: &SceneItem, toggled: bool) -> bool {
    !item.private_settings.get_bool("collapsed") ^ toggled
}

impl App {
    pub(crate) fn scenes_dock(&mut self, ui: &mut egui::Ui) {
        let current = self.collection.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned());
        let mut choice: Option<PathBuf> = None;
        // Canevas montré : le principal, ou le vertical si la scène
        // affichée est à lui.
        let (shown_canvas, vertical) = match &self.loaded {
            Ok(l) => {
                (l.canvas_of(&self.scene).map(|(c, _)| c.uuid.clone()), l.canvases.first().map(|(c, _)| c.uuid.clone()))
            }
            Err(_) => (None, None),
        };
        let mut show_canvas: Option<Option<String>> = None;
        let mut create_vertical = false;
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            // Le titre est la collection active, comme un menu déroulant.
            let title = current.clone().unwrap_or_else(|| "Scènes".into());
            let resp = ui.add(
                egui::Button::new(
                    RichText::new(format!("{title}  {}", icon::CARET_DOWN)).font(medium(16.0)).color(TITLE()),
                )
                .frame(false),
            );
            egui::Popup::menu(&resp).show(|ui| {
                ui.set_min_width(220.0);
                ui.label(RichText::new("Collections de scènes").small().color(ICON()));
                for (name, path) in &self.collections {
                    let sel = current.as_deref() == Some(name.as_str());
                    let label = if sel { format!("{}  {name}", icon::CHECK) } else { format!("      {name}") };
                    if ui.add(egui::Button::new(label).frame(false)).clicked() {
                        choice = Some(path.clone());
                    }
                }
                if vertical.is_none() {
                    ui.separator();
                    if ui
                        .add(
                            egui::Button::new(format!("{}  Créer le canevas vertical", icon::DEVICE_MOBILE))
                                .frame(false),
                        )
                        .clicked()
                    {
                        create_vertical = true;
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Ok(l) = &self.loaded {
                    let n = l.canvas_of(&self.scene).map_or(l.order.len(), |(_, names)| names.len());
                    ui.label(RichText::new(plural(n, "scène", "scènes")).small().color(ICON()));
                }
            });
        });
        // Horizontal / Vertical : quelles scènes la liste et l'aperçu montrent.
        if let Some(v) = &vertical {
            ui.horizontal(|ui| {
                for (canvas, glyph, text) in
                    [(None, icon::MONITOR, "Horizontal"), (Some(v.clone()), icon::DEVICE_MOBILE, "Vertical")]
                {
                    let on = shown_canvas == canvas;
                    let r = ui.selectable_label(on, format!("{glyph}  {text}"));
                    r.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("Scènes : canevas {text}"))
                    });
                    if r.clicked() && !on {
                        show_canvas = Some(canvas);
                    }
                }
            });
        }
        ui.add_space(4.0);
        if let Some(c) = show_canvas {
            self.run(Cmd::ShowCanvas(c));
        }
        if create_vertical && self.can_edit() {
            self.run(Cmd::AddVerticalCanvas);
        }
        if let Some(p) = choice
            && Some(&p) != self.collection.as_ref()
            && let Some((name, _)) = self.collections.iter().find(|(_, c)| *c == p).cloned()
        {
            self.activate_collection(&crate::manage::Entry { name, path: p });
        }
        let clip = self.clip();
        let Ok(l) = &self.loaded else { return };
        // Une scène qui vient d'être créée passe directement en renommage.
        if let Some(n) = self.start_rename_scene.take()
            && let Some((src, _)) = l.scene(&n)
        {
            self.renaming = Some(Rename { uuid: src.uuid.clone(), text: n, focus: true });
        }
        let mut picked = None;
        let mut go = false;
        let mut cmd = None;
        let mut rename = None;
        let canvas = l.canvas_of(&self.scene);
        let list = canvas.map_or(&l.order, |(_, names)| names);
        let scenes: Vec<(String, String)> =
            list.iter().filter_map(|n| l.scene(n).map(|(s, _)| (n.clone(), s.uuid.clone()))).collect();
        // Au programme : celle que sort le canevas montré.
        let program = canvas.map_or(self.program.clone(), |(c, _)| c.current_scene.clone());
        let (studio, editable) = (self.studio && canvas.is_none(), self.can_edit());
        // `TransitionOnDoubleClick` (Paramètres > Général > Mode studio).
        let double_click = studio && self.general.studio.double_click;
        let (body, mut bar, full) = split_list(ui, "scenes", self.view.toolbars);
        let mut body = body;
        let renaming = &mut self.renaming;
        let current_scene = self.scene.clone();
        let dragging = self.drag.clone().filter(|d| d.list == "scenes");
        let mut rows: Vec<DropRow> = Vec::new();
        let mut new_drag = None;
        let grid = self.view.grid;
        section_scroll(&mut body, "scenes", |ui| {
            if dragging.is_some() {
                autoscroll(ui);
            }
            // Grille : autant de colonnes que de cases de 154 px au plus,
            // qui se partagent la largeur (`recalculateGridSize`).
            let width = ui.available_width();
            let cols = if grid { (width / 154.0).ceil().max(1.0) as usize } else { 1 };
            let tile_size = egui::vec2((width / cols as f32).floor(), 30.0);
            let mut motion = (!grid).then(|| crate::list_motion::ListMotion::begin(ui, "scenes"));
            for chunk in scenes.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    for (name, uuid) in chunk {
                        if let Some(r) = renaming.as_mut().filter(|r| r.uuid == *uuid) {
                            let w = if grid { tile_size.x } else { ui.available_width() };
                            let done = ui
                                .allocate_ui_with_layout(
                                    egui::vec2(w, 28.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| rename_widget(ui, r, 0.0),
                                )
                                .inner;
                            rename = done.or(rename);
                            continue;
                        }
                        let live = *name == program;
                        let held = dragging.as_ref().is_some_and(|d| d.key == *name);
                        let sel = *name == current_scene && !held;
                        let r = if grid {
                            tile(ui, tile_size, sel, name, live, held)
                        } else {
                            let right: Vec<(&str, Color32, &str)> =
                                if live { vec![(icon::BROADCAST, WARNING(), "Scène au programme")] } else { vec![] };
                            match motion.as_mut() {
                                Some(m) => {
                                    m.row(ui, name, sel, |ui| row(ui, sel, 0.0, icon::FILM_SLATE, name, &right, held))
                                }
                                None => row(ui, sel, 0.0, icon::FILM_SLATE, name, &right, held),
                            }
                        };
                        rows.push(DropRow { parent: String::new(), key: name.clone(), rect: r.rect });
                        if editable
                            && r.drag_started()
                            && let Some(p) = r.interact_pointer_pos()
                        {
                            new_drag = Some(Drag {
                                list: "scenes",
                                parent: String::new(),
                                key: name.clone(),
                                label: name.clone(),
                                glyph: icon::FILM_SLATE,
                                grab: p - r.rect.min,
                                width: r.rect.width(),
                                since: std::time::Instant::now(),
                            });
                        }
                        let r = if double_click {
                            r.on_hover_text("Double-clic : transition vers le programme")
                        } else {
                            r
                        };
                        if r.clicked() {
                            picked = Some(name.clone());
                        }
                        if double_click && r.double_clicked() {
                            picked = Some(name.clone());
                            go = true;
                        }
                        if editable {
                            let filters = l.source(uuid).map_or(0, |s| s.filters.len());
                            r.context_menu(|ui| {
                                let names = crate::scene_transition::names(l);
                                let extras = l
                                    .scene(name)
                                    .map(|(s, _)| crate::scene_transition::SceneExtras::of(s, names.clone()))
                                    .unwrap_or(crate::scene_transition::SceneExtras {
                                        names,
                                        transition: String::new(),
                                        duration: 300,
                                        multiview: true,
                                    });
                                scene_menu(ui, name, uuid, &clip, filters, &extras, &mut cmd)
                            });
                        }
                    }
                });
            }
            if let Some(m) = motion {
                m.end(ui);
            }
        });
        if editable {
            let (add, tool) = list_toolbar(&mut bar, true, "scène");
            if add.clicked() {
                cmd = Some(Cmd::AddScene);
            }
            let cur = current_scene.clone();
            cmd = match tool {
                Some(Tool::Remove) => Some(Cmd::RemoveScene(cur)),
                Some(Tool::Properties) => cmd,
                Some(Tool::Up) => Some(Cmd::MoveScene(cur, Move::Up)),
                Some(Tool::Down) => Some(Cmd::MoveScene(cur, Move::Down)),
                None => cmd,
            };
        }
        if let Some(c) = self.finish_drag(&body, "scenes", &rows, new_drag) {
            cmd = Some(c);
        }
        ui.allocate_rect(full, Sense::hover());
        self.rename_result(rename);
        if let Some(s) = picked {
            if s != self.scene {
                self.pick_scene(s);
            }
            if go {
                self.transition();
            }
        }
        if let Some(c) = cmd {
            self.run(c);
        }
    }

    pub(crate) fn sources_dock(&mut self, ui: &mut egui::Ui) {
        let clip = self.clip();
        let Ok(l) = &self.loaded else { return };
        let items = l.scene(&self.scene).map(|(_, s)| s.items.clone()).unwrap_or_default();
        header(ui, "", |ui| {
            ui.label(RichText::new(plural(items.len(), "élément", "éléments")).small().color(ICON()));
        });
        let auto = self.shot.as_ref().and_then(|s| s.select);
        let selected = self.selected.clone();
        let toggled = &self.group_toggled;
        let mut act = SourceActions::default();
        let editable = self.doc.is_some();
        let scene = self.scene.clone();
        let icons = self.view.source_icons;
        let (body, mut bar, full) = split_list(ui, "sources", self.view.toolbars);
        let mut body = body;
        let live_color = self.color_dialog.as_ref().map(|d| (d.scene.as_str(), d.id, d.rgba()));
        let renaming = &mut self.renaming;
        let dragging = self.drag.clone().filter(|d| d.list == "sources");
        let mut rows: Vec<DropRow> = Vec::new();
        let mut new_drag = None;
        section_scroll(&mut body, "sources", |ui| {
            if dragging.is_some() {
                autoscroll(ui);
            }
            if items.is_empty() {
                ui.add_space(8.0);
                let hint = if editable {
                    "   Cette scène est vide : + ajoute une source."
                } else {
                    "   Cette scène est vide."
                };
                ui.label(RichText::new(hint).color(ICON()));
            }
            let mut index = 0;
            let mut motion = crate::list_motion::ListMotion::begin(ui, "sources");
            let mut ctx = RowCtx {
                l,
                icons,
                selected: selected.as_deref(),
                toggled,
                auto,
                editable,
                renaming,
                drag: dragging.as_ref(),
                rows: &mut rows,
                new_drag: &mut new_drag,
                clip: clip.clone(),
                live_color,
                motion: &mut motion,
            };
            for item in items.iter().rev() {
                source_row(ui, &mut ctx, &scene, item, 0.0, &mut index, &mut act);
            }
            motion.end(ui);
        });

        if editable {
            let (add, tool) = list_toolbar(&mut bar, self.selected_item().is_some(), "source");
            // `on_actionAddSource_triggered` : le dialogue « Ajouter une Source ».
            if add.clicked() {
                act.cmd = Some(Cmd::AddSourceDialog);
            }
            if let Some(t) = tool
                && let Some((sc, id, name)) = self.selected_item()
                && let Some(uuid) = self.selected.clone()
            {
                act.cmd = Some(match t {
                    Tool::Remove => Cmd::RemoveItem { scene: sc, id, name },
                    Tool::Properties => Cmd::Properties(uuid),
                    Tool::Up => Cmd::MoveItem { scene: sc, id, to: Move::Up },
                    Tool::Down => Cmd::MoveItem { scene: sc, id, to: Move::Down },
                });
            }
        }
        if let Some(c) = self.finish_drag(&body, "sources", &rows, new_drag) {
            act.cmd = Some(c);
        }
        ui.allocate_rect(full, Sense::hover());
        self.rename_result(act.rename);
        if let Some(s) = act.select {
            self.selected = s;
        }
        if let Some(k) = act.toggle_group
            && !self.group_toggled.remove(&k)
        {
            self.group_toggled.insert(k);
        }
        if let Some(c) = act.cmd {
            self.run(c);
        }
    }

    pub(crate) fn mixer_dock(&mut self, ui: &mut egui::Ui) {
        let vertical = self.mixer_vertical;
        let mix = self.program_mix();
        let transition_ms = self.loaded.as_ref().map_or(300, |l| l.transition_ms.max(0) as u32);
        for s in &mut self.strips {
            s.linked = mix.level(&s.uuid).is_some();
        }
        let fading: Vec<String> = self.fades.iter().map(|f| f.uuid.clone()).collect();
        let program = self.program.clone();
        let strips = &mut self.strips;
        let mut action = None;
        let toolbar = self.view.toolbars;
        let bar_h = if toolbar { 30.0 } else { 0.0 };
        let full = ui.available_rect_before_wrap();
        let body = Rect::from_min_max(full.min, Pos2::new(full.right(), full.bottom() - bar_h));
        let mut b = ui.new_child(egui::UiBuilder::new().id_salt("mixeur-corps").max_rect(body));
        section_box(&mut b, "mixeur", vertical, |ui| {
            if strips.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("   Aucune source audio dans cette scène.").color(ICON()));
                return;
            }
            if vertical {
                let h = ui.available_height();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for strip in strips.iter_mut() {
                        let fade = fading.contains(&strip.uuid);
                        vertical_strip(ui, strip, h, fade, &program, &mut action);
                        let (r, _) = ui.allocate_exact_size(egui::vec2(1.0, h), Sense::hover());
                        ui.painter().rect_filled(r, 0.0, BORDER());
                    }
                });
            } else {
                for strip in strips.iter_mut() {
                    let fade = fading.contains(&strip.uuid);
                    horizontal_strip(ui, strip, fade, &program, &mut action);
                    let y = ui.cursor().top();
                    let x = ui.max_rect().x_range();
                    ui.painter().line_segment([Pos2::new(x.min, y), Pos2::new(x.max, y)], Stroke::new(1.0, BORDER()));
                    ui.add_space(1.0);
                }
            }
        });

        // Barre d'outils du bas, comme celle du mixeur d'OBS : nombre de
        // sources mesurées, bascule verticale / horizontale, menu Options.
        let bar = Rect::from_min_max(Pos2::new(full.left(), body.bottom()), full.max);
        if toolbar {
            ui.painter().line_segment([bar.left_top(), bar.right_top()], Stroke::new(1.0, BORDER()));
        }
        let mut builder = egui::UiBuilder::new()
            .id_salt("mixeur-outils")
            .max_rect(bar.shrink2(egui::vec2(6.0, 2.0)))
            .layout(Layout::left_to_right(Align::Center));
        if !toolbar {
            builder = builder.invisible();
        }
        let mut t = ui.new_child(builder);
        let live = self.strips.iter().filter(|s| s.is_live()).count();
        t.label(RichText::new(format!("{live} mesurée{}", if live > 1 { "s" } else { "" })).small().color(ICON()));
        let mut vertical = self.mixer_vertical;
        t.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let resp = ui.add(egui::Button::new(RichText::new(format!("Options  {}", icon::CARET_DOWN)).small()));
            egui::Popup::menu(&resp).show(|ui| {
                ui.set_min_width(230.0);
                ui.radio_value(&mut vertical, false, "Disposition horizontale");
                ui.radio_value(&mut vertical, true, "Disposition verticale");
                ui.separator();
                if ui.add(egui::Button::new("Propriétés audio avancées…").frame(false)).clicked() {
                    action = Some(StripAction::Advanced);
                }
                // Mixeur lié à la scène : durée du fondu de la scène au programme.
                ui.separator();
                ui.label(RichText::new(format!("Fondu du mixeur de « {program} »")).small().color(ICON()));
                let mut follow = mix.fade_ms.is_none();
                if ui.checkbox(&mut follow, "Durée de la transition").changed() {
                    action = Some(StripAction::Fade(if follow { None } else { Some(transition_ms) }));
                }
                let mut secs = mix.fade_ms.unwrap_or(transition_ms) as f64 / 1000.0;
                let drag = egui::DragValue::new(&mut secs)
                    .range(0.0..=30.0)
                    .speed(0.05)
                    .fixed_decimals(1)
                    .suffix(" s")
                    .custom_formatter(|v, _| format!("{v:.1}").replace('.', ","));
                let r = ui.add_enabled(!follow, drag).on_hover_text("Durée du fondu quand la scène passe au programme");
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, !follow, "Durée du fondu"));
                if r.changed() {
                    action = Some(StripAction::Fade(Some((secs * 1000.0).round() as u32)));
                }
            });
            let (g, tip) = if vertical {
                (icon::ROWS, "Passer à la disposition horizontale")
            } else {
                (icon::COLUMNS, "Passer à la disposition verticale")
            };
            if icon_button(ui, g, ICON(), tip).clicked() {
                vertical = !vertical;
            }
        });
        self.mixer_vertical = vertical;
        ui.allocate_rect(full, Sense::hover());
        if let Some(a) = action {
            self.strip_action(a);
        }
    }
}

/// Ce que toutes les lignes de la liste des sources partagent.
struct RowCtx<'a> {
    l: &'a Loaded,
    /// « Icônes de source » (menu Afficher).
    icons: bool,
    selected: Option<&'a str>,
    toggled: &'a std::collections::HashSet<(String, i64)>,
    auto: Option<usize>,
    editable: bool,
    renaming: &'a mut Option<Rename>,
    drag: Option<&'a Drag>,
    rows: &'a mut Vec<DropRow>,
    new_drag: &'a mut Option<Drag>,
    /// Ce que le presse-papiers permet de coller.
    clip: crate::edit::Clip,
    /// Couleur en cours de choix (scène, élément, RVBA).
    live_color: Option<(&'a str, i64, [u8; 4])>,
    /// Lignes qui glissent en place, sélection qui glisse.
    motion: &'a mut crate::list_motion::ListMotion,
}

/// Une ligne de la liste des sources, puis son contenu (groupe déplié) ou
/// ses filtres (source choisie). `scene` : la scène ou le groupe qui
/// contient l'élément.
fn source_row(
    ui: &mut egui::Ui,
    c: &mut RowCtx<'_>,
    scene: &str,
    item: &SceneItem,
    indent: f32,
    index: &mut usize,
    act: &mut SourceActions,
) {
    let l = c.l;
    let src = l.source(&item.source_uuid);
    let id = src.map_or("", |s| s.id.as_str());
    if let Some(r) = c.renaming.as_mut().filter(|r| r.uuid == item.source_uuid) {
        act.rename = rename_widget(ui, r, indent).or(act.rename);
        *index += 1;
        return;
    }
    let mut right: Vec<(&str, Color32, &str)> = Vec::new();
    if let Some((g, tip)) = crate::selective::badge(item) {
        right.push((g, ICON(), tip));
    }
    if src.is_some_and(|s| !s.filters.is_empty()) {
        right.push((icon::FUNNEL, ICON(), "A des filtres"));
    }
    let lock_at = right.len();
    right.push(if item.locked {
        (icon::LOCK_SIMPLE, ICON(), "Verrouillé (cliquer pour déverrouiller)")
    } else {
        (icon::LOCK_SIMPLE_OPEN, BUTTON(), "Verrouiller")
    });
    let eye_at = right.len();
    right.push(if item.visible {
        (icon::EYE, ICON(), "Visible (cliquer pour masquer)")
    } else {
        (icon::EYE_SLASH, ICON(), "Masqué (cliquer pour afficher)")
    });
    let key = (item.source_uuid.clone(), item.id);
    let open = item.is_group.then(|| group_open(item, c.toggled.contains(&key)));
    let key_s = item.id.to_string();
    let held = c.drag.is_some_and(|d| d.parent == scene && d.key == key_s);
    let sel = src.is_some_and(|s| c.selected == Some(s.uuid.as_str())) && !held;
    let glyph = if c.icons { source_icon(id) } else { "" };
    let color = match c.live_color {
        Some((s, i, rgba)) if s == scene && i == item.id => ItemColor::Custom(Some(rgba)),
        _ => ItemColor::of(item),
    };
    // Le fond de couleur passe sous la ligne (survol et sélection dessus).
    let under = ui.painter().add(egui::Shape::Noop);
    let dim = !item.visible || held;
    let (r, caret, clicked) = c.motion.row(ui, &format!("{scene}/{}", item.id), sel, |ui| {
        row_ex(ui, sel, indent, open, glyph, &item.name, &right, dim)
    });
    if let Some(fill) = color.fill() {
        ui.painter().set(under, egui::Shape::rect_filled(r.rect, 2.0, fill));
    }
    c.rows.push(DropRow { parent: scene.to_owned(), key: key_s.clone(), rect: r.rect });
    if c.editable
        && r.drag_started()
        && let Some(p) = r.interact_pointer_pos()
    {
        *c.new_drag = Some(Drag {
            list: "sources",
            parent: scene.to_owned(),
            key: key_s,
            label: item.name.clone(),
            glyph: source_icon(id),
            grab: p - r.rect.min,
            width: r.rect.width(),
            since: std::time::Instant::now(),
        });
    }
    let r = r.on_hover_text(model::type_label(id));
    let pick = c.auto == Some(*index) && c.selected.is_none() && act.select.is_none();
    *index += 1;
    if caret {
        act.toggle_group = Some(key);
    } else if c.editable && clicked == Some(eye_at) {
        act.cmd = Some(Cmd::Visible { scene: scene.to_owned(), id: item.id, on: !item.visible });
    } else if c.editable && clicked == Some(lock_at) {
        act.cmd = Some(Cmd::Locked { scene: scene.to_owned(), id: item.id, on: !item.locked });
    } else if (r.clicked() || pick)
        && let Some(s) = src
    {
        act.select = Some(if sel { None } else { Some(s.uuid.clone()) });
    }
    if c.editable {
        r.context_menu(|ui| {
            item_menu(
                ui,
                scene,
                item.id,
                &item.name,
                &item.source_uuid,
                item.visible,
                item.locked,
                (item.is_group, item.in_group),
                color,
                src.map(|s| (item, s, crate::item_transition::frontend_ms(l.transition_ms))),
                &c.clip,
                c.l.source(&item.source_uuid).map_or(0, |s| s.filters.len()),
                &mut act.cmd,
            )
        });
        // Double-clic : propriétés, comme OBS (F2 renomme).
        if r.double_clicked() {
            act.cmd = Some(Cmd::Properties(item.source_uuid.clone()));
        }
    }
    if open == Some(true)
        && let Some((_, group)) = l.scene_or_group(&item.name)
    {
        for child in group.items.iter().rev() {
            source_row(ui, c, &item.name, child, indent + 22.0, index, act);
        }
    }
    // Les filtres de la source choisie, en retrait dessous.
    if sel && let Some(s) = src {
        for f in &s.filters {
            let right: Vec<(&str, Color32, &str)> =
                if f.enabled { vec![] } else { vec![(icon::PROHIBIT, ICON(), "Désactivé")] };
            c.motion
                .row(ui, &format!("filtre/{}/{}", s.uuid, f.name), false, |ui| {
                    row(ui, false, indent + 22.0, icon::SLIDERS_HORIZONTAL, &f.name, &right, !f.enabled)
                })
                .on_hover_text(filter_label(&f.id));
        }
    }
}

/// Corps d'une liste et barre d'outils du bas (30 px), comme les blocs
/// Scènes et Sources d'OBS.
/// `toolbar` faux : barre masquée (« Barres d'outils des Docks »).
fn split_list(ui: &mut egui::Ui, id: &str, toolbar: bool) -> (egui::Ui, egui::Ui, Rect) {
    let bar_h = if toolbar { 30.0 } else { 0.0 };
    let full = ui.available_rect_before_wrap();
    let body = Rect::from_min_max(full.min, Pos2::new(full.right(), full.bottom() - bar_h));
    let b = ui.new_child(egui::UiBuilder::new().id_salt((id, "corps")).max_rect(body));
    let bar = Rect::from_min_max(Pos2::new(full.left(), body.bottom()), full.max);
    if toolbar {
        ui.painter().line_segment([bar.left_top(), bar.right_top()], Stroke::new(1.0, BORDER()));
    }
    let mut builder = egui::UiBuilder::new()
        .id_salt((id, "outils"))
        .max_rect(bar.shrink2(egui::vec2(2.0, 1.0)))
        .layout(Layout::left_to_right(Align::Center));
    if !toolbar {
        builder = builder.invisible();
    }
    let t = ui.new_child(builder);
    (b, t, full)
}

fn section_scroll(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    section_box(ui, id, false, add);
}

/// État de la tranche : texte d'aide et couleur du point.
fn status(strip: &Strip) -> (String, Color32) {
    let text = match &strip.capture {
        Capture::Live { rate, channels } => format!(
            "Mesuré en direct : {} kHz, {channels} canal{}",
            rate / 1000,
            if *channels > 1 { "aux" } else { "" }
        ),
        Capture::NotPorted(what) => format!("Pas encore de moteur pour : {what}"),
        Capture::Waiting(what) => format!("Aucun son reçu ({what})"),
        Capture::Failed(e) => format!("Périphérique : {e}"),
    };
    let mut text =
        if strip.global { format!("{text}\nPériphérique global : présent dans toutes les scènes") } else { text };
    let (applied, skipped) = strip.filter_lists();
    if !applied.is_empty() {
        text.push_str(&format!("\nFiltres appliqués avant le vumètre : {}", applied.join(", ")));
    }
    if !skipped.is_empty() {
        text.push_str(&format!("\nFiltres ignorés : {}", skipped.join(", ")));
    }
    let dot = match strip.capture {
        Capture::Live { .. } => METER_GREEN(),
        Capture::NotPorted(_) | Capture::Waiting(_) => BUTTON(),
        Capture::Failed(_) => INFO(),
    };
    (text, dot)
}

fn volume_tip(strip: &Strip) -> String {
    format!("Volume : {} (molette pour ajuster)", db_text(strip.fader.db()))
}

/// Lier la source au mixeur de la scène au programme : la scène retient
/// son volume et y revient en fondu quand elle repasse au programme.
fn link_button(ui: &mut egui::Ui, strip: &Strip, fading: bool, program: &str, action: &mut Option<StripAction>) {
    let (g, c, tip) = if strip.linked {
        (
            icon::LINK_SIMPLE,
            if fading { ACCENT_LIGHT() } else { ACCENT() },
            format!("Lié au mixeur de « {program} » : son volume y est retenu (cliquer pour délier)"),
        )
    } else {
        (
            icon::LINK_SIMPLE_BREAK,
            ICON(),
            format!("Lier au mixeur de « {program} » : la scène retiendra ce volume et y reviendra en fondu"),
        )
    };
    let r = icon_button(ui, g, c, &tip);
    r.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, strip.linked, format!("Lier {}", strip.name))
    });
    if r.clicked() {
        *action = Some(StripAction::Link(strip.uuid.clone()));
    }
}

fn mute_button(ui: &mut egui::Ui, strip: &mut Strip) {
    let (g, c, tip) = if strip.muted {
        (icon::SPEAKER_SIMPLE_SLASH, WARNING(), "Rétablir le son")
    } else {
        (icon::SPEAKER_SIMPLE_HIGH, ICON(), "Couper le son")
    };
    if icon_button(ui, g, c, tip).clicked() {
        let m = !strip.muted;
        strip.set_muted(m);
    }
}

/// Étiquette de catégorie d'OBS 32 au-dessus de la tranche : « Global »
/// pour un périphérique global, « Actif » pour une source de la scène.
fn category(p: &egui::Painter, rect: Rect, strip: &Strip) {
    let (text, bg, fg) = if strip.global { ("Global", BLUE5(), TITLE()) } else { ("Actif", BLUE6(), ACCENT_LIGHT()) };
    p.rect_filled(rect, 2.0, bg);
    p.text(rect.center(), Align2::CENTER_CENTER, text, medium(10.0), fg);
}

/// Nom de la tranche avec sa flèche : ouvre le menu (filtres, propriétés).
fn name_button(ui: &mut egui::Ui, rect: Rect, strip: &Strip, action: &mut Option<StripAction>) {
    let (tip, _) = status(strip);
    let resp = ui.interact(rect, ui.scope_id().with(("nom", &strip.uuid)), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect(rect, 3.0, HOVER_BG(), Stroke::new(1.0, ACCENT()), egui::StrokeKind::Inside);
    }
    let color = if strip.muted || !strip.is_live() { ICON() } else { TITLE() };
    let caret = Rect::from_min_max(Pos2::new(rect.right() - 14.0, rect.top()), rect.right_bottom());
    p.text(caret.center(), Align2::CENTER_CENTER, icon::CARET_DOWN, FontId::proportional(10.0), PARAGRAPH());
    let clip = Rect::from_min_max(rect.min + egui::vec2(4.0, 0.0), Pos2::new(caret.left(), rect.bottom()));
    let g = egui::translate::untranslated(|| p.layout_no_wrap(strip.name.clone(), text_font(11.0), color));
    p.with_clip_rect(clip).galley(Pos2::new(clip.left(), rect.center().y - g.size().y / 2.0), g, color);
    let resp = resp.on_hover_text(format!("{}\n{tip}", strip.name)).on_hover_cursor(egui::CursorIcon::PointingHand);
    crate::filters_ui::strip_menu(&resp, &strip.uuid, action);
}

/// Tranche horizontale : catégorie, nom et volume, vumètre gradué,
/// curseur et sourdine.
fn horizontal_strip(
    ui: &mut egui::Ui,
    strip: &mut Strip,
    fading: bool,
    program: &str,
    action: &mut Option<StripAction>,
) {
    egui::Frame::new().inner_margin(Margin { left: 8, right: 10, top: 6, bottom: 4 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), Sense::hover());
        category(ui.painter(), Rect::from_min_size(row.min + egui::vec2(0.0, 2.0), egui::vec2(52.0, 16.0)), strip);
        let name = Rect::from_min_max(row.min + egui::vec2(58.0, 0.0), Pos2::new(row.right() - 70.0, row.bottom()));
        name_button(ui, name, strip, action);
        ui.painter().text(
            Pos2::new(row.right(), row.center().y),
            Align2::RIGHT_CENTER,
            db_text(strip.fader.db()),
            text_font(11.0),
            ICON(),
        );
        ui.add_space(2.0);
        let n = strip.channels.max(1);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width() - 4.0, meter_extent(n) + TICKS_H), Sense::hover());
        meter(ui.painter(), rect, &strip.display, n, strip.muted, false, true);
        ui.horizontal(|ui| {
            let w = ui.available_width() - 66.0;
            let tip = volume_tip(strip);
            if let Some(def) = fader(ui, strip.fader.deflection(), egui::vec2(w, 22.0), strip.muted, false, &tip) {
                strip.set_deflection(def);
            }
            link_button(ui, strip, fading, program, action);
            mute_button(ui, strip);
        });
    });
}

/// Tranche verticale (mixeur vertical d'OBS) : catégorie, nom, volume,
/// curseur et vumètre gradué côte à côte, sourdine en bas.
fn vertical_strip(
    ui: &mut egui::Ui,
    strip: &mut Strip,
    height: f32,
    fading: bool,
    program: &str,
    action: &mut Option<StripAction>,
) {
    let width = 86.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let p = ui.painter().clone();
    if !strip.is_live() {
        // Tranche sans moteur : fond « inactif » d'OBS (grey7).
        p.rect_filled(rect, 0.0, BACKGROUND());
    }
    category(&p, Rect::from_min_size(rect.min + egui::vec2(2.0, 2.0), egui::vec2(width - 4.0, 15.0)), strip);
    name_button(
        ui,
        Rect::from_min_size(rect.min + egui::vec2(2.0, 20.0), egui::vec2(width - 4.0, 18.0)),
        strip,
        action,
    );
    p.text(
        Pos2::new(rect.left() + 8.0, rect.top() + 47.0),
        Align2::LEFT_CENTER,
        db_text(strip.fader.db()),
        text_font(11.0),
        ICON(),
    );

    // Curseur à gauche, vumètre gradué à droite, comme dans OBS.
    let n = strip.channels.max(1);
    let top = rect.top() + 58.0;
    let bottom = rect.bottom() - 34.0;
    if bottom - top > 40.0 {
        let fr = Rect::from_min_max(Pos2::new(rect.left() + 6.0, top), Pos2::new(rect.left() + 26.0, bottom));
        let tip = volume_tip(strip);
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("fader", &strip.uuid)).max_rect(fr));
        if let Some(def) = fader(&mut child, strip.fader.deflection(), fr.size(), strip.muted, true, &tip) {
            strip.set_deflection(def);
        }
        let meter_w = meter_extent(n) + TICKS_V;
        let mr = Rect::from_min_max(Pos2::new(fr.right() + 6.0, top), Pos2::new(fr.right() + 6.0 + meter_w, bottom));
        meter(&p, mr, &strip.display, n, strip.muted, true, true);
    }

    // Sourdine et lien au mixeur de la scène.
    let br = Rect::from_center_size(Pos2::new(rect.left() + 22.0, rect.bottom() - 16.0), egui::vec2(28.0, 28.0));
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("muet", &strip.uuid)).max_rect(br));
    mute_button(&mut child, strip);
    let lr = br.translate(egui::vec2(32.0, 0.0));
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("lien", &strip.uuid)).max_rect(lr));
    link_button(&mut child, strip, fading, program, action);
}

impl App {
    /// Bouton des repères de l'enregistrement : un clic marque l'instant,
    /// un clic droit propose les repères nommés.
    fn marker_button(&mut self, ui: &mut egui::Ui, rect: egui::Rect, paused: bool) {
        let hint = "Ajouter un repère (clic droit : repères nommés)";
        let b = ui.add_enabled_ui(!paused, |ui| ui.put(rect, egui::Button::new(icon::BOOKMARK_SIMPLE))).inner;
        let b = crate::widgets::named(b, "Ajouter un repère").on_hover_text(hint);
        if b.clicked() {
            self.add_marker(None);
        }
        b.context_menu(|ui| {
            for i in 0..self.markers.names.len() {
                let name = self.markers.name(i);
                if ui.button(egui::translate::untranslated(|| RichText::new(&name))).clicked() {
                    self.add_marker(Some(&name));
                    ui.close();
                }
            }
        });
    }

    /// Dock « Commandes », comme celui d'OBS.
    pub(crate) fn controls_dock(&mut self, ui: &mut egui::Ui) {
        use crate::widgets::{Tone, command, named};
        egui::Frame::new().inner_margin(Margin::same(6)).show(ui, |ui| {
            // Texte des boutons centré, comme dans OBS.
            ui.vertical_centered(|ui| {
                let w = ui.available_width();
                let size = egui::vec2(w, 30.0);
                self.stream_button(ui, size);
                self.youtube_button(ui, size);
                // « Démarrer l'enregistrement », coché pendant l'enregistrement,
                // et le bouton de pause à côté quand la sortie le permet.
                let active = self.recording_active();
                let pausable = self.rec_ui.rec.as_ref().is_some_and(|r| r.plan.pausable);
                let paused = self.rec_ui.rec.as_ref().is_some_and(|r| r.is_paused());
                // Rangée de la largeur des autres boutons : le bouton principal,
                // puis la pause et les repères collés à droite.
                let (row, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                let (side, gap) = (32.0, 4.0);
                let sides = f32::from(u8::from(pausable) + u8::from(active));
                let main =
                    egui::Rect::from_min_size(row.min, egui::vec2(row.width() - sides * (side + gap), row.height()));
                let place = |rank: f32| {
                    let x = main.right() + gap + rank * (side + gap);
                    egui::Rect::from_min_size(egui::pos2(x, row.top()), egui::vec2(side, row.height()))
                };
                let label = if active { "Arrêter l'enregistrement" } else { "Démarrer l'enregistrement" };
                let b = command(ui, label, icon::RECORD, if active { Tone::Live } else { Tone::Idle });
                if named(ui.put(main, b), label).on_hover_text(label).clicked() {
                    self.record_clicked();
                }
                if pausable {
                    let (glyph, hint) = if paused {
                        (icon::PLAY, "Reprendre l'enregistrement")
                    } else {
                        (icon::PAUSE, "Mettre en pause l'enregistrement")
                    };
                    if ui.put(place(0.0), egui::Button::new(glyph)).on_hover_text(hint).clicked() {
                        self.toggle_pause();
                    }
                }
                if active {
                    self.marker_button(ui, place(f32::from(u8::from(pausable))), paused);
                }
                self.replay_row(ui, size);
                self.vcam_row(ui, size);
                // Bouton coché en bleu, comme `QPushButton:checked` d'OBS.
                let studio = command(ui, "Mode studio", icon::COLUMNS, if self.studio { Tone::On } else { Tone::Idle });
                if named(ui.add_sized(size, studio), "Mode studio").clicked() {
                    let on = !self.studio;
                    self.set_studio(on);
                }
                let b = command(ui, "Paramètres", icon::GEAR_SIX, Tone::Idle);
                if named(ui.add_sized(size, b), "Paramètres").clicked() {
                    self.page = crate::Page::Settings;
                }
                let b = command(ui, "Statistiques", icon::CHART_LINE, Tone::Idle);
                if named(ui.add_sized(size, b), "Statistiques").on_hover_text("Ouvre le bloc Statistiques").clicked() {
                    self.layout.show(crate::layout::Dock::Stats);
                }
            });
        });
    }
}

/// « 1 scène », « 3 scènes ».
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n > 1 { many } else { one })
}
