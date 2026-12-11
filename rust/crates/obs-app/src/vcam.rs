//! Caméra virtuelle (`virtualcam.c` de win-dshow, `OBSBasic_VirtualCam.cpp`,
//! `BasicOutputHandler::StartVirtualCam`) : l'image du programme, de
//! l'aperçu, d'une scène ou d'une source, à la taille de sortie, convertie
//! en NV12 et écrite dans la file que lit le filtre DirectShow « OBS
//! Virtual Camera ».

use crate::outputs::FramePump;
use obs_data::Data;
use obs_platform::encode::ColorSpace;
use std::sync::Arc;
#[cfg(not(test))]
use std::sync::atomic::AtomicU8;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;
use std::time::Instant;

/// `enum VCamOutputType` (valeurs écrites dans la collection).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VCamType {
    Invalid = 0,
    Scene = 1,
    Source = 2,
    #[default]
    Program = 3,
    Preview = 4,
}

impl VCamType {
    fn of(v: i64) -> Self {
        match v {
            1 => Self::Scene,
            2 => Self::Source,
            3 => Self::Program,
            4 => Self::Preview,
            _ => Self::Invalid,
        }
    }

    /// Libellé de la liste « Type de sortie ».
    pub fn label(self) -> &'static str {
        match self {
            Self::Program | Self::Invalid => "Programme (par défaut)",
            Self::Preview => "Aperçu",
            Self::Scene => "Scène",
            Self::Source => "Source",
        }
    }
}

/// `struct VCamConfig`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct VCamConfig {
    pub kind: VCamType,
    pub scene: String,
    pub source: String,
}

impl VCamConfig {
    /// Lecture de « virtual-camera » (`LoadData`) : `type2`, puis l'ancien
    /// `type`, puis `internal` (0 programme, 1 aperçu).
    pub fn load(coll: &Data) -> Self {
        let Some(obj) = coll.get_obj("virtual-camera") else { return Self::default() };
        let mut kind = VCamType::of(obj.get_int("type2"));
        if kind == VCamType::Invalid {
            kind = VCamType::of(obj.get_int("type"));
        }
        if kind == VCamType::Invalid {
            kind = match obj.get_int("internal") {
                0 => VCamType::Program,
                1 => VCamType::Preview,
                _ => VCamType::Invalid,
            };
        }
        Self { kind, scene: obj.get_string("scene").to_owned(), source: obj.get_string("source").to_owned() }
    }

    /// Objet écrit à chaque enregistrement (`SaveProjectNow`).
    pub fn to_data(&self) -> Data {
        let mut d = Data::new();
        d.set_int("type2", self.kind as i64);
        match self.kind {
            VCamType::Scene => d.set_string("scene", &self.scene),
            VCamType::Source => d.set_string("source", &self.source),
            _ => {}
        }
        d
    }

    /// `log_vcam_changed`.
    pub fn log(&self, starting: bool) {
        let action = if starting { "Starting" } else { "Changing" };
        match self.kind {
            VCamType::Invalid => {}
            VCamType::Program => log::info!("{action} Virtual Camera output to Program"),
            VCamType::Preview => log::info!("{action} Virtual Camera output to Preview"),
            VCamType::Scene => log::info!("{action} Virtual Camera output to Scene : {}", self.scene),
            VCamType::Source => log::info!("{action} Virtual Camera output to Source : {}", self.source),
        }
    }
}

/// `vcamEnabled` : la sortie existe quand le filtre DirectShow est
/// inscrit (vérifié une fois, comme au démarrage d'OBS). 0 inconnu,
/// 1 non, 2 oui.
#[cfg(not(test))]
static ENABLED: AtomicU8 = AtomicU8::new(0);

#[cfg(not(test))]
pub fn enabled() -> bool {
    match ENABLED.load(Ordering::Relaxed) {
        0 => {
            let on = obs_platform::vcam::installed();
            ENABLED.store(if on { 2 } else { 1 }, Ordering::Relaxed);
            on
        }
        v => v == 2,
    }
}

// Les tests ne dépendent pas de la machine : chacun l'active pour son
// propre fil (`set_enabled`).
#[cfg(test)]
thread_local! {
    static TEST_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub fn enabled() -> bool {
    TEST_ENABLED.with(|c| c.get())
}

#[cfg(test)]
pub fn set_enabled(on: bool) {
    TEST_ENABLED.with(|c| c.set(on));
}

/// Lignes Y, U, V de la conversion RGB → YUV 8 bits d'OBS
/// (`video_format_get_parameters_for_format` inversée, `color_vec0..2`) :
/// coefficients R, G, B et décalage, pour des valeurs entre 0 et 1.
pub fn yuv_rows(color: ColorSpace, full: bool) -> [[f32; 4]; 3] {
    let (kb, kr) = match color {
        ColorSpace::Bt601 => (0.114f64, 0.299f64),
        ColorSpace::Bt709 | ColorSpace::Srgb => (0.0722, 0.2126),
    };
    let kg = 1.0 - kb - kr;
    // Plages 8 bits : luminance 16..235, chroma 16..240 ; pleine 0..255.
    let (ys, y0, cs) = if full { (1.0, 0.0, 127.5 / 255.0) } else { (219.0 / 255.0, 16.0 / 255.0, 112.0 / 255.0) };
    let c0 = 128.0 / 255.0;
    let r = |v: [f64; 4]| v.map(|x| x as f32);
    [
        r([kr * ys, kg * ys, kb * ys, y0]),
        r([-kr * cs / (1.0 - kb), -kg * cs / (1.0 - kb), cs, c0]),
        r([cs, -kg * cs / (1.0 - kr), -kb * cs / (1.0 - kr), c0]),
    ]
}

/// Valeur d'un plan R8 / RG8 (arrondi au plus proche du GPU).
fn unorm(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// `NV12_Y` puis `NV12_UV` de `format_conversion.effect` : luminance par
/// pixel ; chroma « à gauche » (`VSTexPos_Left`, `PS_UV_Wide`), moyenne
/// de deux échantillons bilinéaires aux colonnes 2j−½ et 2j+½ entre les
/// lignes 2i et 2i+1, bords répétés.
pub fn rgba_to_nv12(rgba: &[u8], w: u32, h: u32, rows: &[[f32; 4]; 3]) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let (cw, ch) = (w / 2, h / 2);
    let mut out = vec![0u8; w * h + w * ch];
    let px = |x: usize, y: usize| -> [f32; 3] {
        let i = (y.min(h - 1) * w + x.min(w - 1)) * 4;
        [rgba[i] as f32 / 255.0, rgba[i + 1] as f32 / 255.0, rgba[i + 2] as f32 / 255.0]
    };
    let dot = |r: &[f32; 4], c: [f32; 3]| r[0] * c[0] + r[1] * c[1] + r[2] * c[2] + r[3];
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = unorm(dot(&rows[0], px(x, y)));
        }
    }
    let uv = &mut out[w * h..];
    for i in 0..ch {
        for j in 0..cw {
            let mut acc = [0f32; 3];
            for yy in [2 * i, 2 * i + 1] {
                let left = 2 * j;
                let cols = [left.saturating_sub(1), left, left, left + 1];
                for x in cols {
                    let p = px(x, yy);
                    for k in 0..3 {
                        acc[k] += p[k] * 0.125;
                    }
                }
            }
            uv[i * w + 2 * j] = unorm(dot(&rows[1], acc));
            uv[i * w + 2 * j + 1] = unorm(dot(&rows[2], acc));
        }
    }
    out
}

/// Espace et plage de la file : NV12 en plage limitée, dans l'espace du
/// profil, ou en 709 quand OBS passe par son convertisseur (format ou
/// plage du profil différents, `video_input_init`).
pub fn queue_color(canvas: &crate::outputs::Canvas) -> (ColorSpace, bool) {
    if canvas.format == "NV12" && !canvas.full_range { (canvas.color, false) } else { (ColorSpace::Bt709, false) }
}

/// Compteurs de la sortie.
#[derive(Default)]
pub struct VcStats {
    pub frames: AtomicU64,
    pub lagged: AtomicU64,
    pub skipped: AtomicU64,
}

/// Sortie en cours (`virtualcam_output`).
pub struct VirtualCam {
    pub size: (u32, u32),
    pub fps: (u32, u32),
    pub scale_type: i64,
    /// Conversion en NV12 faite par le GPU (`color_vec0..2`).
    pub rows: crate::video::Rows,
    tx: Option<SyncSender<(Arc<Vec<u8>>, i64)>>,
    thread: Option<JoinHandle<()>>,
    pump: FramePump,
    started: Instant,
    pub stats: Arc<VcStats>,
}

/// `obs-virtualcam.txt` (`os_get_config_path_ptr`) : résolution et
/// intervalle que le filtre propose avant que la file ne tourne.
fn write_res_file(text: &str) {
    let Some(dir) = std::env::var_os("APPDATA") else { return };
    let path = std::path::PathBuf::from(dir).join("obs-virtualcam.txt");
    let tmp = path.with_extension("txt.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

impl VirtualCam {
    /// `virtualcam_start` : `None` si la file ne peut pas être créée
    /// (déjà tenue par une autre application).
    pub fn start(canvas: &crate::outputs::Canvas) -> Option<Self> {
        let (w, h) = canvas.output;
        let (n, d) = canvas.fps;
        let interval = u64::from(d) * 10_000_000 / u64::from(n.max(1));
        write_res_file(&format!("{w}x{h}x{interval}"));
        let Some(mut queue) = obs_platform::vcam::VideoQueue::create(w, h, interval) else {
            log::warn!("starting virtual-output failed");
            return None;
        };
        let (color, full) = queue_color(canvas);
        let rows = yuv_rows(color, full);
        let (tx, rx) = sync_channel::<(Arc<Vec<u8>>, i64)>(2);
        let stats = Arc::new(VcStats::default());
        let st = stats.clone();
        let thread = std::thread::Builder::new()
            .name("caméra virtuelle".into())
            .spawn(move || {
                let ns = 1_000_000_000u64 * u64::from(d) / u64::from(n.max(1));
                for (img, pts) in rx {
                    let (wu, hu) = (w as usize, h as usize);
                    // NV12 du GPU, sinon RGBA converti ici (taille impaire).
                    let converted;
                    let nv12: &[u8] = if img.len() == wu * hu * 3 / 2 {
                        &img
                    } else if img.len() >= wu * hu * 4 {
                        converted = rgba_to_nv12(&img, w, h, &rows);
                        &converted
                    } else {
                        continue;
                    };
                    let (y, uv) = nv12.split_at(wu * hu);
                    queue.write(w, y, uv, pts.max(0) as u64 * ns);
                    st.frames.fetch_add(1, Ordering::Relaxed);
                }
                // `video_queue_close` : état « arrêt » pour le filtre.
                drop(queue);
            })
            .ok()?;
        log::info!("Virtual output started");
        Some(Self {
            size: (w, h),
            fps: canvas.fps,
            scale_type: canvas.scale_type,
            rows,
            tx: Some(tx),
            thread: Some(thread),
            pump: FramePump::default(),
            started: Instant::now(),
            stats,
        })
    }

    pub fn frame_due(&mut self) -> Option<i64> {
        self.pump.due(self.started.elapsed(), self.fps, &self.stats.lagged)
    }

    pub fn push_frame(&mut self, r: obs_video::Readback, pts: i64) {
        self.pump.push(r, pts);
    }

    pub fn flush(&mut self, read: impl Fn(&obs_video::Readback, bool) -> Option<Arc<Vec<u8>>>, wait: bool) {
        let Some(tx) = &self.tx else { return };
        self.pump.flush(
            read,
            wait,
            |img, pts| match tx.try_send((img, pts)) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => false,
            },
            &self.stats.skipped,
        );
    }

    /// `virtualcam_stop` puis `virtualcam_deactive`.
    pub fn stop(mut self) {
        self.close();
    }

    fn close(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
            log::info!("Virtual output stopped");
        }
    }
}

impl Drop for VirtualCam {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lecture_des_anciennes_versions() {
        let mut c = Data::new();
        assert_eq!(VCamConfig::load(&c).kind, VCamType::Program);
        let mut o = Data::new();
        o.set_int("internal", 1);
        c.set_obj("virtual-camera", o.clone());
        assert_eq!(VCamConfig::load(&c).kind, VCamType::Preview);
        o.set_int("type", 1);
        o.set_string("scene", "Jeu");
        c.set_obj("virtual-camera", o.clone());
        let cfg = VCamConfig::load(&c);
        assert_eq!((cfg.kind, cfg.scene.as_str()), (VCamType::Scene, "Jeu"));
        o.set_int("type2", 2);
        o.set_string("source", "Caméra");
        c.set_obj("virtual-camera", o);
        let cfg = VCamConfig::load(&c);
        assert_eq!(cfg.kind, VCamType::Source);
        // Écrit comme OBS : le type et seulement le nom qui sert.
        assert_eq!(cfg.to_data().to_json(), r#"{"type2":2,"source":"Caméra"}"#);
    }

    #[test]
    fn couleurs_comme_obs() {
        // Valeurs de référence BT.709 / BT.601 8 bits, plage limitée.
        let rows = yuv_rows(ColorSpace::Bt709, false);
        let px = |r: u8, g: u8, b: u8| {
            let img = [r, g, b, 255].repeat(4);
            rgba_to_nv12(&img, 2, 2, &rows)
        };
        assert_eq!(px(255, 255, 255), [235, 235, 235, 235, 128, 128]);
        assert_eq!(px(0, 0, 0), [16, 16, 16, 16, 128, 128]);
        assert_eq!(px(255, 0, 0)[..1], [63]);
        assert_eq!(px(255, 0, 0)[4..], [102, 240]);
        let rows = yuv_rows(ColorSpace::Bt601, false);
        let img = [255u8, 0, 0, 255].repeat(4);
        assert_eq!(rgba_to_nv12(&img, 2, 2, &rows), [81, 81, 81, 81, 90, 240]);
        // Plage pleine : blanc 255, noir 0.
        let rows = yuv_rows(ColorSpace::Bt709, true);
        assert_eq!(rgba_to_nv12(&[255u8; 16], 2, 2, &rows)[..1], [255]);
    }

    /// Image d'essai : bruit, dégradés et bords nets (graine fixe).
    fn mire(w: u32, h: u32) -> Vec<u8> {
        let mut x = 0x2545_f491_u32;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for c in 0..w {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                let px = match (c * 4 / w, y * 2 / h) {
                    (0, _) => [(x & 0xff) as u8, (x >> 8 & 0xff) as u8, (x >> 16 & 0xff) as u8],
                    (1, _) => [(c % 256) as u8, (y % 256) as u8, ((c + y) % 256) as u8],
                    (2, 0) => {
                        if (c / 3 + y / 3) % 2 == 0 {
                            [255, 0, 0]
                        } else {
                            [0, 0, 255]
                        }
                    }
                    _ => [40, 200, 90],
                };
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        out
    }

    /// NV12 rendu par le GPU (`read_start_nv12`) face à la conversion
    /// d'OBS refaite sur le processeur : mêmes octets à 1 près (le GPU
    /// arrondit autrement à la limite du demi : produit scalaire fusionné,
    /// échantillons bilinéaires), dans les trois espaces.
    #[test]
    fn nv12_gpu_comme_obs() {
        let Some(mut e) = obs_video::Engine::headless() else {
            eprintln!("pas de GPU : passé");
            return;
        };
        for (w, h) in [(64u32, 36u32), (1920, 1080), (1366, 768)] {
            let img = mire(w, h);
            let t = e.create_target(w, h);
            e.queue().write_texture(
                eframe::wgpu::TexelCopyTextureInfo {
                    texture: &t.texture,
                    mip_level: 0,
                    origin: eframe::wgpu::Origin3d::ZERO,
                    aspect: eframe::wgpu::TextureAspect::All,
                },
                &img,
                eframe::wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: Some(h) },
                eframe::wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            for (cs, full) in [(ColorSpace::Bt709, false), (ColorSpace::Bt601, false), (ColorSpace::Bt709, true)] {
                let rows = yuv_rows(cs, full);
                let r = e.read_start_nv12(&t, &rows).expect("NV12");
                let gpu = e.read_finish(&r, true).expect("relu");
                // Une copie de la relecture rend la même image, sans
                // nouvelle copie.
                let again = e.read_finish(&r.clone(), false).expect("gardée");
                assert!(std::sync::Arc::ptr_eq(&gpu, &again));
                let cpu = rgba_to_nv12(&img, w, h, &rows);
                assert_eq!(gpu.len(), cpu.len());
                let diff: Vec<usize> = (0..cpu.len()).filter(|&i| gpu[i] != cpu[i]).collect();
                let worst = diff.iter().map(|&i| gpu[i].abs_diff(cpu[i])).max().unwrap_or(0);
                eprintln!(
                    "{w}×{h} {cs:?} {full} : {} octets différents sur {}, écart max {worst}",
                    diff.len(),
                    cpu.len()
                );
                assert!(worst <= 1, "{w}×{h} {cs:?} : écart {worst}");
                // Arrondis à la limite du demi : moins de 2 % des octets.
                assert!(diff.len() * 50 < cpu.len(), "{w}×{h} : {} octets différents", diff.len());
            }
        }
    }

    #[test]
    fn chroma_a_gauche() {
        // Colonnes noir, blanc, noir, blanc : chroma neutre ; luminance
        // moyennée [¼ ½ ¼] autour de la colonne paire (bord répété).
        let rows = yuv_rows(ColorSpace::Bt709, false);
        let mut img = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                img.extend_from_slice(&[if x == 1 { 255 } else { 0 }, 0, 0, 255]);
            }
        }
        let out = rgba_to_nv12(&img, 4, 2, &rows);
        // U de la colonne 0 : (0 + 2·0 + 255) / 4 de rouge ; colonne 2 :
        // (255 + 2·0 + 0) / 4 : les deux identiques.
        assert_eq!(out[8], out[10]);
        let expect = unorm(rows[1][0] * 0.25 + rows[1][3]);
        assert_eq!(out[8], expect);
    }
}
