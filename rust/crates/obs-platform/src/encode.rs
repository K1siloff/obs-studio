//! Encodage et écriture d'un enregistrement ou d'un flux avec le FFmpeg
//! livré avec OBS (`avcodec`, `avformat`, `avutil`, `swscale` de
//! `bin/64bit`) : les encodeurs d'OBS (x264, NVENC, AMF, SVT-AV1, AOM, AAC,
//! Opus, PCM) sont ceux qu'avcodec contient, le conteneur celui
//! d'avformat (MKV, MP4, MOV, FLV, TS, RTMP…).
//!
//! L'image arrive en RGBA 8 bits (valeurs sRGB, comme la sortie d'OBS
//! avant sa conversion) ; swscale la convertit en YUV 4:2:0 avec la matrice
//! et la plage du profil (`ColorSpace`, `ColorRange`). Le son arrive en
//! plans de flottants et part par blocs de la taille de trame de
//! l'encodeur.
//!
//! Les champs d'`AVFrame` et d'`AVPacket` sont lus et écrits à leurs
//! positions publiques de FFmpeg 8 (`avutil-60`) ; les réglages des
//! contextes d'encodage passent par `av_opt_set`, sans position.

use std::path::Path;

/// Matrice YUV (`enum video_colorspace` d'OBS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSpace {
    Bt601,
    Bt709,
    /// sRGB : matrice 709, transfert sRGB.
    Srgb,
}

/// Flux vidéo à encoder.
#[derive(Clone, Debug)]
pub struct VideoSpec {
    /// Nom de l'encodeur d'avcodec (`libx264`, `h264_nvenc`…).
    pub codec: String,
    pub width: u32,
    pub height: u32,
    /// Images par seconde (numérateur, dénominateur).
    pub fps: (u32, u32),
    /// Réglages : ceux du contexte (`b`, `g`, `bf`, `maxrate`…) et ceux de
    /// l'encodeur (`preset`, `tune`, `x264-params`…).
    pub options: Vec<(String, String)>,
    pub color: ColorSpace,
    pub full_range: bool,
    /// Format de pixels d'avcodec (`yuv420p`, `yuv444p`, `yuv420p10le`).
    pub pix_fmt: String,
}

/// Piste audio à encoder.
#[derive(Clone, Debug)]
pub struct AudioSpec {
    /// Nom de l'encodeur d'avcodec (`aac`, `libopus`, `pcm_s16le`…).
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
    /// Débit en kb/s (0 : celui de l'encodeur).
    pub bitrate: u32,
    /// Nom de la piste (`title` du flux), vide pour aucun.
    pub title: String,
    pub options: Vec<(String, String)>,
}

/// Une sortie : fichier ou adresse, conteneur, flux.
#[derive(Clone, Debug)]
pub struct Spec {
    /// Chemin du fichier ou adresse (`rtmp://…`).
    pub url: String,
    /// Conteneur d'avformat (`None` : deviné d'après l'extension).
    pub format: Option<String>,
    /// Réglages du conteneur, « clé=valeur » séparés par des espaces
    /// (`muxer_settings` d'OBS).
    pub muxer: String,
    pub video: Option<VideoSpec>,
    pub audio: Vec<AudioSpec>,
}

/// Rend le libellé d'avcodec de la disposition des haut-parleurs d'OBS.
pub fn layout_name(channels: u32) -> &'static str {
    match channels {
        1 => "mono",
        3 => "2.1",
        4 => "4.0",
        5 => "4.1",
        6 => "5.1",
        8 => "7.1",
        _ => "stereo",
    }
}

/// Encodeurs d'avcodec présents parmi `names`.
pub fn encoders_available(bin_dir: &Path, names: &[&str]) -> Vec<String> {
    #[cfg(windows)]
    {
        imp::available(bin_dir, names)
    }
    #[cfg(not(windows))]
    {
        let _ = (bin_dir, names);
        Vec::new()
    }
}

/// Interfaces Direct3D 11 des images GPU ([`GpuFrame`]).
#[cfg(windows)]
pub use windows::Win32::Graphics::Direct3D11 as d3d11;

/// Image d'une texture NV12 Direct3D 11 partagée avec le rendu, que
/// l'encodeur copie sur place dans ses propres images (comme
/// `nvenc_encode_tex` d'OBS) : ni relecture ni envoi par le processeur.
#[cfg(windows)]
pub trait GpuFrame {
    fn texture(&self) -> &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
    /// Barrière et valeur à attendre (sur le GPU) avant de la lire.
    fn ready(&self) -> (&windows::Win32::Graphics::Direct3D11::ID3D11Fence, u64);
    fn size(&self) -> (u32, u32);
    /// Appelé sous le verrou du périphérique, la copie tout juste mise dans
    /// `ctx`.
    fn copied(&self, ctx: &windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext4);
}

/// Le périphérique Direct3D 11 de la carte de rendu, dont les textures
/// partagées ([`GpuFrame`]) viennent : les encodeurs NVENC ouverts ensuite
/// prennent leurs images sur ce périphérique.
#[cfg(windows)]
pub fn set_gpu_device(device: Option<windows::Win32::Graphics::Direct3D11::ID3D11Device>) {
    imp::set_gpu_device(device);
}

/// Sortie ouverte : en-tête écrit, encodeurs prêts.
pub struct Writer {
    #[cfg(windows)]
    inner: imp::Writer,
}

impl Writer {
    /// Ouvre la sortie : encodeurs, conteneur, fichier ou connexion.
    pub fn open(bin_dir: &Path, spec: &Spec) -> Result<Self, String> {
        #[cfg(windows)]
        {
            imp::Writer::open(bin_dir, spec).map(|inner| Self { inner })
        }
        #[cfg(not(windows))]
        {
            let _ = (bin_dir, spec);
            Err("sorties disponibles sous Windows seulement".into())
        }
    }

    /// Encode une image RGBA (`width` × `height`, lignes de `4 * width`
    /// octets) au rang `pts` (en images depuis le début).
    pub fn video(&mut self, rgba: &[u8], width: u32, height: u32, pts: i64) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.inner.video(rgba, width, height, pts)
        }
        #[cfg(not(windows))]
        {
            let _ = (rgba, width, height, pts);
            Ok(())
        }
    }

    /// L'encodeur vidéo prend des [`GpuFrame`].
    pub fn gpu_input(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner.gpu.is_some()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Encode une image restée sur le GPU (voir [`Writer::gpu_input`]).
    #[cfg(windows)]
    pub fn video_gpu(&mut self, frame: &dyn GpuFrame, pts: i64) -> Result<(), String> {
        self.inner.video_gpu(frame, pts)
    }

    /// Ajoute des échantillons à une piste (un plan par canal). `pts` est
    /// la position du premier, en échantillons depuis le début ; un trou
    /// est comblé de silence.
    pub fn audio(&mut self, track: usize, planes: &[&[f32]], pts: i64) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.inner.audio(track, planes, pts)
        }
        #[cfg(not(windows))]
        {
            let _ = (track, planes, pts);
            Ok(())
        }
    }

    /// Octets envoyés au conteneur (débit affiché, taille du fichier).
    pub fn bytes(&self) -> u64 {
        #[cfg(windows)]
        {
            self.inner.bytes
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    /// Vide les encodeurs, écrit la fin du conteneur et ferme.
    pub fn finish(self) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.inner.finish()
        }
        #[cfg(not(windows))]
        {
            Ok(())
        }
    }
}

/// Paquet encodé, détaché de FFmpeg : ce qu'un encodeur rend et ce qu'un
/// [`Muxer`] envoie (`struct encoder_packet` d'OBS).
#[derive(Clone, Debug)]
pub struct Packet {
    /// Flux : 0 pour la vidéo s'il y en a une, puis les pistes audio.
    pub stream: usize,
    pub data: Vec<u8>,
    pub pts: i64,
    pub dts: i64,
    pub duration: i64,
    /// Image clé (ou paquet audio).
    pub key: bool,
    pub video: bool,
    /// Priorité d'abandon (`drop_priority`) : 3 image clé, 2 image de
    /// référence, 0 image jetable (`AV_PKT_FLAG_DISPOSABLE`).
    pub priority: u8,
    /// Base de temps de l'encodeur (numérateur, dénominateur).
    pub tb: (i32, i32),
}

impl Packet {
    /// `dts` en microsecondes.
    pub fn dts_usec(&self) -> i64 {
        (i128::from(self.dts) * 1_000_000 * i128::from(self.tb.0) / i128::from(self.tb.1.max(1))) as i64
    }
}

/// Encodeurs seuls : les paquets sont rendus au lieu d'être écrits (une
/// sortie réseau les met en file, les retarde, en jette sous congestion,
/// et rouvre la connexion sans recréer les encodeurs).
pub struct Encoder {
    #[cfg(windows)]
    inner: imp::Writer,
}

/// Paramètres des flux produits par un [`Encoder`], pour ouvrir des
/// [`Muxer`] (une fois par connexion).
pub struct Streams {
    #[cfg(windows)]
    inner: imp::Streams,
}

impl Streams {
    /// Ajoute les flux d'un autre encodeur à la suite ; rend le numéro du
    /// premier (vidéo multipiste).
    pub fn append(&mut self, other: Streams) -> usize {
        #[cfg(windows)]
        {
            self.inner.append(other.inner)
        }
        #[cfg(not(windows))]
        {
            let _ = other;
            0
        }
    }

    /// Les `n` premiers flux : un [`Muxer`] ouvert dessus ignore les paquets
    /// des autres.
    pub fn head(&self, n: usize) -> Result<Streams, String> {
        #[cfg(windows)]
        {
            self.inner.head(n).map(|inner| Streams { inner })
        }
        #[cfg(not(windows))]
        {
            let _ = n;
            Err("sorties disponibles sous Windows seulement".into())
        }
    }
}

impl Encoder {
    /// Ouvre les encodeurs de `spec` ; `spec.format` (ou l'adresse) dit si
    /// le conteneur veut des en-têtes globaux.
    pub fn open(bin_dir: &Path, spec: &Spec) -> Result<(Self, Streams), String> {
        #[cfg(windows)]
        {
            imp::Writer::encoders(bin_dir, spec).map(|(inner, s)| (Self { inner }, Streams { inner: s }))
        }
        #[cfg(not(windows))]
        {
            let _ = (bin_dir, spec);
            Err("sorties disponibles sous Windows seulement".into())
        }
    }

    pub fn video(&mut self, rgba: &[u8], width: u32, height: u32, pts: i64) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.inner.video(rgba, width, height, pts)
        }
        #[cfg(not(windows))]
        {
            let _ = (rgba, width, height, pts);
            Ok(())
        }
    }

    pub fn audio(&mut self, track: usize, planes: &[&[f32]], pts: i64) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.inner.audio(track, planes, pts)
        }
        #[cfg(not(windows))]
        {
            let _ = (track, planes, pts);
            Ok(())
        }
    }

    /// L'encodeur vidéo prend des [`GpuFrame`].
    pub fn gpu_input(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner.gpu.is_some()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Encode une image restée sur le GPU (voir [`Encoder::gpu_input`]).
    #[cfg(windows)]
    pub fn video_gpu(&mut self, frame: &dyn GpuFrame, pts: i64) -> Result<(), String> {
        self.inner.video_gpu(frame, pts)
    }

    /// La prochaine image sera une image clé (`AV_PICTURE_TYPE_I`).
    pub fn key_frame(&mut self) {
        #[cfg(windows)]
        {
            self.inner.force_key = true;
        }
    }

    /// Paquets produits depuis le dernier appel.
    pub fn take(&mut self) -> Vec<Packet> {
        #[cfg(windows)]
        {
            self.inner.take()
        }
        #[cfg(not(windows))]
        {
            Vec::new()
        }
    }

    /// Vide les encodeurs : derniers paquets.
    pub fn finish(self) -> Result<Vec<Packet>, String> {
        #[cfg(windows)]
        {
            self.inner.finish_collect()
        }
        #[cfg(not(windows))]
        {
            Ok(Vec::new())
        }
    }
}

/// Conteneur ouvert sur un fichier ou une connexion, qui écrit des
/// [`Packet`].
pub struct Muxer {
    #[cfg(windows)]
    inner: imp::Muxer,
}

impl Muxer {
    /// Ouvre `url` : `io` sont les réglages du protocole (`rw_timeout`,
    /// `rtmp_playpath`, `streamid`…), `muxer` ceux du conteneur. `cancel`
    /// interrompt une connexion ou une écriture bloquée.
    pub fn open(
        bin_dir: &Path,
        streams: &Streams,
        url: &str,
        format: Option<&str>,
        muxer: &str,
        io: &[(String, String)],
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Self, String> {
        #[cfg(windows)]
        {
            imp::Muxer::open(bin_dir, &streams.inner, url, format, muxer, io, cancel).map(|inner| Self { inner })
        }
        #[cfg(not(windows))]
        {
            let _ = (bin_dir, streams, url, format, muxer, io, cancel);
            Err("sorties disponibles sous Windows seulement".into())
        }
    }

    pub fn write(&mut self, p: &Packet) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.inner.write(p)
        }
        #[cfg(not(windows))]
        {
            let _ = p;
            Ok(())
        }
    }

    /// Octets écrits.
    pub fn bytes(&self) -> u64 {
        #[cfg(windows)]
        {
            self.inner.bytes
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    /// Fin du conteneur et fermeture.
    pub fn finish(self) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.inner.finish()
        }
        #[cfg(not(windows))]
        {
            Ok(())
        }
    }
}

/// Relit un fichier écrit : (nom du conteneur, nombre de flux, paquets de
/// chaque flux). Pour les tests et la vérification d'un enregistrement.
pub fn probe(bin_dir: &Path, path: &str) -> Option<(String, Vec<(String, u64)>)> {
    probe_with(bin_dir, path, &[])
}

/// Comme [`probe`], avec des réglages d'ouverture (`listen=1` pour
/// recevoir un flux RTMP ou SRT, dans les tests).
pub fn probe_with(bin_dir: &Path, url: &str, options: &[(&str, &str)]) -> Option<(String, Vec<(String, u64)>)> {
    #[cfg(windows)]
    {
        imp::probe(bin_dir, url, options)
    }
    #[cfg(not(windows))]
    {
        let _ = (bin_dir, url, options);
        None
    }
}

/// Première image vidéo d'un fichier, décodée en RGBA (largeur, hauteur,
/// pixels) : vérification d'un enregistrement.
pub fn first_frame(bin_dir: &Path, path: &str) -> Option<(u32, u32, Vec<u8>)> {
    #[cfg(windows)]
    {
        imp::first_frame(bin_dir, path)
    }
    #[cfg(not(windows))]
    {
        let _ = (bin_dir, path);
        None
    }
}

/// Image RGBA ou bloc de son en flottants plans, décodé d'un média ;
/// `pts` en nanosecondes depuis le début du flux (absent si inconnu).
/// `duration` en nanosecondes, 0 si le conteneur ne la donne pas ;
/// `key` : image clé (`AV_FRAME_FLAG_KEY`).
pub enum MediaFrame {
    Video { width: u32, height: u32, rgba: Vec<u8>, pts: Option<i64>, duration: i64, key: bool },
    Audio { rate: u32, planes: Vec<Vec<f32>>, pts: Option<i64>, duration: i64 },
}

/// Une partie d'un sous-titre : texte (SRT, ASS, mov_text…) ou image
/// (PGS, DVD, DVB) en RGBA, placée dans le cadre du sous-titre.
#[derive(Clone, Debug, PartialEq)]
pub enum SubRect {
    Text(String),
    Bitmap { x: i32, y: i32, w: u32, h: u32, rgba: Vec<u8> },
}

/// Un sous-titre décodé, sur l'horloge du fichier (ns) : `end` absent, il
/// reste jusqu'au suivant ; sans partie, il efface le précédent (fin d'un
/// sous-titre PGS). `canvas` : cadre des images (0 : celui de la vidéo).
#[derive(Clone, Debug, PartialEq)]
pub struct SubCue {
    pub start: i64,
    pub end: Option<i64>,
    pub canvas: (u32, u32),
    pub rects: Vec<SubRect>,
}

/// Texte d'une ligne `Dialogue` d'ASS (`ReadOrder,Layer,Style,Name,
/// MarginL,MarginR,MarginV,Effect,Text`) : balises `{…}` retirées,
/// `\N` en saut de ligne, `\h` en espace.
pub fn ass_text(line: &str) -> String {
    let text = line.splitn(9, ',').nth(8).unwrap_or(line);
    let mut out = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ").trim().to_owned()
}

/// Pistes choisies à l'ouverture : la n-ième piste audio ou de
/// sous-titres du fichier, à partir de 0 (options `:audio-track` et
/// `:sub-track` de VLC). Une piste audio absente laisse le choix de
/// FFmpeg ; sans piste de sous-titres, aucun n'est décodé.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tracks {
    pub audio: Option<usize>,
    pub subtitle: Option<usize>,
}

/// Média ouvert en lecture (`media-playback` d'OBS) : flux vidéo et audio
/// décodés chacun dans l'ordre, recherche.
pub struct MediaReader {
    #[cfg(windows)]
    inner: imp::Reader,
}

impl MediaReader {
    /// `init_avformat` : `format` force le format d'entrée (vide : deviné),
    /// `options` au format « clé=valeur clé=valeur ».
    /// `interrupt` : drapeau qui, levé, fait abandonner une attente de
    /// FFmpeg (`interrupt_callback` d'un flux réseau).
    pub fn open(
        bin_dir: &Path,
        path: &str,
        format: &str,
        options: &str,
        interrupt: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<Self, String> {
        Self::open_tracks(bin_dir, path, format, options, interrupt, Tracks::default())
    }

    /// Comme [`MediaReader::open`], avec les pistes choisies.
    pub fn open_tracks(
        bin_dir: &Path,
        path: &str,
        format: &str,
        options: &str,
        interrupt: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
        tracks: Tracks,
    ) -> Result<Self, String> {
        #[cfg(windows)]
        {
            imp::Reader::open(bin_dir, path, format, options, interrupt, tracks).map(|inner| Self { inner })
        }
        #[cfg(not(windows))]
        {
            let _ = (bin_dir, path, format, options, interrupt, tracks);
            Err("lecture de médias disponible sous Windows seulement".into())
        }
    }

    /// Nombre de pistes de sous-titres du fichier.
    pub fn subtitle_tracks(&self) -> usize {
        #[cfg(windows)]
        {
            self.inner.subtitle_tracks()
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    /// Étiquettes du fichier (`AVFormatContext.metadata` : title, artist,
    /// album…), dans leur ordre.
    pub fn tags(&self) -> Vec<(String, String)> {
        #[cfg(windows)]
        {
            self.inner.tags()
        }
        #[cfg(not(windows))]
        {
            Vec::new()
        }
    }

    /// Sous-titres décodés depuis le dernier appel (les paquets passent
    /// pendant la lecture de la vidéo et du son).
    pub fn take_subtitles(&mut self) -> Vec<SubCue> {
        #[cfg(windows)]
        {
            std::mem::take(&mut self.inner.cues)
        }
        #[cfg(not(windows))]
        {
            Vec::new()
        }
    }

    /// Le média a un flux vidéo (`true`) ou audio (`false`).
    pub fn has(&self, video: bool) -> bool {
        #[cfg(windows)]
        {
            self.inner.has(video)
        }
        #[cfg(not(windows))]
        {
            let _ = video;
            false
        }
    }

    /// Durée en microsecondes (0 si inconnue).
    pub fn duration_us(&self) -> i64 {
        #[cfg(windows)]
        {
            self.inner.duration_us()
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    /// Début du fichier en microsecondes (`start_time`).
    pub fn start_us(&self) -> i64 {
        #[cfg(windows)]
        {
            self.inner.start_us()
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    /// `mp_media_get_frames` : nombre d'images du flux vidéo
    /// (`nb_frames`, sinon estimé par la durée et `avg_frame_rate`).
    pub fn nb_frames(&self) -> i64 {
        #[cfg(windows)]
        {
            self.inner.nb_frames()
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    /// Image (`video`) ou bloc de son suivant ; `None` à la fin du flux.
    pub fn next(&mut self, video: bool) -> Option<MediaFrame> {
        #[cfg(windows)]
        {
            self.inner.next(video)
        }
        #[cfg(not(windows))]
        {
            let _ = video;
            None
        }
    }

    /// Gamme YUV imposée (`force_range`) : `Some(true)` complète,
    /// `Some(false)` limitée, `None` celle du fichier.
    pub fn force_range(&mut self, full: Option<bool>) {
        #[cfg(windows)]
        self.inner.force_range(full);
        #[cfg(not(windows))]
        let _ = full;
    }

    /// Recherche à `pos_us` microsecondes ; décodeurs vidés.
    pub fn seek(&mut self, pos_us: i64) {
        #[cfg(windows)]
        self.inner.seek(pos_us);
        #[cfg(not(windows))]
        let _ = pos_us;
    }
}

/// Codec d'un périphérique qui livre des images compressées
/// (`OnEncodedVideoData` : `AV_CODEC_ID_MJPEG`, `_H264`, `_HEVC`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    Mjpeg,
    H264,
    Hevc,
}

impl VideoCodec {
    fn decoder_name(self) -> &'static str {
        match self {
            Self::Mjpeg => "mjpeg",
            Self::H264 => "h264",
            Self::Hevc => "hevc",
        }
    }
}

/// Codec du son compressé d'un périphérique (`OnAudioData` :
/// `AV_CODEC_ID_AAC`, `_AC3`, `_MP2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCodec {
    Aac,
    Ac3,
    Mp2,
}

impl AudioCodec {
    /// `AVCodecID` (FFmpeg 8).
    #[cfg(windows)]
    fn id(self) -> std::ffi::c_int {
        match self {
            Self::Mp2 => 0x15000,
            Self::Aac => 0x15002,
            Self::Ac3 => 0x15003,
        }
    }
}

/// Décodeur audio de win-dshow (`ffmpeg_decode_init(…, false)`).
pub struct AudioDecoder {
    #[cfg(windows)]
    inner: imp::Decoder,
    pub codec: AudioCodec,
}

impl AudioDecoder {
    pub fn open(bin_dir: &Path, codec: AudioCodec) -> Result<Self, String> {
        #[cfg(windows)]
        {
            imp::Decoder::open_id(bin_dir, codec.id()).map(|inner| Self { inner, codec })
        }
        #[cfg(not(windows))]
        {
            let _ = bin_dir;
            Err(format!("décodeur {codec:?} disponible sous Windows seulement"))
        }
    }

    /// `OnEncodedAudioData` : le paquet, puis chaque trame qui sort
    /// (`ffmpeg_decode_audio` répété), confiée à `out` en plans flottants
    /// avec sa fréquence. Faux sur une erreur de décodage.
    pub fn decode(&mut self, data: &[u8], out: impl FnMut(Vec<Vec<f32>>, u32)) -> bool {
        #[cfg(windows)]
        {
            self.inner.decode_audio(data, out)
        }
        #[cfg(not(windows))]
        {
            let _ = (data, out);
            false
        }
    }
}

/// Image décodée, vue sur les plans de l'`AVFrame` (`ffmpeg_decode_video`).
pub struct DecodedView<'a> {
    /// `convert_pixel_format` ; `None` vaut `VIDEO_FORMAT_NONE`.
    pub format: Option<crate::yuv::Format>,
    pub width: u32,
    pub height: u32,
    pub planes: crate::yuv::Planes<'a>,
    /// `color_range == AVCOL_RANGE_JPEG`
    pub full_range: bool,
    /// `convert_color_space` (matrice, transfert, primaires de l'image).
    pub color_space: crate::yuv::ColorSpace,
    /// `frame->trc` d'après `color_trc`.
    pub trc: crate::yuv::Trc,
    pub pts: i64,
}

/// `obs_avc_keyframe` / `obs_hevc_keyframe` : la première tranche du
/// paquet est-elle une image clé ?
pub fn is_keyframe(codec: VideoCodec, data: &[u8]) -> bool {
    // `obs_avc_find_startcode` : début de « 00 00 01 », ou la fin.
    let find =
        |from: usize| (from..data.len().saturating_sub(2)).find(|&i| data[i..i + 3] == [0, 0, 1]).unwrap_or(data.len());
    let mut at = find(0);
    loop {
        while at < data.len() && data[at] == 0 {
            at += 1;
        }
        // L'octet 01 du code de départ.
        at += 1;
        if at >= data.len() {
            return false;
        }
        match codec {
            VideoCodec::Hevc => {
                let t = (data[at] & 0x7F) >> 1;
                if t <= 23 {
                    return t >= 16;
                }
            }
            _ => {
                let t = data[at] & 0x1F;
                if t == 5 || t == 1 {
                    return t == 5;
                }
            }
        }
        at = find(at);
    }
}

/// Décodeur vidéo de win-dshow (`ffmpeg_decode_init`, sans
/// accélération matérielle), sur le FFmpeg livré avec OBS.
pub struct VideoDecoder {
    #[cfg(windows)]
    inner: imp::Decoder,
    pub codec: VideoCodec,
}

impl VideoDecoder {
    /// `ffmpeg_decode_init` ; `use_hw` : décodage matériel s'il en est un
    /// pour ce codec (`init_hw_decoder`).
    pub fn open(bin_dir: &Path, codec: VideoCodec, use_hw: bool) -> Result<Self, String> {
        #[cfg(windows)]
        {
            imp::Decoder::open(bin_dir, codec.decoder_name(), use_hw).map(|inner| Self { inner, codec })
        }
        #[cfg(not(windows))]
        {
            let _ = (bin_dir, use_hw);
            Err(format!("décodeur {codec:?} disponible sous Windows seulement"))
        }
    }

    /// `ffmpeg_decode::hw` : un périphérique de décodage matériel est en
    /// place.
    pub fn hw(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner.hw()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// `ffmpeg_decode_video` : envoie le paquet et reçoit au plus une
    /// image, confiée à `out`. Faux sur une erreur de décodage.
    pub fn decode(&mut self, data: &[u8], pts: i64, out: impl FnOnce(&DecodedView)) -> bool {
        #[cfg(windows)]
        {
            let key = matches!(self.codec, VideoCodec::H264 | VideoCodec::Hevc) && is_keyframe(self.codec, data);
            self.inner.decode(data, pts, key, out)
        }
        #[cfg(not(windows))]
        {
            let _ = (data, pts, out);
            false
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{AudioSpec, ColorSpace, Packet, Spec, VideoSpec};
    use crate::ffmpeg::imp::Lib;
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    type Ptr = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rational {
        num: c_int,
        den: c_int,
    }

    // AVFrame (FFmpeg 8, avutil-60).
    const FR_DATA: usize = 0;
    const FR_LINESIZE: usize = 64;
    const FR_WIDTH: usize = 104;
    const FR_HEIGHT: usize = 108;
    const FR_NB_SAMPLES: usize = 112;
    const FR_FORMAT: usize = 116;
    const FR_PICT_TYPE: usize = 120;
    const FR_PTS: usize = 136;
    const FR_COLOR_RANGE: usize = 280;
    const FR_COLORSPACE: usize = 292;
    const FR_CH_LAYOUT: usize = 384;
    // AVPacket.
    const PKT_PTS: usize = 8;
    const PKT_DTS: usize = 16;
    const PKT_DATA: usize = 24;
    const PKT_SIZE: usize = 32;
    const PKT_STREAM_INDEX: usize = 36;
    const PKT_FLAGS: usize = 40;
    const PKT_DURATION: usize = 64;
    const AV_PKT_FLAG_KEY: c_int = 1;
    const AV_PKT_FLAG_DISPOSABLE: c_int = 0x10;
    // AVFormatContext, AVOutputFormat, AVStream.
    const FMT_OFORMAT: usize = 16;
    const FMT_PB: usize = 32;
    const FMT_NB_STREAMS: usize = 44;
    const FMT_STREAMS: usize = 48;
    const FMT_IFORMAT: usize = 8;
    const IFMT_NAME: usize = 0;
    const OFMT_FLAGS: usize = 44;
    const ST_CODECPAR: usize = 16;
    const ST_TIME_BASE: usize = 32;
    const ST_METADATA: usize = 80;
    const PAR_CODEC_ID: usize = 4;

    const AVFMT_NOFILE: c_int = 1;
    const AVFMT_GLOBALHEADER: c_int = 0x40;
    const AVIO_FLAG_WRITE: c_int = 2;
    const AV_OPT_SEARCH_CHILDREN: c_int = 1;
    const AV_PIX_FMT_YUV420P: c_int = 0;
    const AV_PIX_FMT_NV12: c_int = 23;
    const AV_PIX_FMT_RGBA: c_int = 26;
    const AV_SAMPLE_FMT_S16: c_int = 1;
    const AV_SAMPLE_FMT_S32: c_int = 2;
    const AV_SAMPLE_FMT_FLT: c_int = 3;
    const AV_SAMPLE_FMT_S16P: c_int = 6;
    const AV_SAMPLE_FMT_S32P: c_int = 7;
    const AV_SAMPLE_FMT_FLTP: c_int = 8;
    const SWS_BICUBIC: c_int = 4;
    const SWS_ACCURATE_RND: c_int = 1 << 18;
    const SWS_FULL_CHR_H_INP: c_int = 1 << 14;
    const SWS_CS_ITU709: c_int = 1;
    const SWS_CS_ITU601: c_int = 5;
    const EAGAIN: c_int = 11;
    const AV_LOG_ERROR: c_int = 16;
    const fn mktag(a: u8, b: u8, c: u8, d: u8) -> u32 {
        a as u32 | (b as u32) << 8 | (c as u32) << 16 | (d as u32) << 24
    }
    const AVERROR_EOF: c_int = -(mktag(b'E', b'O', b'F', b' ') as c_int);

    /// # Safety
    /// `p + off` désigne un champ de type `T` d'une structure vivante.
    unsafe fn get<T: Copy>(p: Ptr, off: usize) -> T {
        // SAFETY : garanti par l'appelant.
        unsafe { p.cast::<u8>().add(off).cast::<T>().read_unaligned() }
    }

    /// # Safety
    /// Comme `get`.
    unsafe fn set<T>(p: Ptr, off: usize, v: T) {
        // SAFETY : garanti par l'appelant.
        unsafe { p.cast::<u8>().add(off).cast::<T>().write_unaligned(v) }
    }

    fn field(p: Ptr, off: usize) -> Ptr {
        p.cast::<u8>().wrapping_add(off).cast()
    }

    fn cstr(s: &str) -> Result<CString, String> {
        CString::new(s).map_err(|_| format!("caractère nul dans « {s} »"))
    }

    macro_rules! api {
        ($($name:ident : $lib:ident => fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
            #[allow(non_snake_case)]
            pub(super) struct Api {
                _libs: [Lib; 4],
                $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            }

            impl Api {
                fn load(dir: &Path) -> Option<Self> {
                    let names = ["avformat-62.dll", "avcodec-62.dll", "avutil-60.dll", "swscale-9.dll"];
                    if !names.iter().all(|n| dir.join(n).is_file()) {
                        return None;
                    }
                    let avutil = Lib::open(&dir.join(names[2]))?;
                    let swscale = Lib::open(&dir.join(names[3]))?;
                    let avcodec = Lib::open(&dir.join(names[1]))?;
                    let avformat = Lib::open(&dir.join(names[0]))?;
                    let sym = |lib: &str, name: &str| {
                        let l = match lib {
                            "avformat" => &avformat,
                            "avcodec" => &avcodec,
                            "swscale" => &swscale,
                            _ => &avutil,
                        };
                        l.sym(&CString::new(name).ok()?)
                    };
                    // SAFETY : signatures publiques de FFmpeg 8 pour ces symboles.
                    unsafe {
                        Some(Self {
                            $($name: std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(
                                sym(stringify!($lib), stringify!($name))?,
                            ),)*
                            _libs: [avformat, avcodec, swscale, avutil],
                        })
                    }
                }
            }
        };
    }

    api! {
        avutil_version: avutil => fn() -> u32;
        av_log_set_level: avutil => fn(c_int);
        av_strerror: avutil => fn(c_int, *mut c_char, usize) -> c_int;
        av_opt_set: avutil => fn(Ptr, *const c_char, *const c_char, c_int) -> c_int;
        av_dict_set: avutil => fn(*mut Ptr, *const c_char, *const c_char, c_int) -> c_int;
        av_dict_get: avutil => fn(Ptr, *const c_char, Ptr, c_int) -> Ptr;
        av_dict_free: avutil => fn(*mut Ptr);
        av_dict_parse_string: avutil => fn(*mut Ptr, *const c_char, *const c_char, *const c_char, c_int) -> c_int;
        av_frame_alloc: avutil => fn() -> Ptr;
        av_get_pix_fmt: avutil => fn(*const c_char) -> c_int;
        av_frame_free: avutil => fn(*mut Ptr);
        av_frame_get_buffer: avutil => fn(Ptr, c_int) -> c_int;
        av_frame_make_writable: avutil => fn(Ptr) -> c_int;
        av_channel_layout_from_string: avutil => fn(Ptr, *const c_char) -> c_int;
        av_opt_get_int: avutil => fn(Ptr, *const c_char, c_int, *mut i64) -> c_int;
        av_opt_find: avutil => fn(Ptr, *const c_char, *const c_char, c_int, c_int) -> Ptr;
        av_hwdevice_ctx_create: avutil => fn(*mut Ptr, c_int, *const c_char, Ptr, c_int) -> c_int;
        av_hwframe_transfer_data: avutil => fn(Ptr, Ptr, c_int) -> c_int;
        av_hwdevice_ctx_alloc: avutil => fn(c_int) -> Ptr;
        av_hwdevice_ctx_init: avutil => fn(Ptr) -> c_int;
        av_hwframe_ctx_alloc: avutil => fn(Ptr) -> Ptr;
        av_hwframe_ctx_init: avutil => fn(Ptr) -> c_int;
        av_hwframe_get_buffer: avutil => fn(Ptr, Ptr, c_int) -> c_int;
        av_buffer_ref: avutil => fn(Ptr) -> Ptr;
        av_buffer_unref: avutil => fn(*mut Ptr);
        avcodec_get_hw_config: avcodec => fn(Ptr, c_int) -> Ptr;
        avcodec_find_encoder_by_name: avcodec => fn(*const c_char) -> Ptr;
        avcodec_alloc_context3: avcodec => fn(Ptr) -> Ptr;
        avcodec_free_context: avcodec => fn(*mut Ptr);
        avcodec_open2: avcodec => fn(Ptr, Ptr, *mut Ptr) -> c_int;
        avcodec_parameters_from_context: avcodec => fn(Ptr, Ptr) -> c_int;
        avcodec_send_frame: avcodec => fn(Ptr, Ptr) -> c_int;
        avcodec_receive_packet: avcodec => fn(Ptr, Ptr) -> c_int;
        av_packet_alloc: avcodec => fn() -> Ptr;
        av_packet_free: avcodec => fn(*mut Ptr);
        av_packet_unref: avcodec => fn(Ptr);
        av_packet_rescale_ts: avcodec => fn(Ptr, Rational, Rational);
        avcodec_get_name: avcodec => fn(c_int) -> *const c_char;
        avcodec_find_decoder: avcodec => fn(c_int) -> Ptr;
        avcodec_find_decoder_by_name: avcodec => fn(*const c_char) -> Ptr;
        avcodec_parameters_to_context: avcodec => fn(Ptr, Ptr) -> c_int;
        avcodec_send_packet: avcodec => fn(Ptr, Ptr) -> c_int;
        avcodec_receive_frame: avcodec => fn(Ptr, Ptr) -> c_int;
        avformat_alloc_output_context2: avformat => fn(*mut Ptr, Ptr, *const c_char, *const c_char) -> c_int;
        avformat_new_stream: avformat => fn(Ptr, Ptr) -> Ptr;
        avio_open2: avformat => fn(*mut Ptr, *const c_char, c_int, Ptr, *mut Ptr) -> c_int;
        avio_closep: avformat => fn(*mut Ptr) -> c_int;
        avformat_write_header: avformat => fn(Ptr, *mut Ptr) -> c_int;
        av_interleaved_write_frame: avformat => fn(Ptr, Ptr) -> c_int;
        av_write_trailer: avformat => fn(Ptr) -> c_int;
        avformat_free_context: avformat => fn(Ptr);
        avformat_network_init: avformat => fn() -> c_int;
        avformat_open_input: avformat => fn(*mut Ptr, *const c_char, Ptr, Ptr) -> c_int;
        avformat_find_stream_info: avformat => fn(Ptr, Ptr) -> c_int;
        av_read_frame: avformat => fn(Ptr, Ptr) -> c_int;
        avformat_close_input: avformat => fn(*mut Ptr);
        av_guess_format: avformat => fn(*const c_char, *const c_char, *const c_char) -> Ptr;
        avcodec_parameters_alloc: avcodec => fn() -> Ptr;
        avcodec_parameters_free: avcodec => fn(*mut Ptr);
        avcodec_parameters_copy: avcodec => fn(Ptr, Ptr) -> c_int;
        av_new_packet: avcodec => fn(Ptr, c_int) -> c_int;
        sws_getContext: swscale => fn(c_int, c_int, c_int, c_int, c_int, c_int, c_int, Ptr, Ptr, Ptr) -> Ptr;
        sws_freeContext: swscale => fn(Ptr);
        sws_scale: swscale => fn(Ptr, *const *const u8, *const c_int, c_int, c_int, *const *mut u8, *const c_int) -> c_int;
        sws_getCoefficients: swscale => fn(c_int) -> *const c_int;
        sws_setColorspaceDetails: swscale => fn(Ptr, *const c_int, c_int, *const c_int, c_int, c_int, c_int, c_int) -> c_int;
        av_seek_frame: avformat => fn(Ptr, c_int, i64, c_int) -> c_int;
        av_find_best_stream: avformat => fn(Ptr, c_int, c_int, c_int, *mut Ptr, c_int) -> c_int;
        av_find_input_format: avformat => fn(*const c_char) -> Ptr;
        avcodec_flush_buffers: avcodec => fn(Ptr);
        avcodec_decode_subtitle2: avcodec => fn(Ptr, Ptr, *mut c_int, Ptr) -> c_int;
        avsubtitle_free: avcodec => fn(Ptr);
        av_frame_unref: avutil => fn(Ptr);
        avformat_alloc_context: avformat => fn() -> Ptr;
    }

    impl Api {
        /// FFmpeg 8 chargé (positions d'`AVFrame` connues).
        fn get(dir: &Path) -> Result<Self, String> {
            let api = Self::load(dir).ok_or("FFmpeg 8 d'OBS introuvable (avcodec-62, avformat-62, swscale-9)")?;
            // SAFETY : fonctions sans argument ou à argument entier.
            unsafe {
                if (api.avutil_version)() >> 16 != 60 {
                    return Err("version d'avutil inattendue".into());
                }
                (api.av_log_set_level)(AV_LOG_ERROR);
            }
            Ok(api)
        }

        fn err(&self, what: &str, code: c_int) -> String {
            let mut buf = [0 as c_char; 256];
            // SAFETY : tampon de 256 octets, terminé par FFmpeg.
            let msg = unsafe {
                (self.av_strerror)(code, buf.as_mut_ptr(), buf.len());
                CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
            };
            format!("{what} : {msg}")
        }

        /// `av_opt_set` (contexte puis encodeur).
        fn opt(&self, obj: Ptr, k: &str, v: &str) -> Result<(), String> {
            let (ck, cv) = (cstr(k)?, cstr(v)?);
            // SAFETY : objet à AVClass vivant, chaînes terminées.
            let r = unsafe { (self.av_opt_set)(obj, ck.as_ptr(), cv.as_ptr(), AV_OPT_SEARCH_CHILDREN) };
            if r < 0 { Err(self.err(&format!("réglage « {k}={v} »"), r)) } else { Ok(()) }
        }
    }

    pub(super) fn available(dir: &Path, names: &[&str]) -> Vec<String> {
        let Ok(api) = Api::get(dir) else { return Vec::new() };
        names
            .iter()
            .filter(|n| {
                let Ok(c) = cstr(n) else { return false };
                // SAFETY : nom terminé par un zéro.
                !unsafe { (api.avcodec_find_encoder_by_name)(c.as_ptr()) }.is_null()
            })
            .map(|n| (*n).to_owned())
            .collect()
    }

    /// Une piste audio : encodeur et échantillons en attente.
    struct Track {
        ctx: Ptr,
        stream: usize,
        tb: Rational,
        frame_size: usize,
        sample_fmt: c_int,
        layout: CString,
        channels: usize,
        fifo: Vec<Vec<f32>>,
        /// Position du premier échantillon en attente.
        next_pts: Option<i64>,
    }

    pub(super) struct Writer {
        api: Api,
        fmt: Ptr,
        video: Option<(Ptr, usize, Rational)>,
        pix_fmt: c_int,
        sws: Ptr,
        /// Taille et format d'entrée du contexte de conversion.
        sws_size: (u32, u32),
        sws_src: c_int,
        /// Image envoyée à l'encodeur, reprise d'une image à l'autre
        /// (`av_frame_make_writable` si l'encodeur la garde encore).
        frame: Ptr,
        /// Image clé demandée.
        pub(super) force_key: bool,
        color: (ColorSpace, bool),
        out_size: (u32, u32),
        tracks: Vec<Track>,
        pkt: Ptr,
        pub(super) bytes: u64,
        header: bool,
        /// Sans conteneur (`Encoder`) : paquets rendus, paramètres des flux.
        collect: Option<Vec<Packet>>,
        pars: Vec<(Ptr, Rational, String)>,
        /// Entrée sur le GPU (images Direct3D 11 de l'encodeur).
        pub(super) gpu: Option<Gpu>,
    }

    /// Images Direct3D 11 de l'encodeur (`AVHWFramesContext`) et le
    /// contexte du périphérique partagé.
    pub(super) struct Gpu {
        frames: Ptr,
        frame: Ptr,
        ctx: windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext4,
        mt: windows::Win32::Graphics::Direct3D11::ID3D11Multithread,
    }

    static GPU_DEVICE: std::sync::Mutex<Option<windows::Win32::Graphics::Direct3D11::ID3D11Device>> =
        std::sync::Mutex::new(None);

    pub(super) fn set_gpu_device(device: Option<windows::Win32::Graphics::Direct3D11::ID3D11Device>) {
        *GPU_DEVICE.lock().unwrap_or_else(|e| e.into_inner()) = device;
    }

    // AVBufferRef, AVHWDeviceContext, AVHWFramesContext (FFmpeg 8).
    const BUF_DATA: usize = 8;
    const HWDEV_TYPE: usize = 8;
    const HWDEV_HWCTX: usize = 16;
    const HWFR_DEVICE_CTX: usize = 16;
    const HWFR_POOL_SIZE: usize = 56;
    const HWFR_FORMAT: usize = 60;
    const HWFR_SW_FORMAT: usize = 64;
    const HWFR_WIDTH: usize = 68;
    const HWFR_HEIGHT: usize = 72;
    const AV_HWDEVICE_TYPE_D3D11VA: c_int = 7;

    /// Paramètres des flux d'un `Encoder` (copies d'`AVCodecParameters`).
    pub(super) struct Streams {
        dir: std::path::PathBuf,
        list: Vec<(Ptr, Rational, String)>,
        api: Api,
    }

    // SAFETY : copies propres à cet objet ; après leur création, elles ne
    // sont plus que lues (`avcodec_parameters_copy` vers chaque conteneur),
    // y compris par plusieurs fils d'envoi à la fois (multistream).
    unsafe impl Send for Streams {}
    // SAFETY : voir ci-dessus.
    unsafe impl Sync for Streams {}

    impl Streams {
        pub(super) fn append(&mut self, mut other: Streams) -> usize {
            let at = self.list.len();
            self.list.append(&mut other.list);
            at
        }

        pub(super) fn head(&self, n: usize) -> Result<Streams, String> {
            let mut out = Streams { dir: self.dir.clone(), list: Vec::new(), api: Api::get(&self.dir)? };
            for (p, tb, title) in self.list.iter().take(n) {
                // SAFETY : copie d'un `AVCodecParameters` rempli.
                unsafe {
                    let mut c = (self.api.avcodec_parameters_alloc)();
                    if c.is_null() || (self.api.avcodec_parameters_copy)(c, *p) < 0 {
                        (self.api.avcodec_parameters_free)(&mut c);
                        return Err("paramètres du flux".into());
                    }
                    out.list.push((c, *tb, title.clone()));
                }
            }
            Ok(out)
        }
    }

    impl Drop for Streams {
        fn drop(&mut self) {
            for (p, ..) in &mut self.list {
                // SAFETY : alloué par avcodec_parameters_alloc.
                unsafe { (self.api.avcodec_parameters_free)(p) };
            }
        }
    }

    // SAFETY : le contexte n'est utilisé que par le fil qui possède le
    // `Writer` ; FFmpeg ne garde aucun état lié au fil appelant.
    unsafe impl Send for Writer {}

    impl Drop for Writer {
        fn drop(&mut self) {
            let a = &self.api;
            // SAFETY : pointeurs alloués par FFmpeg, libérés une fois.
            unsafe {
                if let Some((mut c, ..)) = self.video.take() {
                    (a.avcodec_free_context)(&mut c);
                }
                for t in &mut self.tracks {
                    (a.avcodec_free_context)(&mut t.ctx);
                }
                if !self.sws.is_null() {
                    (a.sws_freeContext)(self.sws);
                }
                if !self.frame.is_null() {
                    (a.av_frame_free)(&mut self.frame);
                }
                if let Some(mut g) = self.gpu.take() {
                    (a.av_frame_free)(&mut g.frame);
                    (a.av_buffer_unref)(&mut g.frames);
                }
                if !self.pkt.is_null() {
                    (a.av_packet_free)(&mut self.pkt);
                }
                for (p, ..) in &mut self.pars {
                    (a.avcodec_parameters_free)(p);
                }
                if !self.fmt.is_null() {
                    let ofmt = get::<Ptr>(self.fmt, FMT_OFORMAT);
                    if get::<c_int>(ofmt, OFMT_FLAGS) & AVFMT_NOFILE == 0 {
                        (a.avio_closep)(field(self.fmt, FMT_PB).cast());
                    }
                    (a.avformat_free_context)(self.fmt);
                }
            }
        }
    }

    /// Encodeurs qui prennent le NV12 tel quel (`AV_PIX_FMT_NV12` dans
    /// leurs formats) : le 4:2:0 8 bits leur est donné en NV12, comme le
    /// fait OBS, sans séparer les plans de chroma (mêmes échantillons).
    fn native_nv12(v: &VideoSpec) -> VideoSpec {
        const NV12_IN: [&str; 7] =
            ["h264_nvenc", "hevc_nvenc", "av1_nvenc", "h264_amf", "hevc_amf", "av1_amf", "libx264"];
        let mut v = v.clone();
        if v.pix_fmt == "yuv420p" && NV12_IN.contains(&v.codec.as_str()) {
            v.pix_fmt = "nv12".into();
        }
        v
    }

    fn color_names(c: ColorSpace) -> (&'static str, &'static str, &'static str) {
        match c {
            ColorSpace::Bt601 => ("smpte170m", "smpte170m", "smpte170m"),
            ColorSpace::Bt709 => ("bt709", "bt709", "bt709"),
            ColorSpace::Srgb => ("bt709", "iec61966-2-1", "bt709"),
        }
    }

    impl Writer {
        pub(super) fn open(dir: &Path, spec: &Spec) -> Result<Self, String> {
            let api = Api::get(dir)?;
            let url = cstr(&spec.url)?;
            let mut me = Self {
                api,
                fmt: std::ptr::null_mut(),
                video: None,
                pix_fmt: AV_PIX_FMT_YUV420P,
                sws: std::ptr::null_mut(),
                sws_size: (0, 0),
                sws_src: AV_PIX_FMT_RGBA,
                frame: std::ptr::null_mut(),
                force_key: false,
                color: (ColorSpace::Bt709, false),
                out_size: (0, 0),
                tracks: Vec::new(),
                pkt: std::ptr::null_mut(),
                bytes: 0,
                header: false,
                collect: None,
                pars: Vec::new(),
                gpu: None,
            };
            let a = &me.api;
            let format = spec.format.as_deref().map(cstr).transpose()?;
            // SAFETY : appels de FFmpeg sur des contextes qu'il alloue ;
            // champs aux positions de FFmpeg 8.
            unsafe {
                if spec.url.contains("://") {
                    (a.avformat_network_init)();
                }
                let r = (a.avformat_alloc_output_context2)(
                    &mut me.fmt,
                    std::ptr::null_mut(),
                    format.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()),
                    url.as_ptr(),
                );
                if r < 0 || me.fmt.is_null() {
                    me.fmt = std::ptr::null_mut();
                    return Err(a.err("conteneur inconnu", r));
                }
                let ofmt = get::<Ptr>(me.fmt, FMT_OFORMAT);
                let global = get::<c_int>(ofmt, OFMT_FLAGS) & AVFMT_GLOBALHEADER != 0;
                me.pkt = (a.av_packet_alloc)();
                if let Some(v) = &spec.video.as_ref().map(native_nv12) {
                    let (ctx, gpu) = me.open_video(v, global)?;
                    me.gpu = gpu;
                    let st = me.add_stream(ctx, "")?;
                    me.video = Some((ctx, st, Rational { num: v.fps.1 as c_int, den: v.fps.0 as c_int }));
                    me.color = (v.color, v.full_range);
                    me.out_size = (v.width, v.height);
                    let name = cstr(&v.pix_fmt)?;
                    me.pix_fmt = (me.api.av_get_pix_fmt)(name.as_ptr());
                }
                for t in &spec.audio {
                    let mut track = me.open_audio(t, global)?;
                    let added = me.add_stream(track.ctx, &t.title);
                    match added {
                        Ok(i) => track.stream = i,
                        Err(e) => {
                            (me.api.avcodec_free_context)(&mut track.ctx);
                            return Err(e);
                        }
                    }
                    me.tracks.push(track);
                }
                if get::<c_int>(ofmt, OFMT_FLAGS) & AVFMT_NOFILE == 0 {
                    let r = (me.api.avio_open2)(
                        field(me.fmt, FMT_PB).cast(),
                        url.as_ptr(),
                        AVIO_FLAG_WRITE,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    );
                    if r < 0 {
                        return Err(me.api.err("ouverture de la sortie", r));
                    }
                }
                let mut dict: Ptr = std::ptr::null_mut();
                if !spec.muxer.trim().is_empty() {
                    let m = cstr(spec.muxer.trim())?;
                    let (eq, sp) = (c"=", c" ");
                    (me.api.av_dict_parse_string)(&mut dict, m.as_ptr(), eq.as_ptr(), sp.as_ptr(), 0);
                }
                let r = (me.api.avformat_write_header)(me.fmt, &mut dict);
                (me.api.av_dict_free)(&mut dict);
                if r < 0 {
                    return Err(me.api.err("en-tête du conteneur", r));
                }
                me.header = true;
            }
            Ok(me)
        }

        /// Encodeurs seuls (`Encoder`) : les paquets sont gardés ; les
        /// paramètres des flux sont copiés pour les conteneurs à venir.
        pub(super) fn encoders(dir: &Path, spec: &Spec) -> Result<(Self, Streams), String> {
            let api = Api::get(dir)?;
            let url = cstr(&spec.url)?;
            let format = spec.format.as_deref().map(cstr).transpose()?;
            // SAFETY : chaînes terminées ; `av_guess_format` rend un
            // descripteur statique ou nul.
            let global = unsafe {
                let ofmt = (api.av_guess_format)(
                    format.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()),
                    url.as_ptr(),
                    std::ptr::null(),
                );
                if ofmt.is_null() {
                    return Err("conteneur inconnu".into());
                }
                get::<c_int>(ofmt, OFMT_FLAGS) & AVFMT_GLOBALHEADER != 0
            };
            let mut me = Self {
                api,
                fmt: std::ptr::null_mut(),
                video: None,
                pix_fmt: AV_PIX_FMT_YUV420P,
                sws: std::ptr::null_mut(),
                sws_size: (0, 0),
                sws_src: AV_PIX_FMT_RGBA,
                frame: std::ptr::null_mut(),
                force_key: false,
                color: (ColorSpace::Bt709, false),
                out_size: (0, 0),
                tracks: Vec::new(),
                pkt: std::ptr::null_mut(),
                bytes: 0,
                header: false,
                collect: Some(Vec::new()),
                pars: Vec::new(),
                gpu: None,
            };
            // SAFETY : comme `open`.
            unsafe {
                me.pkt = (me.api.av_packet_alloc)();
                if let Some(v) = &spec.video.as_ref().map(native_nv12) {
                    let (ctx, gpu) = me.open_video(v, global)?;
                    me.gpu = gpu;
                    let tb = Rational { num: v.fps.1 as c_int, den: v.fps.0 as c_int };
                    let st = me.add_par(ctx, tb, "")?;
                    me.video = Some((ctx, st, tb));
                    me.color = (v.color, v.full_range);
                    me.out_size = (v.width, v.height);
                    let name = cstr(&v.pix_fmt)?;
                    me.pix_fmt = (me.api.av_get_pix_fmt)(name.as_ptr());
                }
            }
            for t in &spec.audio {
                let mut track = me.open_audio(t, global)?;
                match me.add_par(track.ctx, track.tb, &t.title) {
                    Ok(i) => track.stream = i,
                    Err(e) => {
                        // SAFETY : contexte ouvert par `open_audio`.
                        unsafe { (me.api.avcodec_free_context)(&mut track.ctx) };
                        return Err(e);
                    }
                }
                me.tracks.push(track);
            }
            let mut list = Vec::new();
            for (p, tb, title) in &me.pars {
                // SAFETY : copie d'un `AVCodecParameters` rempli.
                unsafe {
                    let mut c = (me.api.avcodec_parameters_alloc)();
                    if c.is_null() || (me.api.avcodec_parameters_copy)(c, *p) < 0 {
                        (me.api.avcodec_parameters_free)(&mut c);
                        return Err("paramètres du flux".into());
                    }
                    list.push((c, *tb, title.clone()));
                }
            }
            let streams = Streams { dir: dir.to_owned(), list, api: Api::get(dir)? };
            Ok((me, streams))
        }

        /// Paramètres d'un flux sans conteneur.
        fn add_par(&mut self, ctx: Ptr, tb: Rational, title: &str) -> Result<usize, String> {
            let a = &self.api;
            // SAFETY : encodeur ouvert.
            unsafe {
                let mut p = (a.avcodec_parameters_alloc)();
                if p.is_null() {
                    return Err("paramètres du flux".into());
                }
                let r = (a.avcodec_parameters_from_context)(p, ctx);
                if r < 0 {
                    (a.avcodec_parameters_free)(&mut p);
                    return Err(a.err("paramètres du flux", r));
                }
                self.pars.push((p, tb, title.to_owned()));
            }
            Ok(self.pars.len() - 1)
        }

        pub(super) fn take(&mut self) -> Vec<Packet> {
            self.collect.as_mut().map(std::mem::take).unwrap_or_default()
        }

        /// Fin des encodeurs sans conteneur : derniers paquets.
        pub(super) fn finish_collect(mut self) -> Result<Vec<Packet>, String> {
            for i in 0..self.tracks.len() {
                self.flush_track(i, true)?;
            }
            if let Some((ctx, st, tb)) = self.video {
                self.drain(ctx, st, tb, std::ptr::null_mut())?;
            }
            for i in 0..self.tracks.len() {
                let (ctx, st, tb) = (self.tracks[i].ctx, self.tracks[i].stream, self.tracks[i].tb);
                self.drain(ctx, st, tb, std::ptr::null_mut())?;
            }
            Ok(self.take())
        }

        /// Réglages communs puis ouverture ; les réglages restés sans
        /// preneur sont signalés.
        ///
        /// # Safety
        /// `ctx` est un contexte d'encodage alloué pour `codec`.
        unsafe fn open_codec(&self, ctx: Ptr, codec: Ptr, opts: &[(String, String)]) -> Result<(), String> {
            let a = &self.api;
            let mut dict: Ptr = std::ptr::null_mut();
            for (k, v) in opts {
                let (ck, cv) = (cstr(k)?, cstr(v)?);
                // SAFETY : dictionnaire géré par FFmpeg.
                unsafe { (a.av_dict_set)(&mut dict, ck.as_ptr(), cv.as_ptr(), 0) };
            }
            // SAFETY : garanti par l'appelant.
            let r = unsafe { (a.avcodec_open2)(ctx, codec, &mut dict) };
            let mut left = Vec::new();
            let mut e: Ptr = std::ptr::null_mut();
            loop {
                // SAFETY : parcours du dictionnaire restant (`AV_DICT_IGNORE_SUFFIX`).
                e = unsafe { (a.av_dict_get)(dict, c"".as_ptr(), e, 2) };
                if e.is_null() {
                    break;
                }
                // SAFETY : `AVDictionaryEntry { char *key; char *value; }`.
                left.push(unsafe { CStr::from_ptr(get::<*const c_char>(e, 0)) }.to_string_lossy().into_owned());
            }
            // SAFETY : dictionnaire alloué par `av_dict_set`.
            unsafe { (a.av_dict_free)(&mut dict) };
            if r < 0 {
                return Err(a.err("ouverture de l'encodeur", r));
            }
            if !left.is_empty() {
                return Err(format!("réglages inconnus de l'encodeur : {}", left.join(", ")));
            }
            Ok(())
        }

        fn find(&self, name: &str) -> Result<Ptr, String> {
            let c = cstr(name)?;
            // SAFETY : nom terminé par un zéro.
            let codec = unsafe { (self.api.avcodec_find_encoder_by_name)(c.as_ptr()) };
            if codec.is_null() { Err(format!("encodeur « {name} » absent du FFmpeg d'OBS")) } else { Ok(codec) }
        }

        /// Contexte d'encodage vidéo ; NVENC et AMF en NV12 prennent leurs
        /// images sur le périphérique partagé s'il est sur une carte de
        /// leur fabricant (sinon, ou s'ils le refusent, des images en
        /// mémoire comme avant), comme OBS qui ne passe ses textures qu'à
        /// l'encodeur de la carte du rendu.
        fn open_video(&self, v: &VideoSpec, global: bool) -> Result<(Ptr, Option<Gpu>), String> {
            let vendor = if v.codec.ends_with("_nvenc") {
                Some(0x10de)
            } else if v.codec.ends_with("_amf") {
                Some(0x1002)
            } else {
                None
            };
            let dev = (vendor.is_some() && v.pix_fmt == "nv12" && std::env::var_os("OBS_RS_NO_GPU_INPUT").is_none())
                .then(|| GPU_DEVICE.lock().unwrap_or_else(|e| e.into_inner()).clone())
                .flatten()
                .filter(|d| Self::device_vendor(d) == vendor);
            if let Some(dev) = dev {
                match self.open_video_on(v, global, Some(&dev)) {
                    Ok(r) => return Ok(r),
                    Err(e) => log::warn!("{} : entrée GPU refusée ({e}), images relues", v.codec),
                }
            }
            self.open_video_on(v, global, None)
        }

        /// Fabricant (identifiant PCI) de la carte de `dev`.
        fn device_vendor(dev: &windows::Win32::Graphics::Direct3D11::ID3D11Device) -> Option<u32> {
            use windows::Win32::Graphics::Dxgi::IDXGIDevice;
            use windows::core::Interface;
            // SAFETY : appels COM sur un périphérique valide.
            unsafe { Some(dev.cast::<IDXGIDevice>().ok()?.GetAdapter().ok()?.GetDesc().ok()?.VendorId) }
        }

        /// Images Direct3D 11 NV12 de `v` sur `dev` (`AVHWFramesContext`).
        ///
        /// # Safety
        /// Positions des champs de FFmpeg 8, vérifiées en chemin.
        unsafe fn hw_frames(
            &self,
            v: &VideoSpec,
            dev: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
        ) -> Result<Gpu, String> {
            use windows::core::Interface;
            let a = &self.api;
            // SAFETY : objets alloués par FFmpeg ; le périphérique confié
            // (référence ajoutée) est libéré par FFmpeg avec son contexte.
            unsafe {
                let d3d11 = (a.av_get_pix_fmt)(c"d3d11".as_ptr());
                let mut dref = (a.av_hwdevice_ctx_alloc)(AV_HWDEVICE_TYPE_D3D11VA);
                if dref.is_null() || d3d11 < 0 {
                    return Err("périphérique D3D11 de FFmpeg".into());
                }
                let dctx = get::<Ptr>(dref, BUF_DATA);
                if get::<c_int>(dctx, HWDEV_TYPE) != AV_HWDEVICE_TYPE_D3D11VA {
                    (a.av_buffer_unref)(&mut dref);
                    return Err("disposition d'AVHWDeviceContext inattendue".into());
                }
                // AVD3D11VADeviceContext::device
                set::<Ptr>(get::<Ptr>(dctx, HWDEV_HWCTX), 0, dev.clone().into_raw());
                let r = (a.av_hwdevice_ctx_init)(dref);
                if r < 0 {
                    (a.av_buffer_unref)(&mut dref);
                    return Err(a.err("périphérique D3D11", r));
                }
                let mut frames = (a.av_hwframe_ctx_alloc)(dref);
                (a.av_buffer_unref)(&mut dref);
                if frames.is_null() {
                    return Err("images D3D11".into());
                }
                let fctx = get::<Ptr>(frames, BUF_DATA);
                if get::<Ptr>(fctx, HWFR_DEVICE_CTX) != dctx {
                    (a.av_buffer_unref)(&mut frames);
                    return Err("disposition d'AVHWFramesContext inattendue".into());
                }
                set::<c_int>(fctx, HWFR_POOL_SIZE, 0);
                set::<c_int>(fctx, HWFR_FORMAT, d3d11);
                set::<c_int>(fctx, HWFR_SW_FORMAT, AV_PIX_FMT_NV12);
                set::<c_int>(fctx, HWFR_WIDTH, v.width as c_int);
                set::<c_int>(fctx, HWFR_HEIGHT, v.height as c_int);
                let r = (a.av_hwframe_ctx_init)(frames);
                let frame = if r < 0 { std::ptr::null_mut() } else { (a.av_frame_alloc)() };
                let ctx = dev.GetImmediateContext().ok().and_then(|c| c.cast().ok());
                let mt = dev.cast().ok();
                match (frame.is_null(), ctx, mt) {
                    (false, Some(ctx), Some(mt)) => Ok(Gpu { frames, frame, ctx, mt }),
                    _ => {
                        let mut frame = frame;
                        if !frame.is_null() {
                            (a.av_frame_free)(&mut frame);
                        }
                        (a.av_buffer_unref)(&mut frames);
                        Err(if r < 0 { a.err("images D3D11", r) } else { "contexte D3D11".into() })
                    }
                }
            }
        }

        fn open_video_on(
            &self,
            v: &VideoSpec,
            global: bool,
            dev: Option<&windows::Win32::Graphics::Direct3D11::ID3D11Device>,
        ) -> Result<(Ptr, Option<Gpu>), String> {
            let a = &self.api;
            let codec = self.find(&v.codec)?;
            // SAFETY : encodeur trouvé.
            let mut ctx = unsafe { (a.avcodec_alloc_context3)(codec) };
            if ctx.is_null() {
                return Err("contexte d'encodage".into());
            }
            // SAFETY : contexte tout juste alloué.
            let gpu = match dev.map(|d| unsafe { self.hw_frames(v, d) }).transpose() {
                Ok(g) => g,
                Err(e) => {
                    // SAFETY : contexte alloué ci-dessus.
                    unsafe { (a.avcodec_free_context)(&mut ctx) };
                    return Err(e);
                }
            };
            let free_gpu = |g: Option<Gpu>| {
                if let Some(mut g) = g {
                    // SAFETY : objets de `hw_frames`, libérés une fois.
                    unsafe {
                        (a.av_frame_free)(&mut g.frame);
                        (a.av_buffer_unref)(&mut g.frames);
                    }
                }
            };
            let (prim, trc, matrix) = color_names(v.color);
            let pix = if gpu.is_some() { "d3d11".to_owned() } else { v.pix_fmt.clone() };
            let mut base = vec![
                ("video_size", format!("{}x{}", v.width, v.height)),
                ("pixel_format", pix),
                ("time_base", format!("{}/{}", v.fps.1, v.fps.0)),
                ("color_primaries", prim.to_owned()),
                ("color_trc", trc.to_owned()),
                ("colorspace", matrix.to_owned()),
                ("color_range", if v.full_range { "pc" } else { "tv" }.to_owned()),
            ];
            if global {
                base.push(("flags", "+global_header".to_owned()));
            }
            let res = (|| {
                for (k, val) in &base {
                    a.opt(ctx, k, val)?;
                }
                // `framerate` n'existe que pour certains encodeurs : facultatif.
                let _ = a.opt(ctx, "framerate", &format!("{}/{}", v.fps.0, v.fps.1));
                if let Some(g) = &gpu {
                    // `hw_frames_ctx`, juste avant `hw_device_ctx` ; la
                    // référence est libérée avec le contexte.
                    // SAFETY : contexte alloué, position vérifiée.
                    unsafe {
                        let off = hw_device_offset(a, ctx).ok_or("disposition d'AVCodecContext inattendue")?;
                        set::<Ptr>(ctx, off - 8, (a.av_buffer_ref)(g.frames));
                    }
                }
                // SAFETY : contexte alloué pour cet encodeur.
                unsafe { self.open_codec(ctx, codec, &v.options) }
            })();
            if let Err(e) = res {
                // SAFETY : contexte alloué ci-dessus.
                unsafe { (a.avcodec_free_context)(&mut ctx) };
                free_gpu(gpu);
                return Err(e);
            }
            Ok((ctx, gpu))
        }

        fn open_audio(&self, t: &AudioSpec, global: bool) -> Result<Track, String> {
            let a = &self.api;
            let codec = self.find(&t.codec)?;
            let layout = cstr(super::layout_name(t.channels))?;
            let mut last = String::new();
            // Le premier format d'échantillons accepté par l'encodeur.
            for fmt in [
                AV_SAMPLE_FMT_FLTP,
                AV_SAMPLE_FMT_FLT,
                AV_SAMPLE_FMT_S16,
                AV_SAMPLE_FMT_S16P,
                AV_SAMPLE_FMT_S32,
                AV_SAMPLE_FMT_S32P,
            ] {
                // SAFETY : encodeur trouvé.
                let mut ctx = unsafe { (a.avcodec_alloc_context3)(codec) };
                if ctx.is_null() {
                    return Err("contexte d'encodage".into());
                }
                let res = (|| {
                    // `sample_fmt` n'est pas une option : il suit
                    // `sample_rate` dans `AVCodecContext`, repéré par une
                    // valeur témoin.
                    const MARK: i32 = 0x3A5B_7C1D;
                    a.opt(ctx, "ar", &MARK.to_string())?;
                    // SAFETY : lecture dans les 1024 premiers octets du
                    // contexte, plus petit que `sizeof(AVCodecContext)`.
                    let at = (0..256usize)
                        .map(|i| i * 4)
                        .find(|&o| unsafe { get::<i32>(ctx, o) } == MARK)
                        .ok_or("position de sample_fmt introuvable")?;
                    // SAFETY : champ `sample_fmt` (entier) juste après.
                    unsafe { set::<c_int>(ctx, at + 4, fmt) };
                    a.opt(ctx, "ar", &t.sample_rate.to_string())?;
                    a.opt(ctx, "ch_layout", super::layout_name(t.channels))?;
                    a.opt(ctx, "time_base", &format!("1/{}", t.sample_rate))?;
                    if t.bitrate > 0 {
                        a.opt(ctx, "b", &(u64::from(t.bitrate) * 1000).to_string())?;
                    }
                    if global {
                        a.opt(ctx, "flags", "+global_header")?;
                    }
                    // SAFETY : contexte alloué pour cet encodeur.
                    unsafe { self.open_codec(ctx, codec, &t.options) }
                })();
                match res {
                    Ok(()) => {
                        let mut fs = 0i64;
                        // SAFETY : contexte ouvert ; `frame_size` est une option.
                        unsafe { (a.av_opt_get_int)(ctx, c"frame_size".as_ptr(), 0, &mut fs) };
                        // Le flux est ajouté par l'appelant.
                        return Ok(Track {
                            ctx,
                            stream: usize::MAX,
                            tb: Rational { num: 1, den: t.sample_rate as c_int },
                            // PCM : pas de taille imposée.
                            frame_size: if fs > 0 { fs as usize } else { 1024 },
                            sample_fmt: fmt,
                            layout,
                            channels: t.channels as usize,
                            fifo: vec![Vec::new(); t.channels as usize],
                            next_pts: None,
                        });
                    }
                    Err(e) => {
                        // SAFETY : contexte alloué ci-dessus.
                        unsafe { (a.avcodec_free_context)(&mut ctx) };
                        last = e;
                    }
                }
            }
            Err(last)
        }

        /// Nouveau flux du conteneur, paramètres pris de l'encodeur ouvert.
        fn add_stream(&self, ctx: Ptr, title: &str) -> Result<usize, String> {
            let a = &self.api;
            // SAFETY : contexte de sortie et encodeur ouverts.
            unsafe {
                let st = (a.avformat_new_stream)(self.fmt, std::ptr::null_mut());
                if st.is_null() {
                    return Err("nouveau flux".into());
                }
                let r = (a.avcodec_parameters_from_context)(get::<Ptr>(st, ST_CODECPAR), ctx);
                if r < 0 {
                    return Err(a.err("paramètres du flux", r));
                }
                if !title.is_empty() {
                    let v = cstr(title)?;
                    (a.av_dict_set)(field(st, ST_METADATA).cast(), c"title".as_ptr(), v.as_ptr(), 0);
                }
                Ok(get::<c_int>(self.fmt, FMT_NB_STREAMS) as usize - 1)
            }
        }

        fn stream_tb(&self, i: usize) -> Rational {
            if self.fmt.is_null() {
                return self.pars[i].1;
            }
            // SAFETY : `i < nb_streams`.
            unsafe { get::<Rational>(*get::<*const Ptr>(self.fmt, FMT_STREAMS).add(i), ST_TIME_BASE) }
        }

        /// Envoie une image (ou la fin, `frame` nul) et écrit les paquets.
        fn drain(&mut self, ctx: Ptr, stream: usize, tb: Rational, frame: Ptr) -> Result<(), String> {
            let a = &self.api;
            // SAFETY : encodeur ouvert, image prête ou nulle.
            let r = unsafe { (a.avcodec_send_frame)(ctx, frame) };
            if r < 0 && r != AVERROR_EOF {
                return Err(a.err("encodage", r));
            }
            let st_tb = self.stream_tb(stream);
            loop {
                // SAFETY : paquet alloué.
                let r = unsafe { (a.avcodec_receive_packet)(ctx, self.pkt) };
                if r == -EAGAIN || r == AVERROR_EOF {
                    return Ok(());
                }
                if r < 0 {
                    return Err(a.err("encodage", r));
                }
                if let Some(out) = self.collect.as_mut() {
                    // SAFETY : paquet reçu de l'encodeur ; `data` a `size` octets.
                    unsafe {
                        let size = get::<c_int>(self.pkt, PKT_SIZE).max(0) as usize;
                        let data = get::<*const u8>(self.pkt, PKT_DATA);
                        let video = self.video.is_some_and(|v| v.1 == stream);
                        let flags = get::<c_int>(self.pkt, PKT_FLAGS);
                        let key = !video || flags & AV_PKT_FLAG_KEY != 0;
                        out.push(Packet {
                            stream,
                            data: if data.is_null() {
                                Vec::new()
                            } else {
                                std::slice::from_raw_parts(data, size).to_vec()
                            },
                            pts: get::<i64>(self.pkt, PKT_PTS),
                            dts: get::<i64>(self.pkt, PKT_DTS),
                            duration: get::<i64>(self.pkt, PKT_DURATION),
                            key,
                            video,
                            priority: if key {
                                3
                            } else if flags & AV_PKT_FLAG_DISPOSABLE != 0 {
                                0
                            } else {
                                2
                            },
                            tb: (tb.num, tb.den),
                        });
                        self.bytes += size as u64;
                        (a.av_packet_unref)(self.pkt);
                    }
                    continue;
                }
                // SAFETY : paquet reçu de l'encodeur.
                unsafe {
                    set::<c_int>(self.pkt, PKT_STREAM_INDEX, stream as c_int);
                    (a.av_packet_rescale_ts)(self.pkt, tb, st_tb);
                    self.bytes += get::<c_int>(self.pkt, PKT_SIZE).max(0) as u64;
                    let w = (a.av_interleaved_write_frame)(self.fmt, self.pkt);
                    (a.av_packet_unref)(self.pkt);
                    if w < 0 {
                        return Err(a.err("écriture", w));
                    }
                }
            }
        }

        /// Une image : RGBA (`4 × w × h` octets) ou NV12 converti par le GPU
        /// (`w × h × 3 / 2` octets, plan Y puis UV entrelacé). Le NV12 va
        /// tel quel à un encodeur en NV12, ses plans séparés pour un
        /// encodeur en YUV 4:2:0 ; le reste passe par swscale.
        pub(super) fn video(&mut self, data: &[u8], w: u32, h: u32, pts: i64) -> Result<(), String> {
            let Some((ctx, stream, tb)) = self.video else { return Ok(()) };
            let (wu, hu) = (w as usize, h as usize);
            let nv12 = w.is_multiple_of(2) && h.is_multiple_of(2) && data.len() == wu * hu * 3 / 2;
            if w == 0 || h == 0 || !nv12 && data.len() < wu * hu * 4 {
                return Err("image incomplète".into());
            }
            let a = &self.api;
            // SAFETY : image allouée par FFmpeg aux dimensions et au format
            // de l'encodeur, écrite dans ses plans (`linesize`) ; contexte de
            // conversion recréé à la taille et au format reçus.
            unsafe {
                if self.frame.is_null() {
                    self.frame = (a.av_frame_alloc)();
                    if self.frame.is_null() {
                        return Err("image".into());
                    }
                    set::<c_int>(self.frame, FR_WIDTH, self.out_size.0 as c_int);
                    set::<c_int>(self.frame, FR_HEIGHT, self.out_size.1 as c_int);
                    set::<c_int>(self.frame, FR_FORMAT, self.pix_fmt);
                    let r = (a.av_frame_get_buffer)(self.frame, 0);
                    if r < 0 {
                        (a.av_frame_free)(&mut self.frame);
                        return Err(a.err("image", r));
                    }
                } else {
                    let r = (a.av_frame_make_writable)(self.frame);
                    if r < 0 {
                        return Err(a.err("image", r));
                    }
                }
                let frame = self.frame;
                let dst = get::<[*mut u8; 8]>(frame, FR_DATA);
                let line = get::<[c_int; 8]>(frame, FR_LINESIZE);
                let same = self.out_size == (w, h);
                let plane = |p: usize, rows: usize, bytes: usize, src: &[u8]| {
                    for y in 0..rows {
                        std::ptr::copy_nonoverlapping(
                            src.as_ptr().add(y * bytes),
                            dst[p].offset(y as isize * line[p] as isize),
                            bytes,
                        );
                    }
                };
                if nv12 && same && self.pix_fmt == AV_PIX_FMT_NV12 {
                    plane(0, hu, wu, data);
                    plane(1, hu / 2, wu, &data[wu * hu..]);
                } else if nv12 && same && self.pix_fmt == AV_PIX_FMT_YUV420P {
                    plane(0, hu, wu, data);
                    let uv = &data[wu * hu..];
                    for y in 0..hu / 2 {
                        let src = &uv[y * wu..][..wu];
                        let u = std::slice::from_raw_parts_mut(dst[1].offset(y as isize * line[1] as isize), wu / 2);
                        let v = std::slice::from_raw_parts_mut(dst[2].offset(y as isize * line[2] as isize), wu / 2);
                        for (x, pair) in src.as_chunks::<2>().0.iter().enumerate() {
                            u[x] = pair[0];
                            v[x] = pair[1];
                        }
                    }
                } else {
                    let src_fmt = if nv12 { AV_PIX_FMT_NV12 } else { AV_PIX_FMT_RGBA };
                    if self.sws.is_null() || self.sws_size != (w, h) || self.sws_src != src_fmt {
                        if !self.sws.is_null() {
                            (a.sws_freeContext)(self.sws);
                        }
                        let (ow, oh) = self.out_size;
                        self.sws = (a.sws_getContext)(
                            w as c_int,
                            h as c_int,
                            src_fmt,
                            ow as c_int,
                            oh as c_int,
                            self.pix_fmt,
                            SWS_BICUBIC | SWS_ACCURATE_RND | SWS_FULL_CHR_H_INP,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        );
                        if self.sws.is_null() {
                            return Err("conversion des couleurs".into());
                        }
                        let cs = if self.color.0 == ColorSpace::Bt601 { SWS_CS_ITU601 } else { SWS_CS_ITU709 };
                        let table = (a.sws_getCoefficients)(cs);
                        // Le NV12 du GPU est déjà dans la plage de la sortie.
                        let src_range = if nv12 { c_int::from(self.color.1) } else { 1 };
                        (a.sws_setColorspaceDetails)(
                            self.sws,
                            table,
                            src_range,
                            table,
                            c_int::from(self.color.1),
                            0,
                            1 << 16,
                            1 << 16,
                        );
                        self.sws_size = (w, h);
                        self.sws_src = src_fmt;
                    }
                    let (src, stride): ([*const u8; 2], [c_int; 2]) = if nv12 {
                        ([data.as_ptr(), data.as_ptr().add(wu * hu)], [w as c_int, w as c_int])
                    } else {
                        ([data.as_ptr(), std::ptr::null()], [(4 * w) as c_int, 0])
                    };
                    (a.sws_scale)(
                        self.sws,
                        src.as_ptr(),
                        stride.as_ptr(),
                        0,
                        h as c_int,
                        field(frame, FR_DATA).cast(),
                        field(frame, FR_LINESIZE).cast(),
                    );
                }
                set::<i64>(frame, FR_PTS, pts);
                set::<c_int>(frame, FR_PICT_TYPE, if std::mem::take(&mut self.force_key) { 1 } else { 0 });
                if let Some(g) = &self.gpu {
                    // Image en mémoire pour un encodeur à entrée GPU :
                    // envoyée dans une de ses images Direct3D 11.
                    let hw = g.frame;
                    let r = (a.av_hwframe_get_buffer)(g.frames, hw, 0);
                    if r < 0 {
                        return Err(a.err("image D3D11", r));
                    }
                    let r = (a.av_hwframe_transfer_data)(hw, frame, 0);
                    if r < 0 {
                        (a.av_frame_unref)(hw);
                        return Err(a.err("envoi de l'image", r));
                    }
                    set::<i64>(hw, FR_PTS, pts);
                    set::<c_int>(hw, FR_PICT_TYPE, get::<c_int>(frame, FR_PICT_TYPE));
                    let r = self.drain(ctx, stream, tb, hw);
                    (self.api.av_frame_unref)(hw);
                    return r;
                }
                self.drain(ctx, stream, tb, frame)
            }
        }

        /// Une image restée sur le GPU : copiée (sur le GPU, après sa
        /// barrière) dans une image Direct3D 11 de l'encodeur.
        pub(super) fn video_gpu(&mut self, f: &dyn super::GpuFrame, pts: i64) -> Result<(), String> {
            use windows::Win32::Graphics::Direct3D11::ID3D11Resource;
            use windows::core::Interface;
            let Some((ctx, stream, tb)) = self.video else { return Ok(()) };
            let Some(g) = &self.gpu else { return Err("encodeur sans entrée GPU".into()) };
            if f.size() != self.out_size {
                return Err("taille de l'image GPU".into());
            }
            let a = &self.api;
            let hw = g.frame;
            // SAFETY : image allouée par le pool de FFmpeg : `data[0]` est
            // sa texture, `data[1]` sa tranche ; copie faite sous le verrou
            // du périphérique, qui est celui de la texture partagée.
            unsafe {
                let r = (a.av_hwframe_get_buffer)(g.frames, hw, 0);
                if r < 0 {
                    return Err(a.err("image D3D11", r));
                }
                let data = get::<[Ptr; 8]>(hw, FR_DATA);
                let Some(dst) = ID3D11Resource::from_raw_borrowed(&data[0]) else {
                    (a.av_frame_unref)(hw);
                    return Err("image D3D11 vide".into());
                };
                let (fence, value) = f.ready();
                g.mt.Enter();
                let _ = g.ctx.Wait(fence, value);
                g.ctx.CopySubresourceRegion(dst, data[1] as usize as u32, 0, 0, 0, f.texture(), 0, None);
                f.copied(&g.ctx);
                g.ctx.Flush();
                g.mt.Leave();
                set::<i64>(hw, FR_PTS, pts);
                set::<c_int>(hw, FR_PICT_TYPE, if std::mem::take(&mut self.force_key) { 1 } else { 0 });
                let r = self.drain(ctx, stream, tb, hw);
                (self.api.av_frame_unref)(hw);
                r
            }
        }

        pub(super) fn audio(&mut self, track: usize, planes: &[&[f32]], pts: i64) -> Result<(), String> {
            let Some(t) = self.tracks.get_mut(track) else { return Ok(()) };
            let frames = planes.first().map_or(0, |p| p.len());
            let queued = t.fifo.first().map_or(0, Vec::len) as i64;
            match t.next_pts {
                None => t.next_pts = Some(pts),
                Some(start) => {
                    // Trou : silence jusqu'à la position reçue.
                    let gap = pts - (start + queued);
                    if gap > 0 {
                        for p in &mut t.fifo {
                            p.extend(std::iter::repeat_n(0.0, gap as usize));
                        }
                    }
                }
            }
            for (ch, p) in t.fifo.iter_mut().enumerate() {
                match planes.get(ch).or(planes.first()) {
                    Some(src) => p.extend_from_slice(&src[..frames.min(src.len())]),
                    None => p.extend(std::iter::repeat_n(0.0, frames)),
                }
            }
            self.flush_track(track, false)
        }

        /// Encode les blocs complets (tous, avec la fin, si `last`).
        fn flush_track(&mut self, track: usize, last: bool) -> Result<(), String> {
            loop {
                let t = &mut self.tracks[track];
                let have = t.fifo.first().map_or(0, Vec::len);
                let n = if have >= t.frame_size {
                    t.frame_size
                } else if last && have > 0 {
                    have
                } else {
                    return Ok(());
                };
                let pts = t.next_pts.unwrap_or(0);
                let chunk: Vec<Vec<f32>> = t.fifo.iter_mut().map(|p| p.drain(..n).collect()).collect();
                t.next_pts = Some(pts + n as i64);
                let (ctx, stream, tb, fmt, channels) = (t.ctx, t.stream, t.tb, t.sample_fmt, t.channels);
                let layout = t.layout.clone();
                let a = &self.api;
                // SAFETY : image audio allouée par FFmpeg au format de
                // l'encodeur ; écritures dans ses plans à leur taille.
                unsafe {
                    let mut frame = (a.av_frame_alloc)();
                    if frame.is_null() {
                        return Err("image audio".into());
                    }
                    set::<c_int>(frame, FR_NB_SAMPLES, n as c_int);
                    set::<c_int>(frame, FR_FORMAT, fmt);
                    (a.av_channel_layout_from_string)(field(frame, FR_CH_LAYOUT), layout.as_ptr());
                    let r = (a.av_frame_get_buffer)(frame, 0);
                    if r < 0 {
                        (a.av_frame_free)(&mut frame);
                        return Err(a.err("image audio", r));
                    }
                    let data = |i: usize| get::<*mut u8>(frame, FR_DATA + 8 * i);
                    match fmt {
                        AV_SAMPLE_FMT_FLTP | AV_SAMPLE_FMT_S16P | AV_SAMPLE_FMT_S32P => {
                            for (ch, p) in chunk.iter().enumerate().take(channels.min(8)) {
                                write_samples(fmt, data(ch), p.iter().copied());
                            }
                        }
                        _ => {
                            let inter = (0..n).flat_map(|i| chunk.iter().map(move |p| p[i]));
                            write_samples(fmt, data(0), inter);
                        }
                    }
                    set::<i64>(frame, FR_PTS, pts);
                    let res = self.drain(ctx, stream, tb, frame);
                    (self.api.av_frame_free)(&mut frame);
                    res?;
                }
            }
        }

        pub(super) fn finish(mut self) -> Result<(), String> {
            let mut first_err = None;
            for i in 0..self.tracks.len() {
                if let Err(e) = self.flush_track(i, true) {
                    first_err.get_or_insert(e);
                }
            }
            if let Some((ctx, st, tb)) = self.video
                && let Err(e) = self.drain(ctx, st, tb, std::ptr::null_mut())
            {
                first_err.get_or_insert(e);
            }
            for i in 0..self.tracks.len() {
                let (ctx, st, tb) = (self.tracks[i].ctx, self.tracks[i].stream, self.tracks[i].tb);
                if let Err(e) = self.drain(ctx, st, tb, std::ptr::null_mut()) {
                    first_err.get_or_insert(e);
                }
            }
            if self.header {
                // SAFETY : en-tête écrit.
                let r = unsafe { (self.api.av_write_trailer)(self.fmt) };
                if r < 0 {
                    first_err.get_or_insert(self.api.err("fin du conteneur", r));
                }
            }
            first_err.map_or(Ok(()), Err)
        }
    }

    #[repr(C)]
    struct InterruptCb {
        callback: extern "C" fn(Ptr) -> c_int,
        opaque: Ptr,
    }

    /// `AVIOInterruptCB` : vrai quand l'arrêt est demandé.
    extern "C" fn interrupted(p: Ptr) -> c_int {
        // SAFETY : `p` vient d'un `Arc<AtomicBool>` gardé par le `Muxer`.
        c_int::from(unsafe { &*p.cast::<AtomicBool>() }.load(Ordering::Acquire))
    }

    pub(super) struct Muxer {
        api: Api,
        fmt: Ptr,
        pkt: Ptr,
        tbs: Vec<Rational>,
        header: bool,
        pub(super) bytes: u64,
        _cancel: Arc<AtomicBool>,
        _cb: Box<InterruptCb>,
    }

    // SAFETY : utilisé par le seul fil qui le possède.
    unsafe impl Send for Muxer {}

    impl Drop for Muxer {
        fn drop(&mut self) {
            let a = &self.api;
            // SAFETY : pointeurs alloués par FFmpeg, libérés une fois.
            unsafe {
                if !self.pkt.is_null() {
                    (a.av_packet_free)(&mut self.pkt);
                }
                if !self.fmt.is_null() {
                    let ofmt = get::<Ptr>(self.fmt, FMT_OFORMAT);
                    if get::<c_int>(ofmt, OFMT_FLAGS) & AVFMT_NOFILE == 0 {
                        (a.avio_closep)(field(self.fmt, FMT_PB).cast());
                    }
                    (a.avformat_free_context)(self.fmt);
                }
            }
        }
    }

    impl Muxer {
        pub(super) fn open(
            dir: &Path,
            streams: &Streams,
            url: &str,
            format: Option<&str>,
            muxer: &str,
            io: &[(String, String)],
            cancel: Arc<AtomicBool>,
        ) -> Result<Self, String> {
            let _ = &streams.dir;
            let api = Api::get(dir)?;
            let cb = Box::new(InterruptCb { callback: interrupted, opaque: Arc::as_ptr(&cancel).cast_mut().cast() });
            let mut me = Self {
                api,
                fmt: std::ptr::null_mut(),
                pkt: std::ptr::null_mut(),
                tbs: Vec::new(),
                header: false,
                bytes: 0,
                _cancel: cancel,
                _cb: cb,
            };
            let curl = cstr(url)?;
            let format = format.map(cstr).transpose()?;
            let a = &me.api;
            // SAFETY : contextes alloués par FFmpeg, champs aux positions de
            // FFmpeg 8 ; le rappel d'interruption vit autant que `me`.
            unsafe {
                if url.contains("://") {
                    (a.avformat_network_init)();
                }
                let r = (a.avformat_alloc_output_context2)(
                    &mut me.fmt,
                    std::ptr::null_mut(),
                    format.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()),
                    curl.as_ptr(),
                );
                if r < 0 || me.fmt.is_null() {
                    me.fmt = std::ptr::null_mut();
                    return Err(a.err("conteneur inconnu", r));
                }
                me.pkt = (a.av_packet_alloc)();
                for (par, tb, title) in &streams.list {
                    let st = (a.avformat_new_stream)(me.fmt, std::ptr::null_mut());
                    if st.is_null() {
                        return Err("nouveau flux".into());
                    }
                    let r = (a.avcodec_parameters_copy)(get::<Ptr>(st, ST_CODECPAR), *par);
                    if r < 0 {
                        return Err(a.err("paramètres du flux", r));
                    }
                    set::<Rational>(st, ST_TIME_BASE, *tb);
                    if !title.is_empty() {
                        let v = cstr(title)?;
                        (a.av_dict_set)(field(st, ST_METADATA).cast(), c"title".as_ptr(), v.as_ptr(), 0);
                    }
                }
                let ofmt = get::<Ptr>(me.fmt, FMT_OFORMAT);
                if get::<c_int>(ofmt, OFMT_FLAGS) & AVFMT_NOFILE == 0 {
                    let mut dict: Ptr = std::ptr::null_mut();
                    for (k, v) in io {
                        let (ck, cv) = (cstr(k)?, cstr(v)?);
                        (a.av_dict_set)(&mut dict, ck.as_ptr(), cv.as_ptr(), 0);
                    }
                    let r = (a.avio_open2)(
                        field(me.fmt, FMT_PB).cast(),
                        curl.as_ptr(),
                        AVIO_FLAG_WRITE,
                        (&raw const *me._cb).cast_mut().cast(),
                        &mut dict,
                    );
                    (a.av_dict_free)(&mut dict);
                    if r < 0 {
                        return Err(a.err("connexion", r));
                    }
                }
                let mut dict: Ptr = std::ptr::null_mut();
                if !muxer.trim().is_empty() {
                    let m = cstr(muxer.trim())?;
                    (a.av_dict_parse_string)(&mut dict, m.as_ptr(), c"=".as_ptr(), c" ".as_ptr(), 0);
                }
                let r = (a.avformat_write_header)(me.fmt, &mut dict);
                (a.av_dict_free)(&mut dict);
                if r < 0 {
                    return Err(a.err("en-tête du conteneur", r));
                }
                me.header = true;
                let n = get::<c_int>(me.fmt, FMT_NB_STREAMS) as usize;
                let list = get::<*const Ptr>(me.fmt, FMT_STREAMS);
                me.tbs = (0..n).map(|i| get::<Rational>(*list.add(i), ST_TIME_BASE)).collect();
            }
            Ok(me)
        }

        pub(super) fn write(&mut self, p: &Packet) -> Result<(), String> {
            let Some(&st_tb) = self.tbs.get(p.stream) else { return Ok(()) };
            let a = &self.api;
            // SAFETY : paquet alloué ; `av_new_packet` réserve `size` octets.
            unsafe {
                let r = (a.av_new_packet)(self.pkt, p.data.len() as c_int);
                if r < 0 {
                    return Err(a.err("paquet", r));
                }
                std::ptr::copy_nonoverlapping(p.data.as_ptr(), get::<*mut u8>(self.pkt, PKT_DATA), p.data.len());
                set::<i64>(self.pkt, PKT_PTS, p.pts);
                set::<i64>(self.pkt, PKT_DTS, p.dts);
                set::<i64>(self.pkt, PKT_DURATION, p.duration);
                set::<c_int>(self.pkt, PKT_FLAGS, if p.key { AV_PKT_FLAG_KEY } else { 0 });
                set::<c_int>(self.pkt, PKT_STREAM_INDEX, p.stream as c_int);
                (a.av_packet_rescale_ts)(self.pkt, Rational { num: p.tb.0, den: p.tb.1 }, st_tb);
                let w = (a.av_interleaved_write_frame)(self.fmt, self.pkt);
                (a.av_packet_unref)(self.pkt);
                if w < 0 {
                    return Err(a.err("envoi", w));
                }
            }
            self.bytes += p.data.len() as u64;
            Ok(())
        }

        pub(super) fn finish(mut self) -> Result<(), String> {
            if self.header {
                self.header = false;
                // SAFETY : en-tête écrit.
                let r = unsafe { (self.api.av_write_trailer)(self.fmt) };
                if r < 0 {
                    return Err(self.api.err("fin du conteneur", r));
                }
            }
            Ok(())
        }
    }

    /// Écrit des échantillons flottants au format d'avcodec.
    ///
    /// # Safety
    /// `dst` peut recevoir autant d'échantillons que `it` en donne.
    unsafe fn write_samples(fmt: c_int, dst: *mut u8, it: impl Iterator<Item = f32>) {
        for (i, s) in it.enumerate() {
            let s = s.clamp(-1.0, 1.0);
            // SAFETY : garanti par l'appelant.
            unsafe {
                match fmt {
                    AV_SAMPLE_FMT_S16 | AV_SAMPLE_FMT_S16P => {
                        dst.cast::<i16>().add(i).write_unaligned((s * 32767.0).round() as i16)
                    }
                    AV_SAMPLE_FMT_S32 | AV_SAMPLE_FMT_S32P => {
                        dst.cast::<i32>().add(i).write_unaligned((f64::from(s) * 2147483647.0).round() as i32)
                    }
                    _ => dst.cast::<f32>().add(i).write_unaligned(s),
                }
            }
        }
    }

    pub(super) fn first_frame(dir: &Path, path: &str) -> Option<(u32, u32, Vec<u8>)> {
        let a = Api::get(dir).ok()?;
        let p = cstr(path).ok()?;
        // SAFETY : lecture et décodage par FFmpeg ; champs aux positions de
        // FFmpeg 8 ; image convertie dans un tampon à sa taille.
        unsafe {
            let mut fmt: Ptr = std::ptr::null_mut();
            if (a.avformat_open_input)(&mut fmt, p.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut()) < 0 {
                return None;
            }
            (a.avformat_find_stream_info)(fmt, std::ptr::null_mut());
            let par = get::<Ptr>(*get::<*const Ptr>(fmt, FMT_STREAMS), ST_CODECPAR);
            let codec = (a.avcodec_find_decoder)(get::<c_int>(par, PAR_CODEC_ID));
            let mut ctx = (a.avcodec_alloc_context3)(codec);
            let mut out = None;
            if !codec.is_null()
                && (a.avcodec_parameters_to_context)(ctx, par) >= 0
                && (a.avcodec_open2)(ctx, codec, std::ptr::null_mut()) >= 0
            {
                let mut pkt = (a.av_packet_alloc)();
                let mut frame = (a.av_frame_alloc)();
                while out.is_none() && (a.av_read_frame)(fmt, pkt) >= 0 {
                    if get::<c_int>(pkt, PKT_STREAM_INDEX) == 0 {
                        (a.avcodec_send_packet)(ctx, pkt);
                    }
                    (a.av_packet_unref)(pkt);
                    if (a.avcodec_receive_frame)(ctx, frame) >= 0 {
                        let (w, h) = (get::<c_int>(frame, FR_WIDTH), get::<c_int>(frame, FR_HEIGHT));
                        let sws = (a.sws_getContext)(
                            w,
                            h,
                            get::<c_int>(frame, FR_FORMAT),
                            w,
                            h,
                            AV_PIX_FMT_RGBA,
                            SWS_BICUBIC | SWS_ACCURATE_RND,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        );
                        if !sws.is_null() {
                            // Matrice et plage de l'image (`colorspace`, `color_range`).
                            let cs =
                                if get::<c_int>(frame, FR_COLORSPACE) == 1 { SWS_CS_ITU709 } else { SWS_CS_ITU601 };
                            let full = c_int::from(get::<c_int>(frame, FR_COLOR_RANGE) == 2);
                            let table = (a.sws_getCoefficients)(cs);
                            (a.sws_setColorspaceDetails)(sws, table, full, table, 1, 0, 1 << 16, 1 << 16);
                            let mut rgba = vec![0u8; (w * h * 4) as usize];
                            let dst = [rgba.as_mut_ptr()];
                            let stride = [w * 4];
                            (a.sws_scale)(
                                sws,
                                field(frame, FR_DATA).cast(),
                                field(frame, FR_LINESIZE).cast(),
                                0,
                                h,
                                dst.as_ptr(),
                                stride.as_ptr(),
                            );
                            (a.sws_freeContext)(sws);
                            out = Some((w as u32, h as u32, rgba));
                        }
                    }
                }
                (a.av_frame_free)(&mut frame);
                (a.av_packet_free)(&mut pkt);
            }
            (a.avcodec_free_context)(&mut ctx);
            (a.avformat_close_input)(&mut fmt);
            out
        }
    }

    pub(super) fn probe(dir: &Path, path: &str, opts: &[(&str, &str)]) -> Option<(String, Vec<(String, u64)>)> {
        let a = Api::get(dir).ok()?;
        let p = cstr(path).ok()?;
        // SAFETY : lecture d'un fichier par FFmpeg ; champs aux positions
        // de FFmpeg 8.
        unsafe {
            let mut ctx: Ptr = std::ptr::null_mut();
            let mut dict: Ptr = std::ptr::null_mut();
            for (k, v) in opts {
                let (ck, cv) = (cstr(k).ok()?, cstr(v).ok()?);
                (a.av_dict_set)(&mut dict, ck.as_ptr(), cv.as_ptr(), 0);
            }
            if path.contains("://") {
                (a.avformat_network_init)();
            }
            let r = (a.avformat_open_input)(&mut ctx, p.as_ptr(), std::ptr::null_mut(), (&raw mut dict).cast());
            (a.av_dict_free)(&mut dict);
            if r < 0 {
                return None;
            }
            (a.avformat_find_stream_info)(ctx, std::ptr::null_mut());
            let ifmt = get::<Ptr>(ctx, FMT_IFORMAT);
            let name = CStr::from_ptr(get::<*const c_char>(ifmt, IFMT_NAME)).to_string_lossy().into_owned();
            let n = get::<c_int>(ctx, FMT_NB_STREAMS) as usize;
            let streams = get::<*const Ptr>(ctx, FMT_STREAMS);
            let mut out: Vec<(String, u64)> = (0..n)
                .map(|i| {
                    let par = get::<Ptr>(*streams.add(i), ST_CODECPAR);
                    let id = get::<c_int>(par, PAR_CODEC_ID);
                    (CStr::from_ptr((a.avcodec_get_name)(id)).to_string_lossy().into_owned(), 0)
                })
                .collect();
            let mut pkt = (a.av_packet_alloc)();
            while (a.av_read_frame)(ctx, pkt) >= 0 {
                let i = get::<c_int>(pkt, PKT_STREAM_INDEX) as usize;
                if let Some(s) = out.get_mut(i) {
                    s.1 += 1;
                }
                (a.av_packet_unref)(pkt);
            }
            (a.av_packet_free)(&mut pkt);
            (a.avformat_close_input)(&mut ctx);
            Some((name, out))
        }
    }

    // ------------------------------------------------------ lecture de médias

    // AVFormatContext (avformat 62) : `start_time`, `duration` en µs.
    const FMT_START_TIME: usize = 96;
    const FMT_DURATION: usize = 104;
    // `flags`, `fps_probe_size`, `error_recognition`, `interrupt_callback`.
    #[cfg(test)]
    const FMT_FLAGS: usize = 128;
    const FMT_FPS_PROBE_SIZE: usize = 208;
    const FMT_ERROR_RECOGNITION: usize = 212;
    const FMT_INTERRUPT: usize = 216;
    // AVFrame : `sample_rate`, `flags`, `best_effort_timestamp`, `duration`.
    const FR_SAMPLE_RATE: usize = 180;
    const FR_FLAGS: usize = 276;
    const FR_BEST_EFFORT: usize = 304;
    const FR_DURATION: usize = 408;
    const AV_FRAME_FLAG_KEY: c_int = 1 << 1;
    const PAR_CODEC_TYPE: usize = 0;
    const AVMEDIA_TYPE_VIDEO: c_int = 0;
    const AVMEDIA_TYPE_AUDIO: c_int = 1;
    const AVSEEK_FLAG_BACKWARD: c_int = 1;
    const AVSEEK_FLAG_FRAME: c_int = 8;
    const AV_NOPTS_VALUE: i64 = i64::MIN;
    const ST_NB_FRAMES: usize = 56;
    const ST_AVG_FRAME_RATE: usize = 88;

    use super::MediaFrame as Decoded;

    /// Flux décodé d'un média (`struct mp_decode`).
    struct DecTrack {
        index: c_int,
        ctx: Ptr,
        time_base: Rational,
        packets: std::collections::VecDeque<Ptr>,
        /// Paquet de fin envoyé (`eof`).
        drained: bool,
        done: bool,
    }

    /// Média ouvert (`init_avformat`, `mp_decode_init`).
    pub(crate) struct Reader {
        a: Api,
        fmt: Ptr,
        tracks: [Option<DecTrack>; 2],
        frame: Ptr,
        eof: bool,
        sws: Ptr,
        sws_key: (c_int, c_int, c_int, c_int, c_int),
        force_full: Option<bool>,
        /// Drapeau lu par `interrupt_callback` (gardé en vie ici).
        _interrupt: Option<Arc<AtomicBool>>,
        /// Piste de sous-titres décodée, et ses sous-titres pas encore lus.
        sub: Option<SubTrack>,
        pub(crate) cues: Vec<super::SubCue>,
    }

    struct SubTrack {
        index: c_int,
        ctx: Ptr,
        time_base: Rational,
        canvas: (u32, u32),
    }

    const AVMEDIA_TYPE_SUBTITLE: c_int = 3;
    /// `AVFormatContext.metadata` (FFmpeg 8 : après `data_codec_id`).
    const FMT_METADATA: usize = 192;
    const PAR_WIDTH: usize = 72;
    const PAR_HEIGHT: usize = 76;
    /// `AVSubtitle` : `start_display_time`, `end_display_time`,
    /// `num_rects`, `rects` ; 32 octets.
    const SUB_START: usize = 4;
    const SUB_END: usize = 8;
    const SUB_NUM_RECTS: usize = 12;
    const SUB_RECTS: usize = 16;
    /// `AVSubtitleRect`.
    const RECT_X: usize = 0;
    const RECT_Y: usize = 4;
    const RECT_W: usize = 8;
    const RECT_H: usize = 12;
    const RECT_NB_COLORS: usize = 16;
    const RECT_DATA: usize = 24;
    const RECT_LINESIZE: usize = 56;
    const RECT_TYPE: usize = 76;
    const RECT_TEXT: usize = 80;
    const RECT_ASS: usize = 88;
    const SUBTITLE_BITMAP: c_int = 1;
    const SUBTITLE_TEXT: c_int = 2;
    const SUBTITLE_ASS: c_int = 3;

    /// `interrupt_callback` : FFmpeg abandonne l'attente quand le drapeau
    /// est levé.
    unsafe extern "C" fn interrupt_cb(opaque: Ptr) -> c_int {
        // SAFETY : `opaque` vient d'`Arc::as_ptr` d'un drapeau gardé par le
        // lecteur tant que le contexte vit.
        let flag = unsafe { &*opaque.cast::<AtomicBool>() };
        c_int::from(flag.load(Ordering::Relaxed))
    }

    // SAFETY : le lecteur appartient à un seul fil à la fois.
    unsafe impl Send for Reader {}

    /// `get_sws_colorspace`.
    fn sws_space(cs: c_int) -> c_int {
        match cs {
            1 => SWS_CS_ITU709,
            4 => 4,
            5 | 6 => SWS_CS_ITU601,
            7 => 7,
            9 => 9,
            _ => SWS_CS_ITU709,
        }
    }

    impl Reader {
        pub(crate) fn open(
            dir: &Path,
            path: &str,
            format: &str,
            options: &str,
            interrupt: Option<Arc<AtomicBool>>,
            tracks: super::Tracks,
        ) -> Result<Self, String> {
            let audio_track = tracks.audio;
            let a = Api::get(dir)?;
            let p = cstr(path)?;
            // SAFETY : ouverture et décodage par FFmpeg ; champs aux
            // positions de FFmpeg 8 ; chaque pointeur libéré une fois (Drop).
            unsafe {
                let ifmt = if format.is_empty() {
                    std::ptr::null_mut()
                } else {
                    let f = cstr(format)?;
                    (a.av_find_input_format)(f.as_ptr())
                };
                let mut dict: Ptr = std::ptr::null_mut();
                if !options.is_empty() {
                    let (o, eq, sp) = (cstr(options)?, cstr("=")?, cstr(" ")?);
                    if (a.av_dict_parse_string)(&mut dict, o.as_ptr(), eq.as_ptr(), sp.as_ptr(), 0) != 0 {
                        log::warn!("Failed to parse FFmpeg options: {options}");
                    }
                }
                if path.contains("://") {
                    (a.avformat_network_init)();
                }
                let mut fmt: Ptr = (a.avformat_alloc_context)();
                if fmt.is_null() {
                    (a.av_dict_free)(&mut dict);
                    return Err("MP: avformat_alloc_context failed".into());
                }
                // Repères de la disposition de FFmpeg 8 avant d'écrire plus
                // loin : valeurs par défaut d'`avformat_alloc_context`.
                if let Some(flag) = &interrupt
                    && get::<c_int>(fmt, FMT_FPS_PROBE_SIZE) == -1
                    && get::<c_int>(fmt, FMT_ERROR_RECOGNITION) == 1
                {
                    set::<unsafe extern "C" fn(Ptr) -> c_int>(fmt, FMT_INTERRUPT, interrupt_cb);
                    set::<Ptr>(fmt, FMT_INTERRUPT + 8, Arc::as_ptr(flag).cast_mut().cast());
                }
                // `avformat_open_input` libère le contexte en cas d'échec.
                let r = (a.avformat_open_input)(&mut fmt, p.as_ptr(), ifmt, (&raw mut dict).cast());
                (a.av_dict_free)(&mut dict);
                if r < 0 {
                    return Err(a.err("MP: Failed to open media", r));
                }
                let mut me = Self {
                    a,
                    fmt,
                    tracks: [None, None],
                    frame: std::ptr::null_mut(),
                    eof: false,
                    sws: std::ptr::null_mut(),
                    sws_key: (0, 0, -1, -1, -1),
                    force_full: None,
                    _interrupt: interrupt,
                    sub: None,
                    cues: Vec::new(),
                };
                if (me.a.avformat_find_stream_info)(fmt, std::ptr::null_mut()) < 0 {
                    return Err(format!("MP: Failed to find stream info for '{path}'"));
                }
                me.frame = (me.a.av_frame_alloc)();
                for (slot, kind) in [(0usize, AVMEDIA_TYPE_VIDEO), (1, AVMEDIA_TYPE_AUDIO)] {
                    let a = &me.a;
                    // La n-ième piste audio demandée, sinon la meilleure.
                    let wanted = match audio_track {
                        Some(n) if kind == AVMEDIA_TYPE_AUDIO => {
                            let count = get::<u32>(fmt, FMT_NB_STREAMS) as usize;
                            let streams = get::<*const Ptr>(fmt, FMT_STREAMS);
                            (0..count)
                                .filter(|&i| {
                                    let par = get::<Ptr>(*streams.add(i), ST_CODECPAR);
                                    get::<c_int>(par, PAR_CODEC_TYPE) == AVMEDIA_TYPE_AUDIO
                                })
                                .nth(n)
                                .map_or(-1, |i| i as c_int)
                        }
                        _ => -1,
                    };
                    let idx = (a.av_find_best_stream)(fmt, kind, wanted, -1, std::ptr::null_mut(), 0);
                    if idx < 0 {
                        continue;
                    }
                    let st = *get::<*const Ptr>(fmt, FMT_STREAMS).add(idx as usize);
                    let par = get::<Ptr>(st, ST_CODECPAR);
                    if get::<c_int>(par, PAR_CODEC_TYPE) != kind {
                        continue;
                    }
                    let codec = (a.avcodec_find_decoder)(get::<c_int>(par, PAR_CODEC_ID));
                    if codec.is_null() {
                        continue;
                    }
                    let mut ctx = (a.avcodec_alloc_context3)(codec);
                    if (a.avcodec_parameters_to_context)(ctx, par) < 0
                        || (a.avcodec_open2)(ctx, codec, std::ptr::null_mut()) < 0
                    {
                        (a.avcodec_free_context)(&mut ctx);
                        continue;
                    }
                    me.tracks[slot] = Some(DecTrack {
                        index: idx,
                        ctx,
                        time_base: get::<Rational>(st, ST_TIME_BASE),
                        packets: Default::default(),
                        drained: false,
                        done: false,
                    });
                }
                if me.tracks.iter().all(Option::is_none) {
                    return Err(format!("MP: Could not initialize audio or video: '{path}'"));
                }
                if let Some(n) = tracks.subtitle {
                    me.open_subtitles(n);
                }
                Ok(me)
            }
        }

        pub(crate) fn force_range(&mut self, full: Option<bool>) {
            self.force_full = full;
        }

        /// `fmt->flags` (vérification des positions).
        #[cfg(test)]
        pub(crate) fn format_flags(&self) -> c_int {
            // SAFETY : contexte ouvert.
            unsafe { get::<c_int>(self.fmt, FMT_FLAGS) }
        }

        pub(crate) fn has(&self, video: bool) -> bool {
            self.tracks[usize::from(!video)].is_some()
        }

        /// Durée en µs (0 si inconnue).
        pub(crate) fn duration_us(&self) -> i64 {
            // SAFETY : contexte ouvert.
            let d = unsafe { get::<i64>(self.fmt, FMT_DURATION) };
            if d == AV_NOPTS_VALUE { 0 } else { d.max(0) }
        }

        /// `mp_media_get_frames`.
        pub(crate) fn nb_frames(&self) -> i64 {
            // SAFETY : contexte ouvert ; champs d'AVStream de FFmpeg 8.
            unsafe {
                let idx = (self.a.av_find_best_stream)(self.fmt, AVMEDIA_TYPE_VIDEO, -1, -1, std::ptr::null_mut(), 0);
                if idx < 0 {
                    log::warn!("MP: Getting number of frames failed: No video stream in media file!");
                    return 0;
                }
                let st = *get::<*const Ptr>(self.fmt, FMT_STREAMS).add(idx as usize);
                let n = get::<i64>(st, ST_NB_FRAMES);
                if n > 0 {
                    return n;
                }
                log::debug!("MP: nb_frames not set, estimating using frame rate and duration");
                let r = get::<Rational>(st, ST_AVG_FRAME_RATE);
                let d = get::<i64>(self.fmt, FMT_DURATION);
                (d as f64 / 1_000_000.0 * f64::from(r.num) / f64::from(r.den)).ceil() as i64
            }
        }

        /// `fmt->start_time` en µs (0 si inconnu).
        pub(crate) fn start_us(&self) -> i64 {
            // SAFETY : contexte ouvert.
            let s = unsafe { get::<i64>(self.fmt, FMT_START_TIME) };
            if s == AV_NOPTS_VALUE { 0 } else { s }
        }

        pub(crate) fn subtitle_tracks(&self) -> usize {
            // SAFETY : contexte ouvert ; champs de FFmpeg 8.
            unsafe {
                let count = get::<u32>(self.fmt, FMT_NB_STREAMS) as usize;
                let streams = get::<*const Ptr>(self.fmt, FMT_STREAMS);
                (0..count)
                    .filter(|&i| {
                        get::<c_int>(get::<Ptr>(*streams.add(i), ST_CODECPAR), PAR_CODEC_TYPE) == AVMEDIA_TYPE_SUBTITLE
                    })
                    .count()
            }
        }

        /// `fmt->metadata` parcouru (`AV_DICT_IGNORE_SUFFIX`).
        pub(crate) fn tags(&self) -> Vec<(String, String)> {
            let a = &self.a;
            let mut out = Vec::new();
            // SAFETY : contexte ouvert ; entrées `AVDictionaryEntry { key,
            // value }` lues tant que FFmpeg en rend.
            unsafe {
                let dict = get::<Ptr>(self.fmt, FMT_METADATA);
                if dict.is_null() {
                    return out;
                }
                let mut e: Ptr = std::ptr::null_mut();
                loop {
                    e = (a.av_dict_get)(dict, c"".as_ptr(), e, 2);
                    if e.is_null() {
                        break;
                    }
                    let k = get::<*const c_char>(e, 0);
                    let v = get::<*const c_char>(e, 8);
                    if k.is_null() || v.is_null() {
                        continue;
                    }
                    out.push((
                        std::ffi::CStr::from_ptr(k).to_string_lossy().into_owned(),
                        std::ffi::CStr::from_ptr(v).to_string_lossy().into_owned(),
                    ));
                }
            }
            out
        }

        /// La n-ième piste de sous-titres du fichier, ouverte si FFmpeg sait
        /// la décoder.
        fn open_subtitles(&mut self, n: usize) {
            let a = &self.a;
            // SAFETY : contexte ouvert ; champs de FFmpeg 8.
            unsafe {
                let count = get::<u32>(self.fmt, FMT_NB_STREAMS) as usize;
                let streams = get::<*const Ptr>(self.fmt, FMT_STREAMS);
                let Some(idx) = (0..count)
                    .filter(|&i| {
                        get::<c_int>(get::<Ptr>(*streams.add(i), ST_CODECPAR), PAR_CODEC_TYPE) == AVMEDIA_TYPE_SUBTITLE
                    })
                    .nth(n)
                else {
                    return;
                };
                let st = *streams.add(idx);
                let par = get::<Ptr>(st, ST_CODECPAR);
                let codec = (a.avcodec_find_decoder)(get::<c_int>(par, PAR_CODEC_ID));
                if codec.is_null() {
                    log::warn!("MP: no decoder for subtitle track {n}");
                    return;
                }
                let mut ctx = (a.avcodec_alloc_context3)(codec);
                if (a.avcodec_parameters_to_context)(ctx, par) < 0
                    || (a.avcodec_open2)(ctx, codec, std::ptr::null_mut()) < 0
                {
                    (a.avcodec_free_context)(&mut ctx);
                    return;
                }
                let canvas = (get::<c_int>(par, PAR_WIDTH).max(0) as u32, get::<c_int>(par, PAR_HEIGHT).max(0) as u32);
                self.sub =
                    Some(SubTrack { index: idx as c_int, ctx, time_base: get::<Rational>(st, ST_TIME_BASE), canvas });
            }
        }

        /// Paquet de sous-titre décodé tout de suite (`avcodec_decode_subtitle2`).
        fn decode_subtitle(&mut self, pkt: Ptr) {
            let Some(t) = &self.sub else { return };
            let a = &self.a;
            let tb = t.time_base;
            let ns = |v: i64| (v as i128 * tb.num as i128 * 1_000_000_000 / tb.den.max(1) as i128) as i64;
            let mut sub = [0u64; 4];
            let mut got: c_int = 0;
            // SAFETY : décodeur ouvert, `AVSubtitle` de 32 octets libéré par
            // `avsubtitle_free` ; parties lues aux positions de FFmpeg 8.
            unsafe {
                let sp: Ptr = sub.as_mut_ptr().cast();
                let r = (a.avcodec_decode_subtitle2)(t.ctx, sp, &mut got, pkt);
                if r < 0 || got == 0 {
                    return;
                }
                let mut pts = get::<i64>(pkt, PKT_PTS);
                if pts == AV_NOPTS_VALUE {
                    pts = get::<i64>(pkt, PKT_DTS);
                }
                let base = if pts == AV_NOPTS_VALUE { 0 } else { ns(pts) };
                let start_ms = get::<u32>(sp, SUB_START);
                let end_ms = get::<u32>(sp, SUB_END);
                let start = base + i64::from(start_ms) * 1_000_000;
                let dur = get::<i64>(pkt, PKT_DURATION);
                let end = if end_ms != 0 && end_ms != u32::MAX {
                    Some(base + i64::from(end_ms) * 1_000_000)
                } else if dur > 0 {
                    Some(base + ns(dur))
                } else {
                    None
                };
                let n = get::<u32>(sp, SUB_NUM_RECTS) as usize;
                let rects = get::<*const Ptr>(sp, SUB_RECTS);
                let mut out = Vec::new();
                for i in 0..n {
                    let r = *rects.add(i);
                    match get::<c_int>(r, RECT_TYPE) {
                        SUBTITLE_BITMAP => {
                            let (x, y) = (get::<c_int>(r, RECT_X), get::<c_int>(r, RECT_Y));
                            let (w, h) = (get::<c_int>(r, RECT_W).max(0) as u32, get::<c_int>(r, RECT_H).max(0) as u32);
                            let idx = get::<*const u8>(r, RECT_DATA);
                            let pal = get::<*const u32>(r, RECT_DATA + 8);
                            let stride = get::<c_int>(r, RECT_LINESIZE).max(0) as usize;
                            let colors = get::<c_int>(r, RECT_NB_COLORS).clamp(0, 256) as usize;
                            if w == 0 || h == 0 || idx.is_null() || pal.is_null() {
                                continue;
                            }
                            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
                            for yy in 0..h as usize {
                                for xx in 0..w as usize {
                                    let k = *idx.add(yy * stride + xx) as usize;
                                    // Palette en 0xAARRGGBB.
                                    let c = if k < colors { pal.add(k).read_unaligned() } else { 0 };
                                    rgba.extend_from_slice(&[
                                        (c >> 16) as u8,
                                        (c >> 8) as u8,
                                        c as u8,
                                        (c >> 24) as u8,
                                    ]);
                                }
                            }
                            out.push(super::SubRect::Bitmap { x, y, w, h, rgba });
                        }
                        kind @ (SUBTITLE_TEXT | SUBTITLE_ASS) => {
                            let p = get::<*const c_char>(r, if kind == SUBTITLE_ASS { RECT_ASS } else { RECT_TEXT });
                            if p.is_null() {
                                continue;
                            }
                            let raw = std::ffi::CStr::from_ptr(p).to_string_lossy();
                            let text = if kind == SUBTITLE_ASS { super::ass_text(&raw) } else { raw.trim().to_owned() };
                            if !text.is_empty() {
                                out.push(super::SubRect::Text(text));
                            }
                        }
                        _ => {}
                    }
                }
                (a.avsubtitle_free)(sp);
                self.cues.push(super::SubCue { start, end, canvas: t.canvas, rects: out });
            }
        }

        /// `mp_media_next_packet` : un paquet lu et rangé dans la file de
        /// son flux ; faux à la fin du fichier ou sur erreur.
        fn read_packet(&mut self) -> bool {
            let a = &self.a;
            // SAFETY : paquet alloué ici, gardé dans une file ou libéré.
            unsafe {
                let mut pkt = (a.av_packet_alloc)();
                let r = (a.av_read_frame)(self.fmt, pkt);
                if r < 0 {
                    if r != AVERROR_EOF {
                        log::warn!("{}", a.err("MP: av_read_frame failed", r));
                    }
                    (a.av_packet_free)(&mut pkt);
                    return false;
                }
                let idx = get::<c_int>(pkt, PKT_STREAM_INDEX);
                if self.sub.as_ref().is_some_and(|t| t.index == idx) {
                    self.decode_subtitle(pkt);
                    (self.a.av_packet_free)(&mut pkt);
                    return true;
                }
                let a = &self.a;
                match self.tracks.iter_mut().flatten().find(|t| t.index == idx) {
                    Some(t) if get::<c_int>(pkt, PKT_SIZE) > 0 => t.packets.push_back(pkt),
                    _ => (a.av_packet_free)(&mut pkt),
                }
                true
            }
        }

        /// Prochaine image (`video`) ou prochain bloc de son de ce flux,
        /// dans l'ordre ; `None` à sa fin.
        pub(crate) fn next(&mut self, video: bool) -> Option<Decoded> {
            let slot = usize::from(!video);
            loop {
                let t = self.tracks[slot].as_ref()?;
                if t.done {
                    return None;
                }
                let (ctx, tb, frame) = (t.ctx, t.time_base, self.frame);
                // SAFETY : décodeur ouvert, image allouée.
                let r = unsafe { (self.a.avcodec_receive_frame)(ctx, frame) };
                if r >= 0 {
                    let out = self.convert(video, tb);
                    // SAFETY : image reçue.
                    unsafe { (self.a.av_frame_unref)(frame) };
                    match out {
                        Some(d) => return Some(d),
                        None => continue,
                    }
                }
                let t = self.tracks[slot].as_mut()?;
                if r == AVERROR_EOF {
                    t.done = true;
                    return None;
                }
                if r != -EAGAIN {
                    // Erreur de décodage : l'image est sautée.
                    log::debug!("{}", self.a.err("MP: decode failed", r));
                }
                if let Some(mut pkt) = t.packets.pop_front() {
                    // SAFETY : paquet de la file, libéré après l'envoi.
                    unsafe {
                        (self.a.avcodec_send_packet)(ctx, pkt);
                        (self.a.av_packet_free)(&mut pkt);
                    }
                    continue;
                }
                if !self.eof {
                    if !self.read_packet() {
                        self.eof = true;
                    }
                    continue;
                }
                if t.drained {
                    t.done = true;
                    return None;
                }
                t.drained = true;
                // SAFETY : paquet nul : vide le décodeur.
                unsafe { (self.a.avcodec_send_packet)(ctx, std::ptr::null_mut()) };
            }
        }

        fn convert(&mut self, video: bool, tb: Rational) -> Option<Decoded> {
            let (a, f) = (&self.a, self.frame);
            // SAFETY : image décodée valide ; tampons à sa taille.
            unsafe {
                // `av_rescale_q` vers la nanoseconde, arrondi au plus près.
                let ns = |v: i64| {
                    let (p, c) = (v as i128 * tb.num as i128 * 1_000_000_000, tb.den.max(1) as i128);
                    (if p >= 0 { (p + c / 2) / c } else { -((-p + c / 2) / c) }) as i64
                };
                let raw = get::<i64>(f, FR_BEST_EFFORT);
                let pts = (raw != AV_NOPTS_VALUE).then(|| ns(raw));
                let duration = ns(get::<i64>(f, FR_DURATION).max(0));
                if video {
                    let (w, h, fmt) =
                        (get::<c_int>(f, FR_WIDTH), get::<c_int>(f, FR_HEIGHT), get::<c_int>(f, FR_FORMAT));
                    if w <= 0 || h <= 0 {
                        return None;
                    }
                    let cs = sws_space(get::<c_int>(f, FR_COLORSPACE));
                    let full = c_int::from(self.force_full.unwrap_or_else(|| get::<c_int>(f, FR_COLOR_RANGE) == 2));
                    let key = (w, h, fmt, cs, full);
                    if self.sws.is_null() || self.sws_key != key {
                        if !self.sws.is_null() {
                            (a.sws_freeContext)(self.sws);
                        }
                        self.sws = (a.sws_getContext)(
                            w,
                            h,
                            fmt,
                            w,
                            h,
                            AV_PIX_FMT_RGBA,
                            SWS_BICUBIC | SWS_ACCURATE_RND,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        );
                        if self.sws.is_null() {
                            log::warn!("MP: Failed to initialize scaler");
                            return None;
                        }
                        let table = (a.sws_getCoefficients)(cs);
                        (a.sws_setColorspaceDetails)(self.sws, table, full, table, 1, 0, 1 << 16, 1 << 16);
                        self.sws_key = key;
                    }
                    let mut rgba = vec![0u8; (w * h * 4) as usize];
                    let dst = [rgba.as_mut_ptr()];
                    let stride = [w * 4];
                    (a.sws_scale)(
                        self.sws,
                        field(f, FR_DATA).cast(),
                        field(f, FR_LINESIZE).cast(),
                        0,
                        h,
                        dst.as_ptr(),
                        stride.as_ptr(),
                    );
                    let key = get::<c_int>(f, FR_FLAGS) & AV_FRAME_FLAG_KEY != 0;
                    return Some(Decoded::Video { width: w as u32, height: h as u32, rgba, pts, duration, key });
                }
                let n = get::<c_int>(f, FR_NB_SAMPLES).max(0) as usize;
                let ch = get::<c_int>(f, FR_CH_LAYOUT + 4).clamp(1, 8) as usize;
                let rate = get::<c_int>(f, FR_SAMPLE_RATE);
                let fmt = get::<c_int>(f, FR_FORMAT);
                let data = get::<[*const u8; 8]>(f, FR_DATA);
                let planar = (5..=9).contains(&fmt) || fmt == 11;
                let sample = |c: usize, i: usize| -> f32 {
                    let (p, k) = if planar { (data[c], i) } else { (data[0], i * ch + c) };
                    match fmt {
                        0 | 5 => (*p.add(k) as f32 - 128.0) / 128.0,
                        1 | 6 => p.cast::<i16>().add(k).read_unaligned() as f32 / 32768.0,
                        2 | 7 => p.cast::<i32>().add(k).read_unaligned() as f32 / 2_147_483_648.0,
                        3 | 8 => p.cast::<f32>().add(k).read_unaligned(),
                        4 | 9 => p.cast::<f64>().add(k).read_unaligned() as f32,
                        _ => 0.0,
                    }
                };
                if !(0..=9).contains(&fmt) {
                    return None;
                }
                let planes = (0..ch).map(|c| (0..n).map(|i| sample(c, i)).collect()).collect();
                Some(Decoded::Audio { rate: rate.max(1) as u32, planes, pts, duration })
            }
        }

        /// `seek_to` : position en µs depuis le début du fichier ; files et
        /// décodeurs vidés.
        pub(crate) fn seek(&mut self, pos_us: i64) {
            let a = &self.a;
            // SAFETY : contexte ouvert ; flux 0 présent (`streams[0]`).
            unsafe {
                let flags = if get::<i64>(self.fmt, FMT_DURATION) == AV_NOPTS_VALUE {
                    AVSEEK_FLAG_FRAME
                } else {
                    AVSEEK_FLAG_BACKWARD
                };
                let mut target = pos_us;
                if flags == AVSEEK_FLAG_BACKWARD {
                    let st = *get::<*const Ptr>(self.fmt, FMT_STREAMS);
                    let tb = get::<Rational>(st, ST_TIME_BASE);
                    target = (pos_us as i128 * tb.den as i128 / (tb.num.max(1) as i128 * 1_000_000)) as i64;
                }
                let r = (a.av_seek_frame)(self.fmt, 0, target, flags);
                if r < 0 {
                    log::warn!("{}", a.err("MP: Failed to seek", r));
                }
                for t in self.tracks.iter_mut().flatten() {
                    (a.avcodec_flush_buffers)(t.ctx);
                    for mut p in t.packets.drain(..) {
                        (a.av_packet_free)(&mut p);
                    }
                    t.drained = false;
                    t.done = false;
                }
                if let Some(t) = &self.sub {
                    (a.avcodec_flush_buffers)(t.ctx);
                }
                self.cues.clear();
                self.eof = false;
            }
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            let a = &self.a;
            // SAFETY : chaque objet alloué par FFmpeg, libéré une fois.
            unsafe {
                for t in self.tracks.iter_mut().flatten() {
                    for mut p in t.packets.drain(..) {
                        (a.av_packet_free)(&mut p);
                    }
                    (a.avcodec_free_context)(&mut t.ctx);
                }
                if let Some(t) = &mut self.sub {
                    (a.avcodec_free_context)(&mut t.ctx);
                }
                if !self.frame.is_null() {
                    (a.av_frame_free)(&mut self.frame);
                }
                if !self.sws.is_null() {
                    (a.sws_freeContext)(self.sws);
                }
                (a.avformat_close_input)(&mut self.fmt);
            }
        }
    }

    const FR_COLOR_PRIMARIES: usize = 284;
    const FR_COLOR_TRC: usize = 288;
    /// `AVFrame.sample_rate`
    const AFR_SAMPLE_RATE: usize = 180;

    /// Décodeur d'images compressées d'un périphérique.
    pub(super) struct Decoder {
        a: Api,
        ctx: Ptr,
        frame: Ptr,
        pkt: Ptr,
        /// `hw_device_ctx` et `hw_frame` du décodage matériel (nuls sinon).
        hw_device: Ptr,
        hw_frame: Ptr,
        /// `convert_pixel_format`, résolu par nom (`av_get_pix_fmt`).
        formats: Vec<(c_int, crate::yuv::Format)>,
    }

    // SAFETY : le décodeur n'est utilisé que par un fil à la fois.
    unsafe impl Send for Decoder {}

    impl Decoder {
        pub(super) fn open(dir: &Path, name: &str, use_hw: bool) -> Result<Self, String> {
            use crate::yuv::Format as F;
            let a = Api::get(dir)?;
            let n = cstr(name)?;
            let table = [
                ("gray", F::Y800),
                ("yuv420p", F::I420),
                ("yuvj420p", F::I420),
                ("nv12", F::Nv12),
                ("yuyv422", F::Yuy2),
                ("yvyu422", F::Yvyu),
                ("uyvy422", F::Uyvy),
                ("yuv422p", F::I422),
                ("yuvj422p", F::I422),
                ("rgba", F::Rgba),
                ("bgra", F::Bgra),
                ("bgr0", F::Bgrx),
                ("yuv420p10le", F::I010),
                ("p010le", F::P010),
            ];
            // SAFETY : création du décodeur, de son image et de son paquet ;
            // libérés par Drop (ou ici en cas d'échec).
            unsafe {
                let mut formats = Vec::new();
                for (pf, f) in table {
                    let c = cstr(pf)?;
                    let v = (a.av_get_pix_fmt)(c.as_ptr());
                    if v >= 0 {
                        formats.push((v, f));
                    }
                }
                let codec = (a.avcodec_find_decoder_by_name)(n.as_ptr());
                if codec.is_null() {
                    return Err(format!("décodeur {name} introuvable"));
                }
                let mut ctx = (a.avcodec_alloc_context3)(codec);
                // `thread_count = 0` : FFmpeg choisit.
                let _ = a.opt(ctx, "threads", "0");
                let mut hw_device = if use_hw { init_hw(&a, codec, ctx) } else { std::ptr::null_mut() };
                let r = (a.avcodec_open2)(ctx, codec, std::ptr::null_mut());
                if r < 0 {
                    (a.avcodec_free_context)(&mut ctx);
                    if !hw_device.is_null() {
                        (a.av_buffer_unref)(&mut hw_device);
                    }
                    return Err(a.err("avcodec_open2", r));
                }
                let frame = (a.av_frame_alloc)();
                let pkt = (a.av_packet_alloc)();
                let hw_frame = if hw_device.is_null() { std::ptr::null_mut() } else { (a.av_frame_alloc)() };
                Ok(Self { a, ctx, frame, pkt, hw_device, hw_frame, formats })
            }
        }

        pub(super) fn hw(&self) -> bool {
            !self.hw_device.is_null()
        }

        /// `ffmpeg_decode_init` par identifiant de codec (son).
        pub(super) fn open_id(dir: &Path, id: c_int) -> Result<Self, String> {
            let a = Api::get(dir)?;
            // SAFETY : création du décodeur, de sa trame et de son paquet ;
            // libérés par Drop (ou ici en cas d'échec).
            unsafe {
                let codec = (a.avcodec_find_decoder)(id);
                if codec.is_null() {
                    return Err(format!("décodeur {id:#x} introuvable"));
                }
                let mut ctx = (a.avcodec_alloc_context3)(codec);
                let _ = a.opt(ctx, "threads", "0");
                let r = (a.avcodec_open2)(ctx, codec, std::ptr::null_mut());
                if r < 0 {
                    (a.avcodec_free_context)(&mut ctx);
                    return Err(a.err("avcodec_open2", r));
                }
                let frame = (a.av_frame_alloc)();
                let pkt = (a.av_packet_alloc)();
                let null = std::ptr::null_mut();
                Ok(Self { a, ctx, frame, pkt, hw_device: null, hw_frame: null, formats: Vec::new() })
            }
        }

        /// `OnEncodedAudioData` : envoi du paquet puis réception tant
        /// qu'une trame sort.
        pub(super) fn decode_audio(&mut self, data: &[u8], mut out: impl FnMut(Vec<Vec<f32>>, u32)) -> bool {
            let a = &self.a;
            let mut send = !data.is_empty();
            // SAFETY : paquet rempli dans son tampon (bourrage compris),
            // trame lue à ses positions de FFmpeg 8 sur ses propres plans.
            unsafe {
                loop {
                    let mut ret = 0;
                    if send {
                        if (a.av_new_packet)(self.pkt, data.len() as c_int) < 0 {
                            return false;
                        }
                        std::ptr::copy_nonoverlapping(data.as_ptr(), get::<*mut u8>(self.pkt, PKT_DATA), data.len());
                        ret = (a.avcodec_send_packet)(self.ctx, self.pkt);
                        (a.av_packet_unref)(self.pkt);
                        send = false;
                    }
                    if ret == 0 {
                        ret = (a.avcodec_receive_frame)(self.ctx, self.frame);
                    }
                    let got = ret == 0;
                    if ret == -EAGAIN || ret == AVERROR_EOF {
                        ret = 0;
                    }
                    if ret < 0 {
                        return false;
                    }
                    if !got {
                        return true;
                    }
                    let f = self.frame;
                    let n = get::<c_int>(f, FR_NB_SAMPLES).max(0) as usize;
                    let ch = get::<c_int>(f, FR_CH_LAYOUT + 4).max(0) as usize;
                    let rate = get::<c_int>(f, AFR_SAMPLE_RATE).max(0) as u32;
                    let fmt = get::<c_int>(f, FR_FORMAT);
                    // `convert_sample_format` : u8, s16, s32, flt et leurs
                    // versions planaires ; le reste est une erreur.
                    if !matches!(fmt, 0..=3 | 5..=8) {
                        return false;
                    }
                    // `convert_speaker_layout` : 1 à 6 ou 8 canaux.
                    if !matches!(ch, 1..=6 | 8) {
                        continue;
                    }
                    let planar = fmt >= 5;
                    let data = get::<[*const u8; 8]>(f, FR_DATA);
                    let sample = |c: usize, i: usize| -> f32 {
                        let (p, k) = if planar { (data[c], i) } else { (data[0], i * ch + c) };
                        match fmt {
                            0 | 5 => (f32::from(*p.add(k)) - 128.0) / 128.0,
                            1 | 6 => f32::from(p.cast::<i16>().add(k).read_unaligned()) / 32768.0,
                            2 | 7 => p.cast::<i32>().add(k).read_unaligned() as f32 / 2_147_483_648.0,
                            _ => p.cast::<f32>().add(k).read_unaligned(),
                        }
                    };
                    out((0..ch).map(|c| (0..n).map(|i| sample(c, i)).collect()).collect(), rate);
                }
            }
        }

        pub(super) fn decode(
            &mut self,
            data: &[u8],
            pts: i64,
            key: bool,
            out: impl FnOnce(&super::DecodedView),
        ) -> bool {
            use crate::yuv::{ColorSpace as Cs, Format as F, Planes};
            let a = &self.a;
            // SAFETY : paquet rempli dans son tampon (bourrage compris),
            // image lue à ses positions de FFmpeg 8, plans empruntés le temps
            // de `out`.
            unsafe {
                if (a.av_new_packet)(self.pkt, data.len() as c_int) < 0 {
                    return false;
                }
                std::ptr::copy_nonoverlapping(data.as_ptr(), get::<*mut u8>(self.pkt, PKT_DATA), data.len());
                set::<i64>(self.pkt, PKT_PTS, pts);
                if key {
                    set::<c_int>(self.pkt, PKT_FLAGS, get::<c_int>(self.pkt, PKT_FLAGS) | 1);
                }
                let hw = self.hw();
                let out_frame = if hw { self.hw_frame } else { self.frame };
                let mut ret = (a.avcodec_send_packet)(self.ctx, self.pkt);
                (a.av_packet_unref)(self.pkt);
                if ret == 0 {
                    ret = (a.avcodec_receive_frame)(self.ctx, out_frame);
                }
                let got = ret == 0;
                if ret == -EAGAIN || ret == AVERROR_EOF {
                    ret = 0;
                }
                if ret < 0 {
                    return false;
                }
                if !got {
                    return true;
                }
                // Image rapatriée du GPU. Comme dans OBS, seuls les plans et
                // la taille passent : horodatage, plage et couleurs sont lus
                // dans l'image de destination (non précisés).
                if hw && (a.av_hwframe_transfer_data)(self.frame, out_frame, 0) < 0 {
                    return false;
                }
                let f = self.frame;
                let (w, h) = (get::<c_int>(f, FR_WIDTH).max(0) as u32, get::<c_int>(f, FR_HEIGHT).max(0) as u32);
                let pix = get::<c_int>(f, FR_FORMAT);
                let format = self.formats.iter().find(|(v, _)| *v == pix).map(|(_, f)| *f);
                let rows = |plane: usize| -> usize {
                    let hh = h.div_ceil(2) as usize;
                    match (format, plane) {
                        (_, 0) => h as usize,
                        (Some(F::I420), _) => hh,
                        (Some(F::Nv12), 1) => hh,
                        (Some(F::I010), _) => hh,
                        (Some(F::P010), 1) => hh,
                        (Some(F::I422), _) => h as usize,
                        _ => 0,
                    }
                };
                let mut data: [&[u8]; 3] = [&[], &[], &[]];
                let mut linesize = [0usize; 3];
                for i in 0..3 {
                    let p = get::<*const u8>(f, FR_DATA + i * 8);
                    let l = get::<c_int>(f, FR_LINESIZE + i * 4);
                    let n = rows(i);
                    if !p.is_null() && l > 0 && n > 0 {
                        data[i] = std::slice::from_raw_parts(p, l as usize * n);
                        linesize[i] = l as usize;
                    }
                }
                // `convert_color_space`
                let (spc, trc, pri) = (
                    get::<c_int>(f, FR_COLORSPACE),
                    get::<c_int>(f, FR_COLOR_TRC),
                    get::<c_int>(f, FR_COLOR_PRIMARIES),
                );
                let hdr = if trc == 18 { Cs::Hlg2100 } else { Cs::Pq2100 };
                let color_space = match spc {
                    1 => {
                        if trc == 13 {
                            Cs::Srgb
                        } else {
                            Cs::Bt709
                        }
                    }
                    4..=7 => Cs::Bt601,
                    9 => hdr,
                    _ if pri == 9 => hdr,
                    _ => Cs::Default,
                };
                // BT709, GAMMA22, GAMMA28, SMPTE170M, SMPTE240M,
                // IEC61966_2_1 : sRGB ; SMPTE2084 : PQ ; ARIB_STD_B67 : HLG.
                let trc = match trc {
                    1 | 4..=7 | 13 => crate::yuv::Trc::Srgb,
                    16 => crate::yuv::Trc::Pq,
                    18 => crate::yuv::Trc::Hlg,
                    _ => crate::yuv::Trc::Default,
                };
                out(&super::DecodedView {
                    format,
                    width: w,
                    height: h,
                    planes: Planes { data, linesize },
                    full_range: get::<c_int>(f, FR_COLOR_RANGE) == 2,
                    color_space,
                    trc,
                    pts: get::<i64>(f, FR_PTS),
                });
                true
            }
        }
    }

    impl Drop for Decoder {
        fn drop(&mut self) {
            let a = &self.a;
            // SAFETY : objets alloués par open, libérés une fois.
            unsafe {
                (a.av_packet_free)(&mut self.pkt);
                if !self.hw_frame.is_null() {
                    (a.av_frame_free)(&mut self.hw_frame);
                }
                (a.avcodec_free_context)(&mut self.ctx);
                (a.av_frame_free)(&mut self.frame);
                if !self.hw_device.is_null() {
                    (a.av_buffer_unref)(&mut self.hw_device);
                }
            }
        }
    }

    /// `hw_priority`
    const HW_PRIORITY: [c_int; 3] = [7 /* D3D11VA */, 4 /* DXVA2 */, 5 /* QSV */];

    /// Position d'`AVCodecContext::hw_device_ctx` : le pointeur juste avant
    /// `hwaccel_flags`, suivi d'`extra_hw_frames` (FFmpeg 8), lus dans la
    /// table d'options (`AVOption::offset`) et vérifiés.
    ///
    /// # Safety
    /// `ctx` : contexte tout juste alloué.
    unsafe fn hw_device_offset(a: &Api, ctx: Ptr) -> Option<usize> {
        let offset = |name: &str| -> Option<usize> {
            let n = cstr(name).ok()?;
            // SAFETY : recherche dans la classe du contexte ; `offset` suit
            // `name` et `help`.
            let o = unsafe { (a.av_opt_find)(ctx, n.as_ptr(), std::ptr::null(), 0, 0) };
            let v = (!o.is_null()).then(|| unsafe { get::<c_int>(o, 16) })?;
            usize::try_from(v).ok()
        };
        let flags = offset("hwaccel_flags")?;
        let extra = offset("extra_hw_frames")?;
        // SAFETY : champs du contexte, à l'intérieur de la structure.
        let empty = |off: usize| unsafe { get::<Ptr>(ctx, off) }.is_null();
        (flags >= 16 && flags % 8 == 0 && extra == flags + 4 && empty(flags - 8) && empty(flags - 16))
            .then_some(flags - 8)
    }

    /// `has_hw_type`
    ///
    /// # Safety
    /// `codec` : décodeur de FFmpeg.
    unsafe fn has_hw_type(a: &Api, codec: Ptr, kind: c_int) -> bool {
        for i in 0.. {
            // SAFETY : configurations du décodeur, `AVCodecHWConfig`
            // (pix_fmt, methods, device_type).
            let config = unsafe { (a.avcodec_get_hw_config)(codec, i) };
            if config.is_null() {
                break;
            }
            // AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX
            if unsafe { get::<c_int>(config, 4) } & 1 != 0 && unsafe { get::<c_int>(config, 8) } == kind {
                return true;
            }
        }
        false
    }

    /// `init_hw_decoder` : le premier périphérique de `hw_priority` créé
    /// est confié au contexte ; nul s'il n'y en a pas.
    ///
    /// # Safety
    /// `ctx` : contexte du décodeur `codec`, pas encore ouvert.
    unsafe fn init_hw(a: &Api, codec: Ptr, ctx: Ptr) -> Ptr {
        // SAFETY : garanti par l'appelant.
        let Some(off) = (unsafe { hw_device_offset(a, ctx) }) else {
            log::warn!("décodage matériel : disposition d'AVCodecContext inattendue");
            return std::ptr::null_mut();
        };
        for kind in HW_PRIORITY {
            // SAFETY : garanti par l'appelant.
            if unsafe { has_hw_type(a, codec, kind) } {
                let mut hw: Ptr = std::ptr::null_mut();
                // SAFETY : création d'un périphérique, référence confiée au
                // contexte (libérée avec lui).
                if unsafe { (a.av_hwdevice_ctx_create)(&mut hw, kind, std::ptr::null(), std::ptr::null_mut(), 0) } == 0
                {
                    unsafe { set::<Ptr>(ctx, off, (a.av_buffer_ref)(hw)) };
                    return hw;
                }
            }
        }
        std::ptr::null_mut()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn bin() -> Option<std::path::PathBuf> {
        let p = std::path::PathBuf::from(r"C:\Program Files\obs-studio\bin\64bit");
        p.join("avcodec-62.dll").is_file().then_some(p)
    }

    fn ffmpeg_exe() -> Option<std::path::PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).map(|d| d.join("ffmpeg.exe")).find(|p| p.is_file())
    }

    /// Images clés H.264 / HEVC repérées à leur première tranche.
    #[test]
    fn images_cles() {
        assert!(is_keyframe(VideoCodec::H264, &[0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x65, 9]));
        assert!(!is_keyframe(VideoCodec::H264, &[0, 0, 1, 0x41, 9, 0, 0, 1, 0x65]));
        assert!(!is_keyframe(VideoCodec::H264, &[0, 0, 1, 0x67, 1]));
        // HEVC : IDR_W_RADL (19) clé, TRAIL_R (1) non ; VPS (32) sauté.
        assert!(is_keyframe(VideoCodec::Hevc, &[0, 0, 0, 1, 0x40, 1, 0, 0, 1, 19 << 1, 1]));
        assert!(!is_keyframe(VideoCodec::Hevc, &[0, 0, 1, 1 << 1, 1]));
    }

    /// Une image MJPEG produite par ffmpeg est décodée comme ffmpeg la
    /// décode lui-même : mêmes plans, format et plage.
    #[test]
    fn decodeur_mjpeg() {
        let (Some(dir), Some(ff)) = (bin(), ffmpeg_exe()) else { return };
        let jpg = std::process::Command::new(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=64x48:rate=1"])
            .args(["-frames:v", "1", "-pix_fmt", "yuvj422p", "-f", "mjpeg", "-"])
            .output()
            .expect("ffmpeg");
        assert!(jpg.status.success() && !jpg.stdout.is_empty());
        let tmp = std::env::temp_dir().join(format!("obs-rs-dec-{}.jpg", std::process::id()));
        std::fs::write(&tmp, &jpg.stdout).unwrap();
        let raw = std::process::Command::new(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(&tmp)
            .args(["-f", "rawvideo", "-pix_fmt", "yuvj422p", "-"])
            .output()
            .expect("ffmpeg");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(raw.stdout.len(), 64 * 48 * 2);
        let mut d = VideoDecoder::open(&dir, VideoCodec::Mjpeg, false).expect("décodeur");
        let mut seen = None;
        assert!(d.decode(&jpg.stdout, 7, |v| {
            let mut planes = Vec::new();
            for (i, w) in [(0, 64), (1, 32), (2, 32)] {
                for r in 0..48 {
                    planes.extend_from_slice(&v.planes.data[i][r * v.planes.linesize[i]..][..w]);
                }
            }
            seen = Some((v.format, v.width, v.height, v.full_range, v.pts, planes));
        }));
        let (format, w, h, full, pts, planes) = seen.expect("une image");
        assert_eq!((format, w, h, full, pts), (Some(crate::yuv::Format::I422), 64, 48, true, 7));
        assert!(planes == raw.stdout, "plans différents de ceux de ffmpeg");
    }

    /// Décodage matériel (`init_hw_decoder`) d'un flux H.264 de x264 :
    /// images NV12 rapatriées du GPU identiques au décodage logiciel de
    /// ffmpeg ; horodatage et couleurs non transmis, comme dans OBS.
    #[test]
    fn decodeur_materiel_h264() {
        let (Some(dir), Some(ff)) = (bin(), ffmpeg_exe()) else { return };
        let (w, h, n) = (128usize, 96usize, 60usize);
        let es = std::process::Command::new(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=128x96:rate=30"])
            .args(["-frames:v", "60", "-c:v", "libx264", "-bf", "0", "-x264-params", "aud=1:keyint=15"])
            .args(["-pix_fmt", "yuv420p", "-f", "h264", "-"])
            .output()
            .expect("ffmpeg");
        assert!(es.status.success() && !es.stdout.is_empty());
        let tmp = std::env::temp_dir().join(format!("obs-rs-hw-{}.h264", std::process::id()));
        std::fs::write(&tmp, &es.stdout).unwrap();
        let raw = std::process::Command::new(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(&tmp)
            .args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-"])
            .output()
            .expect("ffmpeg");
        let _ = std::fs::remove_file(&tmp);
        let size = w * h * 3 / 2;
        assert_eq!(raw.stdout.len(), size * n);
        let mut d = VideoDecoder::open(&dir, VideoCodec::H264, true).expect("décodeur");
        if !d.hw() {
            eprintln!("pas de décodage matériel H.264 : test sauté");
            return;
        }
        // Unités d'accès, chacune ouverte par son délimiteur (00 00 00 01 09).
        let s = &es.stdout;
        let mut starts: Vec<usize> =
            (0..s.len().saturating_sub(4)).filter(|&i| s[i..i + 5] == [0, 0, 0, 1, 9]).collect();
        starts.push(s.len());
        assert_eq!(starts.len(), n + 1);
        let mut frames = Vec::new();
        for (i, au) in starts.windows(2).enumerate() {
            assert!(d.decode(&s[au[0]..au[1]], i as i64, |v| {
                assert_eq!((v.format, v.width, v.height), (Some(crate::yuv::Format::Nv12), w as u32, h as u32));
                assert_eq!((v.pts, v.full_range, v.trc), (i64::MIN, false, crate::yuv::Trc::Default));
                let mut img = Vec::new();
                for r in 0..h {
                    img.extend_from_slice(&v.planes.data[0][r * v.planes.linesize[0]..][..w]);
                }
                for r in 0..h / 2 {
                    img.extend_from_slice(&v.planes.data[1][r * v.planes.linesize[1]..][..w]);
                }
                frames.push(img);
            }));
        }
        // Décodage parallèle par images (`thread_count = 0`) : les
        // premières sortent avec un retard d'autant d'images que de fils.
        assert!(!frames.is_empty(), "aucune image décodée");
        for (k, img) in frames.iter().enumerate() {
            let r = &raw.stdout[k * size..][..size];
            let (y, u, v) = (&r[..w * h], &r[w * h..w * h * 5 / 4], &r[w * h * 5 / 4..]);
            let uv: Vec<u8> = u.iter().zip(v).flat_map(|(a, b)| [*a, *b]).collect();
            assert!(img[..w * h] == *y && img[w * h..] == uv[..], "image {k} différente du décodage logiciel");
        }
    }

    /// Du son AC-3 trame par trame : mêmes échantillons, à la valeur
    /// près, que le décodage de ffmpeg.
    #[test]
    fn decodeur_ac3() {
        let (Some(dir), Some(ff)) = (bin(), ffmpeg_exe()) else { return };
        let tmp = std::env::temp_dir().join(format!("obs-rs-dec-{}.ac3", std::process::id()));
        let st = std::process::Command::new(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi"])
            .args(["-i", "sine=frequency=440:sample_rate=48000:duration=0.2", "-ac", "2"])
            .args(["-c:a", "ac3", "-b:a", "192k", "-f", "ac3"])
            .arg(&tmp)
            .status()
            .expect("ffmpeg");
        assert!(st.success());
        let bytes = std::fs::read(&tmp).expect("ac3");
        let raw = std::process::Command::new(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(&tmp)
            .args(["-f", "f32le", "-"])
            .output()
            .expect("ffmpeg");
        let _ = std::fs::remove_file(&tmp);
        let want: Vec<f32> = raw.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        // 192 kb/s à 48 kHz : trames de 768 octets, chacune avec son mot
        // de synchronisation.
        assert_eq!(bytes.len() % 768, 0);
        let mut d = AudioDecoder::open(&dir, AudioCodec::Ac3).expect("décodeur");
        let mut got = Vec::new();
        for frame in bytes.chunks(768) {
            assert_eq!(&frame[..2], &[0x0b, 0x77]);
            assert!(d.decode(frame, |planes, rate| {
                assert_eq!((planes.len(), rate), (2, 48000));
                for i in 0..planes[0].len() {
                    got.extend(planes.iter().map(|p| p[i]));
                }
            }));
        }
        assert!(!got.is_empty());
        assert_eq!(got.len(), want.len());
        assert!(got.iter().zip(&want).all(|(a, b)| a.to_bits() == b.to_bits()), "échantillons différents");
    }

    /// Une seconde d'images et de son en x264 + AAC dans un MKV, relue.
    #[test]
    fn enregistre_x264_aac_en_mkv() {
        let Some(dir) = bin() else { return };
        let tmp = std::env::temp_dir().join(format!("obs-rs-enc-{}.mkv", std::process::id()));
        let spec = Spec {
            url: tmp.to_string_lossy().into_owned(),
            format: None,
            muxer: String::new(),
            video: Some(VideoSpec {
                codec: "libx264".into(),
                width: 64,
                height: 48,
                fps: (30, 1),
                options: vec![("preset".into(), "veryfast".into()), ("crf".into(), "23".into())],
                color: ColorSpace::Bt709,
                full_range: false,
                pix_fmt: "yuv420p".into(),
            }),
            audio: vec![AudioSpec {
                codec: "aac".into(),
                sample_rate: 48000,
                channels: 2,
                bitrate: 160,
                title: "Piste 1".into(),
                options: Vec::new(),
            }],
        };
        let mut w = Writer::open(&dir, &spec).expect("ouverture");
        let mut rgba = vec![0u8; 64 * 48 * 4];
        for f in 0..30i64 {
            for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                px.copy_from_slice(&[(i as i64 + f * 8) as u8, 128, 64, 255]);
            }
            w.video(&rgba, 64, 48, f).expect("image");
        }
        let tone: Vec<f32> = (0..48000).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        for k in 0..10 {
            let part = &tone[k * 4800..(k + 1) * 4800];
            w.audio(0, &[part, part], (k * 4800) as i64).expect("son");
        }
        assert!(w.bytes() > 0);
        w.finish().expect("fin");
        let (name, streams) = probe(&dir, &tmp.to_string_lossy()).expect("relecture");
        let _ = std::fs::remove_file(&tmp);
        assert!(name.contains("matroska"), "{name}");
        assert_eq!(streams[0], ("h264".to_owned(), 30));
        assert_eq!(streams[1].0, "aac");
        // 48000 échantillons par blocs de 1024 : 47 blocs pleins + la fin.
        assert!(streams[1].1 >= 47, "{:?}", streams[1]);
        let tmp2 = std::env::temp_dir().join(format!("obs-rs-enc-c-{}.mkv", std::process::id()));
        let mut spec2 = spec.clone();
        spec2.url = tmp2.to_string_lossy().into_owned();
        spec2.audio.clear();
        let mut w = Writer::open(&dir, &spec2).expect("ouverture");
        let px: Vec<u8> = [200u8, 40, 90, 255].repeat(64 * 48);
        for f in 0..3 {
            w.video(&px, 64, 48, f).expect("image");
        }
        w.finish().expect("fin");
        let (fw, fh, img) = first_frame(&dir, &tmp2.to_string_lossy()).expect("décodée");
        let _ = std::fs::remove_file(&tmp2);
        assert_eq!((fw, fh), (64, 48));
        let c = &img[(24 * 64 + 32) * 4..][..3];
        for (got, want) in c.iter().zip([200u8, 40, 90]) {
            assert!(got.abs_diff(want) <= 4, "{c:?}");
        }
    }

    /// Deux secondes en x264 + AAC relues par le lecteur de médias :
    /// durée, couleur, horodatage, son, recherche à l'image clé.
    #[test]
    fn lecture_de_media() {
        let Some(dir) = bin() else { return };
        let tmp = std::env::temp_dir().join(format!("obs-rs-media-{}.mkv", std::process::id()));
        let spec = Spec {
            url: tmp.to_string_lossy().into_owned(),
            format: None,
            muxer: String::new(),
            video: Some(VideoSpec {
                codec: "libx264".into(),
                width: 64,
                height: 48,
                fps: (30, 1),
                options: vec![("preset".into(), "veryfast".into()), ("g".into(), "15".into())],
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
        let mut w = Writer::open(&dir, &spec).expect("ouverture");
        let px: Vec<u8> = [200u8, 40, 90, 255].repeat(64 * 48);
        for f in 0..60 {
            w.video(&px, 64, 48, f).expect("image");
        }
        let tone: Vec<f32> = (0..96000).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        for k in 0..20 {
            let part = &tone[k * 4800..(k + 1) * 4800];
            w.audio(0, &[part, part], (k * 4800) as i64).expect("son");
        }
        w.finish().expect("fin");
        let path = tmp.to_string_lossy().into_owned();
        let r = MediaReader::open(&dir, &path, "", "", None);
        let mut r = match r {
            Ok(r) => r,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                panic!("{e}");
            }
        };
        assert!(r.has(true) && r.has(false));
        let d = r.duration_us();
        assert!((1_900_000..=2_150_000).contains(&d), "durée {d}");
        // Matroska ne range pas `nb_frames` : estimation par la durée et
        // `avg_frame_rate` (près de 30 images/s, base à la milliseconde).
        let n = r.nb_frames();
        assert!((60..=63).contains(&n), "images estimées {n}");
        assert!(r.start_us().abs() < 100_000, "début {}", r.start_us());
        let mut last = -1i64;
        let mut n = 0;
        while let Some(f) = r.next(true) {
            let MediaFrame::Video { width, height, rgba, pts, duration, key } = f else {
                panic!("son reçu pour la vidéo")
            };
            assert_eq!((width, height), (64, 48));
            // Matroska : base de temps à la milliseconde.
            assert!((33_000_000..=34_000_000).contains(&duration), "durée d'image {duration}");
            assert_eq!(key, n % 15 == 0, "image {n}");
            let pts = pts.expect("horodatage");
            assert!(pts > last, "{pts} après {last}");
            last = pts;
            if n == 0 {
                assert!(pts.abs() < 40_000_000, "première image à {pts}");
                let c = &rgba[(24 * 64 + 32) * 4..][..4];
                for (got, want) in c.iter().zip([200u8, 40, 90, 255]) {
                    assert!(got.abs_diff(want) <= 4, "{c:?}");
                }
            }
            n += 1;
        }
        assert_eq!(n, 60);
        assert!((1_900_000_000..2_000_000_000).contains(&last), "dernière image à {last}");
        let (mut samples, mut energy) = (0usize, 0f64);
        while let Some(f) = r.next(false) {
            let MediaFrame::Audio { rate, planes, pts, duration } = f else { panic!("image reçue pour le son") };
            assert_eq!(rate, 48000);
            assert!(duration == 0 || (20_000_000..=22_000_000).contains(&duration), "durée {duration}");
            assert_eq!(planes.len(), 2);
            assert!(pts.is_some());
            samples += planes[0].len();
            energy += planes[0].iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>();
        }
        assert!((95_000..=99_000).contains(&samples), "{samples} échantillons");
        let rms = (energy / samples as f64).sqrt();
        assert!((0.18..0.24).contains(&rms), "niveau {rms}");
        // Recherche : recul jusqu'à l'image clé (une toutes les 15 images).
        r.seek(1_100_000);
        let Some(MediaFrame::Video { pts: Some(p), .. }) = r.next(true) else { panic!("rien après la recherche") };
        assert!((950_000_000..=1_110_000_000).contains(&p), "reprise à {p}");
        let Some(MediaFrame::Audio { .. }) = r.next(false) else { panic!("pas de son après la recherche") };
        // Gamme imposée : la vidéo limitée relue comme complète perd de son
        // contraste (`force_range`).
        r.force_range(Some(true));
        r.seek(0);
        let Some(MediaFrame::Video { rgba, .. }) = r.next(true) else { panic!("image") };
        let c = &rgba[(24 * 64 + 32) * 4..][..3];
        assert!(c[0] <= 192 && c[1] >= 46, "{c:?}");
        drop(r);
        let _ = std::fs::remove_file(&tmp);
        assert!(MediaReader::open(&dir, &path, "", "", None).is_err());
    }

    /// MP4 : `nb_frames` rangé dans le fichier (`mp_media_get_frames`).
    #[test]
    fn nombre_d_images_mp4() {
        let Some(dir) = bin() else { return };
        let tmp = std::env::temp_dir().join(format!("obs-rs-frames-{}.mp4", std::process::id()));
        let spec = Spec {
            url: tmp.to_string_lossy().into_owned(),
            format: None,
            muxer: String::new(),
            video: Some(VideoSpec {
                codec: "libx264".into(),
                width: 32,
                height: 32,
                fps: (25, 1),
                options: vec![("preset".into(), "veryfast".into())],
                color: ColorSpace::Bt709,
                full_range: false,
                pix_fmt: "yuv420p".into(),
            }),
            audio: Vec::new(),
        };
        let mut w = Writer::open(&dir, &spec).expect("ouverture");
        let px: Vec<u8> = [10u8, 200, 30, 255].repeat(32 * 32);
        for f in 0..37 {
            w.video(&px, 32, 32, f).expect("image");
        }
        w.finish().expect("fin");
        let r = MediaReader::open(&dir, &tmp.to_string_lossy(), "", "", None);
        let _ = std::fs::remove_file(&tmp);
        let r = r.expect("lecture");
        assert_eq!(r.nb_frames(), 37);
    }

    /// Rappel d'interruption posé (positions d'`AVFormatContext` vérifiées
    /// par `fflags=nobuffer`) : un flux réseau muet est abandonné dès que
    /// le drapeau se lève.
    #[test]
    fn lecture_interrompue() {
        let Some(dir) = bin() else { return };
        let tmp = std::env::temp_dir().join(format!("obs-rs-media-int-{}.mkv", std::process::id()));
        let mut spec = Spec {
            url: tmp.to_string_lossy().into_owned(),
            format: None,
            muxer: String::new(),
            video: Some(VideoSpec {
                codec: "libx264".into(),
                width: 32,
                height: 32,
                fps: (30, 1),
                options: Vec::new(),
                color: ColorSpace::Bt709,
                full_range: false,
                pix_fmt: "yuv420p".into(),
            }),
            audio: Vec::new(),
        };
        let mut w = Writer::open(&dir, &spec).expect("ouverture");
        for f in 0..3 {
            w.video(&[9u8; 32 * 32 * 4], 32, 32, f).expect("image");
        }
        w.finish().expect("fin");
        spec.url.clear();
        let path = tmp.to_string_lossy().into_owned();
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r = MediaReader::open(&dir, &path, "", "fflags=nobuffer", Some(flag.clone())).expect("ouverture");
        // AVFMT_FLAG_NOBUFFER (0x40) lu à la position de `flags`.
        assert_ne!(r.inner.format_flags() & 0x40, 0);
        drop(r);
        let _ = std::fs::remove_file(&tmp);
        // Flux réseau muet : l'attente s'arrête quand le drapeau se lève.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("tcp://127.0.0.1:{}", l.local_addr().unwrap().port());
        let keep = std::thread::spawn(move || l.accept().map(|(c, _)| c));
        let f2 = flag.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            f2.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let t = std::time::Instant::now();
        let e = MediaReader::open(&dir, &url, "mpegts", "", Some(flag)).err();
        assert!(e.is_some(), "ouverture interrompue");
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "{:?}", t.elapsed());
        drop(keep);
    }

    /// Réglage inconnu : refusé avec son nom, rien n'est écrit.
    #[test]
    fn diffusion_rtmp_locale() {
        let Some(bin) = bin() else { return };
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let server = format!("rtmp://127.0.0.1:{port}/live");
        let listen = format!("{server}/cle");
        let b = bin.clone();
        let rx = std::thread::spawn(move || probe_with(&b, &listen, &[("listen", "1"), ("timeout", "10")]));
        std::thread::sleep(std::time::Duration::from_millis(300));
        let spec = Spec {
            url: server.clone(),
            format: Some("flv".into()),
            muxer: String::new(),
            video: Some(VideoSpec {
                codec: "libx264".into(),
                width: 64,
                height: 64,
                fps: (30, 1),
                options: vec![("preset".into(), "ultrafast".into()), ("g".into(), "30".into())],
                color: ColorSpace::Bt709,
                full_range: false,
                pix_fmt: "yuv420p".into(),
            }),
            audio: vec![AudioSpec {
                codec: "aac".into(),
                sample_rate: 48000,
                channels: 2,
                bitrate: 128,
                title: String::new(),
                options: vec![],
            }],
        };
        let (mut enc, streams) = Encoder::open(&bin, &spec).unwrap();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let io = vec![("rtmp_playpath".to_owned(), "cle".to_owned())];
        let mut mux = Muxer::open(&bin, &streams, &server, Some("flv"), "", &io, cancel).unwrap();
        let img = vec![90u8; 64 * 64 * 4];
        let tone = vec![0.1f32; 1600];
        let mut keys = 0;
        for i in 0..60 {
            enc.video(&img, 64, 64, i).unwrap();
            enc.audio(0, &[&tone, &tone], i * 1600).unwrap();
            for p in enc.take() {
                keys += usize::from(p.video && p.key);
                mux.write(&p).unwrap();
            }
        }
        for p in enc.finish().unwrap() {
            mux.write(&p).unwrap();
        }
        assert!(mux.bytes() > 0 && keys >= 2);
        mux.finish().unwrap();
        let (fmt, got) = rx.join().unwrap().expect("réception");
        assert_eq!(fmt, "flv");
        let v = got.iter().find(|(n, _)| n == "h264").expect("vidéo reçue");
        assert_eq!(v.1, 60, "{got:?}");
        assert!(got.iter().any(|(n, c)| n == "aac" && *c >= 90), "{got:?}");
    }

    /// SRT (mpegts) : appelant vers un récepteur local en écoute ; la clé
    /// part en `streamid`, comme `obs-ffmpeg-mpegts.c`.
    #[test]
    fn diffusion_srt_locale() {
        let Some(bin) = bin() else { return };
        // Écouteur sur un port libre ; s'il n'a pas pu s'ouvrir (port pris
        // entre-temps), un autre port.
        let listener = || {
            let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            let b = bin.clone();
            let listen = format!("srt://127.0.0.1:{port}?mode=listener&listen_timeout=10000000");
            let rx = std::thread::spawn(move || probe_with(&b, &listen, &[]));
            std::thread::sleep(std::time::Duration::from_millis(300));
            (port, rx)
        };
        let (mut port, mut rx) = listener();
        for _ in 0..5 {
            if !rx.is_finished() {
                break;
            }
            eprintln!("écouteur SRT fermé (flux reçu : {:?})", rx.join().map(|r| r.is_some()));
            (port, rx) = listener();
        }
        let url = format!("srt://127.0.0.1:{port}");
        let spec = Spec {
            url: url.clone(),
            format: Some("mpegts".into()),
            muxer: String::new(),
            video: Some(VideoSpec {
                codec: "libx264".into(),
                width: 64,
                height: 64,
                fps: (30, 1),
                options: vec![("preset".into(), "ultrafast".into()), ("g".into(), "30".into())],
                color: ColorSpace::Bt709,
                full_range: false,
                pix_fmt: "yuv420p".into(),
            }),
            audio: vec![],
        };
        let (mut enc, streams) = Encoder::open(&bin, &spec).unwrap();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let io = vec![("streamid".to_owned(), "cle".to_owned())];
        // L'écouteur peut tarder à s'ouvrir quand la machine est chargée :
        // quelques tentatives avant d'échouer.
        let mut tries = 0;
        let mut mux = loop {
            match Muxer::open(&bin, &streams, &url, Some("mpegts"), "", &io, cancel.clone()) {
                Ok(m) => break m,
                Err(e) if tries < 10 => {
                    tries += 1;
                    eprintln!("connexion SRT, nouvel essai : {e}");
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
                Err(e) => panic!("{e}"),
            }
        };
        let img = vec![90u8; 64 * 64 * 4];
        for i in 0..60 {
            enc.video(&img, 64, 64, i).unwrap();
            for p in enc.take() {
                mux.write(&p).unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for p in enc.finish().unwrap() {
            mux.write(&p).unwrap();
        }
        // SRT en direct : laisser partir les derniers paquets avant de fermer.
        std::thread::sleep(std::time::Duration::from_millis(500));
        mux.finish().unwrap();
        let (fmt, got) = rx.join().unwrap().expect("réception");
        assert_eq!(fmt, "mpegts");
        let v = got.iter().find(|(n, _)| n == "h264").expect("vidéo reçue");
        assert!(v.1 >= 55, "{got:?}");
    }

    /// Image H.264 de test vers `url`, puis relue par l'écouteur.
    fn envoi_local(bin: &Path, url: &str, format: &str, io: &[(String, String)]) {
        let spec = Spec {
            url: url.to_owned(),
            format: Some(format.into()),
            muxer: String::new(),
            video: Some(VideoSpec {
                codec: "libx264".into(),
                width: 64,
                height: 64,
                fps: (30, 1),
                options: vec![("preset".into(), "ultrafast".into()), ("g".into(), "30".into())],
                color: ColorSpace::Bt709,
                full_range: false,
                pix_fmt: "yuv420p".into(),
            }),
            audio: vec![],
        };
        let (mut enc, streams) = Encoder::open(bin, &spec).unwrap();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut mux = Muxer::open(bin, &streams, url, Some(format), "", io, cancel).unwrap();
        let img = vec![90u8; 64 * 64 * 4];
        for i in 0..60 {
            enc.video(&img, 64, 64, i).unwrap();
            for p in enc.take() {
                mux.write(&p).unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for p in enc.finish().unwrap() {
            mux.write(&p).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        mux.finish().unwrap();
    }

    /// RIST (mpegts) chiffré : la clé part en secret partagé
    /// (`obs-ffmpeg-mpegts.c`), l'écouteur local la connaît.
    #[test]
    fn diffusion_rist_locale() {
        let Some(bin) = bin() else { return };
        // RIST passe par UDP sans connexion : un écouteur qui n'a pas pu
        // ouvrir son port (pris entre-temps, ou son voisin RTCP) ne reçoit
        // rien ; l'essai recommence alors sur d'autres ports.
        let mut last = None;
        for _ in 0..3 {
            let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            // librist : port pair.
            let port = port & !1;
            let b = bin.clone();
            let listen = format!("rist://@127.0.0.1:{port}");
            let rx = std::thread::spawn(move || {
                // Sans connexion, pas de fin de flux : la lecture s'arrête au
                // premier silence de deux secondes.
                probe_with(&b, &listen, &[("secret", "cle-de-test"), ("encryption", "128"), ("rw_timeout", "2000000")])
            });
            std::thread::sleep(std::time::Duration::from_millis(300));
            let io = vec![("secret".to_owned(), "cle-de-test".to_owned()), ("encryption".to_owned(), "128".to_owned())];
            envoi_local(&bin, &format!("rist://127.0.0.1:{port}"), "mpegts", &io);
            last = rx.join().unwrap();
            if last.as_ref().is_some_and(|(_, got)| got.iter().any(|(n, c)| n == "h264" && *c >= 50)) {
                break;
            }
            eprintln!("RIST : rien reçu sur le port {port}, nouvel essai");
        }
        let (fmt, got) = last.expect("réception");
        assert_eq!(fmt, "mpegts");
        let v = got.iter().find(|(n, _)| n == "h264").expect("vidéo reçue");
        assert!(v.1 >= 50, "{got:?}");
    }

    /// Terminateur TLS d'une connexion : déchiffre ce qui arrive sur
    /// `tls` et le relaie en clair vers `plain`, dans les deux sens.
    fn relais_tls(tls: std::net::TcpListener, plain: u16, cert: &Path, key: &Path) {
        use rustls::pki_types::pem::PemObject;
        use rustls::pki_types::{CertificateDer, PrivateKeyDer};
        use std::io::{ErrorKind, Read, Write};
        let certs = vec![CertificateDer::from_pem_file(cert).unwrap()];
        let key = PrivateKeyDer::from_pem_file(key).unwrap();
        // ring n'a pas d'échange post-quantique : sans importance pour un
        // relais local de test.
        #[allow(deprecated)]
        let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap();
        let (sock, _) = tls.accept().unwrap();
        let out = std::net::TcpStream::connect(("127.0.0.1", plain)).unwrap();
        let tick = Some(std::time::Duration::from_millis(5));
        sock.set_read_timeout(tick).unwrap();
        out.set_read_timeout(tick).unwrap();
        let conn = rustls::ServerConnection::new(std::sync::Arc::new(config)).unwrap();
        let mut a = rustls::StreamOwned::new(conn, sock);
        let mut b = out;
        let mut buf = vec![0u8; 64 * 1024];
        let idle = |e: &std::io::Error| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut);
        loop {
            match a.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => b.write_all(&buf[..n]).unwrap(),
                Err(e) if idle(&e) => {}
                Err(_) => break,
            }
            match b.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if a.write_all(&buf[..n]).and_then(|()| a.flush()).is_err() {
                        break;
                    }
                }
                Err(e) if idle(&e) => {}
                Err(_) => break,
            }
        }
    }

    /// RTMPS : RTMP dans TLS, vers un serveur RTMP local derrière un
    /// terminateur TLS au certificat auto-signé (créé par `openssl`,
    /// test sauté sans lui).
    #[test]
    fn diffusion_rtmps_locale() {
        let Some(bin) = bin() else { return };
        let dir = std::env::temp_dir().join(format!("obs-rs-rtmps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
        let made = std::process::Command::new("openssl")
            .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=127.0.0.1"])
            .arg("-keyout")
            .arg(&key)
            .arg("-out")
            .arg(&cert)
            .output()
            .is_ok_and(|o| o.status.success());
        if !made {
            eprintln!("openssl absent : test sauté");
            return;
        }
        let plain = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let b = bin.clone();
        let listen = format!("rtmp://127.0.0.1:{plain}/live/cle");
        let rx = std::thread::spawn(move || probe_with(&b, &listen, &[("listen", "1"), ("timeout", "10")]));
        let tls = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = tls.local_addr().unwrap().port();
        let (c, k) = (cert.clone(), key.clone());
        std::thread::sleep(std::time::Duration::from_millis(300));
        let relay = std::thread::spawn(move || relais_tls(tls, plain, &c, &k));
        let io = vec![("rtmp_playpath".to_owned(), "cle".to_owned())];
        envoi_local(&bin, &format!("rtmps://127.0.0.1:{port}/live"), "flv", &io);
        let got = rx.join().unwrap();
        relay.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let (fmt, got) = got.expect("réception");
        assert_eq!(fmt, "flv");
        let v = got.iter().find(|(n, _)| n == "h264").expect("vidéo reçue");
        assert_eq!(v.1, 60, "{got:?}");
    }

    /// Une connexion qui n'aboutit pas est interrompue par `cancel`.
    #[test]
    fn connexion_interrompue() {
        let Some(bin) = bin() else { return };
        // Un port qui accepte la connexion TCP mais ne répond jamais.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let spec = Spec {
            url: format!("rtmp://127.0.0.1:{port}/live"),
            format: Some("flv".into()),
            muxer: String::new(),
            video: None,
            audio: vec![AudioSpec {
                codec: "aac".into(),
                sample_rate: 48000,
                channels: 2,
                bitrate: 128,
                title: String::new(),
                options: vec![],
            }],
        };
        let (_enc, streams) = Encoder::open(&bin, &spec).unwrap();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let c = cancel.clone();
        let t0 = std::time::Instant::now();
        let h = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            c.store(true, std::sync::atomic::Ordering::Release);
        });
        let r = Muxer::open(&bin, &streams, &spec.url, Some("flv"), "", &[], cancel);
        h.join().unwrap();
        assert!(r.is_err());
        assert!(t0.elapsed() < std::time::Duration::from_secs(5), "{:?}", t0.elapsed());
        drop(l);
    }

    #[test]
    fn reglage_inconnu_refuse() {
        let Some(dir) = bin() else { return };
        let tmp = std::env::temp_dir().join(format!("obs-rs-enc-bad-{}.mp4", std::process::id()));
        let spec = Spec {
            url: tmp.to_string_lossy().into_owned(),
            format: None,
            muxer: String::new(),
            video: Some(VideoSpec {
                codec: "libx264".into(),
                width: 32,
                height: 32,
                fps: (30, 1),
                options: vec![("pas_un_reglage".into(), "1".into())],
                color: ColorSpace::Bt709,
                full_range: false,
                pix_fmt: "yuv420p".into(),
            }),
            audio: Vec::new(),
        };
        let e = Writer::open(&dir, &spec).err().expect("refus");
        assert!(e.contains("pas_un_reglage"), "{e}");
        let _ = std::fs::remove_file(&tmp);
    }
}
