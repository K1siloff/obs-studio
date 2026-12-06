//! Captures d'écran d'OBS (`OBSBasic::Screenshot`, `ScreenshotObj`) : l'image
//! du programme à la taille du canevas, ou une source ou une scène rendue
//! seule à sa taille, enregistrée en PNG dans le dossier des
//! enregistrements.

use crate::App;

/// Capture en cours d'écriture : fil, chemin.
pub(crate) type ShotJob = (std::thread::JoinHandle<Result<(), String>>, String);

/// `ScreenshotObj::Save` : dossier et nom du fichier d'après le profil
/// (dossier de la sortie simple ou avancée, format des noms,
/// « FileNameWithoutSpace » de la sortie simple, écrasement).
pub(crate) fn shot_path(c: &obs_config::Config, names: &crate::rec_names::NameInfo) -> Option<String> {
    let advanced = c.get_string("Output", "Mode") == Some("Advanced");
    let path = if !advanced {
        c.get_string("SimpleOutput", "FilePath")
    } else if c.get_string("AdvOut", "RecType").unwrap_or("Standard") != "Standard" {
        c.get_string("AdvOut", "FFFilePath")
    } else {
        c.get_string("AdvOut", "RecFilePath")
    }
    .unwrap_or_default();
    let no_space = c.get_bool("SimpleOutput", "FileNameWithoutSpace");
    let format = c.get_string("Output", "FilenameFormatting").unwrap_or("%CCYY-%MM-%DD %hh-%mm-%ss");
    let overwrite = c.get_bool("Output", "OverwriteIfExists");
    let name = crate::rec_names::format_string(format, "Screenshot", "");
    crate::rec_names::output_filename(path, "png", no_space, overwrite, &name, names)
}

/// RGBA relu en RGB (`QImage::Format_RGBX8888` : l'alpha est ignoré),
/// écrit en PNG.
pub(crate) fn save_png(rgba: &[u8], width: u32, height: u32, path: &str) -> Result<(), String> {
    let rgb: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let img = image::RgbImage::from_raw(width, height, rgb).ok_or("image incomplète")?;
    img.save_with_format(path, image::ImageFormat::Png).map_err(|e| e.to_string())
}

impl App {
    /// `OBSBasic::Screenshot` de la sortie : rendu du programme
    /// (`obs_render_main_texture`), puis écriture dans un fil.
    pub(crate) fn screenshot(&mut self) {
        self.screenshot_of(None);
    }

    /// `ScreenshotSelectedSource` : la source de l'élément choisi.
    pub(crate) fn screenshot_selected(&mut self) {
        match self.selected_item().and_then(|_| self.selected.clone()) {
            Some(uuid) => self.screenshot_of(Some(&uuid)),
            None => log::info!("Could not take a source screenshot: no source selected"),
        }
    }

    /// `OBSBasic::Screenshot(source)` : le programme (`None`), ou une
    /// source ou une scène rendue seule à sa taille
    /// (`obs_source_get_width`).
    pub(crate) fn screenshot_of(&mut self, source: Option<&str>) {
        if self.shot_job.is_some() {
            log::warn!("Cannot take new screenshot, screenshot currently in progress");
            return;
        }
        // `renderScreenshot` : taille, rendu et relecture, puis `Save`.
        let (Ok(l), Some(v)) = (&self.loaded, self.video.as_mut()) else { return };
        let (cx, cy, rgba) = match source {
            None if l.base.width > 0 && l.base.height > 0 => (l.base.width, l.base.height, v.program_image(l)),
            None => (0, 0, Vec::new()),
            Some(uuid) => v.source_rgba(l, uuid).unwrap_or_default(),
        };
        if cx == 0 || cy == 0 {
            log::warn!("Cannot render source, invalid target size");
            return;
        }
        let Some(ini) = self.profile_ini() else { return };
        let Ok(c) = obs_config::Config::open(&ini, obs_config::OpenType::Existing) else { return };
        let fps = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
        let Ok(canvas) = crate::outputs::Canvas::load(&c, fps) else { return };
        let Some(path) = shot_path(&c, &canvas.names()) else {
            self.notify("Chemin de fichier invalide : le dossier des enregistrements n'existe pas.");
            return;
        };
        let p = path.clone();
        let job = std::thread::Builder::new()
            .name("screenshot".into())
            .spawn(move || save_png(&rgba, cx, cy, &p))
            .map_err(|e| e.to_string());
        match job {
            Ok(h) => self.shot_job = Some((h, path)),
            Err(e) => log::warn!("Screenshot: {e}"),
        }
    }

    /// `~ScreenshotObj` : une fois le fichier écrit, message dans la barre
    /// d'état et `OBS_FRONTEND_EVENT_SCREENSHOT_TAKEN`.
    pub(crate) fn poll_screenshot(&mut self) {
        if !self.shot_job.as_ref().is_some_and(|(h, _)| h.is_finished()) {
            return;
        }
        let Some((h, path)) = self.shot_job.take() else { return };
        match h.join() {
            Ok(Ok(())) => log::info!("Saved screenshot to '{path}'"),
            Ok(Err(e)) => log::warn!("Screenshot: {e}"),
            Err(_) => log::warn!("Screenshot: le fil d'écriture s'est arrêté"),
        }
        self.notify(format!("Capture d'écran sauvegardée dans '{path}'"));
        self.last_screenshot = Some(path.clone());
        self.scripts_event(crate::scripting_lua::event("SCREENSHOT_TAKEN"));
        if self.ws.is_some() {
            self.ws_out.push((
                crate::ws_server::sub::UI,
                "ScreenshotSaved",
                serde_json::json!({"savedScreenshotPath": path}),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dossier de la sortie simple, préfixe « Screenshot », extension png ;
    /// sortie avancée : dossier de l'enregistrement standard ou FFmpeg.
    #[test]
    fn chemin_de_la_capture() {
        let dir = std::env::temp_dir().join(format!("obs-rs-shot-{}", std::process::id()));
        let ff = dir.join("ff");
        std::fs::create_dir_all(&ff).unwrap();
        let names = crate::rec_names::NameInfo {
            fps: (30, 1),
            base: (1920, 1080),
            output: (1920, 1080),
            format: "NV12".into(),
        };
        let d = dir.to_string_lossy().replace('\\', "/");
        let text = format!(
            "[Output]\nMode=Simple\nFilenameFormatting=Image %CCYY\n[SimpleOutput]\nFilePath={d}\n[AdvOut]\nRecType=FFmpeg\nFFFilePath={d}/ff\n"
        );
        let ini = dir.join("basic.ini");
        std::fs::write(&ini, &text).unwrap();
        let c = obs_config::Config::open(&ini, obs_config::OpenType::Existing).unwrap();
        let p = shot_path(&c, &names).unwrap();
        let year = chrono::Local::now().format("%Y").to_string();
        assert_eq!(p, format!("{d}/Screenshot Image {year}.png"));
        std::fs::write(&ini, text.replace("Mode=Simple", "Mode=Advanced")).unwrap();
        let c = obs_config::Config::open(&ini, obs_config::OpenType::Existing).unwrap();
        assert_eq!(shot_path(&c, &names).unwrap(), format!("{d}/ff/Screenshot Image {year}.png"));
        // L'image écrite se relit : RGB, alpha ignoré.
        let out = dir.join("x.png");
        save_png(&[255, 0, 0, 0, 0, 255, 0, 255], 2, 1, out.to_str().unwrap()).unwrap();
        let img = image::open(&out).unwrap().to_rgb8();
        assert_eq!(img.get_pixel(0, 0).0, [255, 0, 0]);
        assert_eq!(img.get_pixel(1, 0).0, [0, 255, 0]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
