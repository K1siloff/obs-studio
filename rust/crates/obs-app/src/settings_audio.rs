//! Page Audio des paramètres (`LoadAudioSettings` / `SaveAudioSettings`) :
//! fréquence et canaux (pris en compte au redémarrage, comme OBS), vumètres,
//! tampon faible latence, périphériques audio globaux (`ResetAudioDevice`)
//! et réglages « appuyer pour couper / parler » de chaque source audio.

use crate::model::Loaded;
use obs_config::Config;
use obs_scene::Source;

pub(crate) const SAMPLE_RATES: [&str; 2] = ["44.1 kHz", "48 kHz"];
pub(crate) const CHANNELS: [&str; 7] = ["Mono", "Stereo", "2.1", "4.0", "4.1", "5.1", "7.1"];
pub(crate) const DECAYS: [(&str, f64); 3] =
    [("Rapide", 23.53), ("Moyen (Type I PPM)", 11.76), ("Lent (Type II PPM)", 8.57)];
pub(crate) const PEAKS: [&str; 2] = ["Crête des échantillons audio", "Crête exacte (plus grande utilisation du CPU)"];

/// Périphériques globaux : clé dans la collection, entrée ou sortie,
/// libellé de la page et nom donné à une source créée (`Basic.AuxDevice1`
/// n'est pas traduit en français : OBS écrit « Mic/Aux »).
pub(crate) const GLOBALS: [(&str, bool, &str, &str); 6] = [
    ("DesktopAudioDevice1", false, "Audio du bureau", "Audio du bureau"),
    ("DesktopAudioDevice2", false, "Audio du bureau 2", "Audio du bureau 2"),
    ("AuxAudioDevice1", true, "Audio micro/auxiliaire", "Mic/Aux"),
    ("AuxAudioDevice2", true, "Audio micro/auxiliaire 2", "Mic/Aux 2"),
    ("AuxAudioDevice3", true, "Audio micro/auxiliaire 3", "Mic/Aux 3"),
    ("AuxAudioDevice4", true, "Audio micro/auxiliaire 4", "Mic/Aux 4"),
];

pub(crate) const RESTART: &str = "Le programme doit être redémarré pour que les paramètres prennent effet.";
pub(crate) const UNKNOWN_DEVICE: &str = "[Périphérique non connecté ou non disponible]";
pub(crate) const MULTI_WARNING: &str = "Si vous diffusez en direct, vérifiez que votre service de diffusion prend en \
charge à la fois l'acquisition et la lecture du son surround. Par exemple, Facebook 360 Live prend entièrement en \
charge le son surround ; YouTube Live prend en charge l'acquisition audio 5.1 (et la lecture sur les téléviseurs).\n\n\
Les filtres audio OBS sont compatibles avec le son surround, bien que la prise en charge des plugins VST ne soit pas \
garantie.";
pub(crate) const LL_WARNING: &str = "Le mode de mise en mémoire tampon audio à faible latence peut causer des \
problèmes d'audio ou arrêter la lecture à partir de certaines sources.";

/// `IsSurround`
pub(crate) fn is_surround(s: &str) -> bool {
    matches!(s, "2.1" | "4.0" | "4.1" | "5.1" | "7.1")
}

/// Une liste de périphérique global : éléments (nom, identifiant) et
/// identifiant choisi.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DeviceChoice {
    pub items: Vec<(String, String)>,
    pub current: String,
    /// Périphérique enregistré introuvable (libellé en rouge dans OBS).
    pub missing: bool,
}

/// `LoadListValues` : « Désactivé », puis la liste du type ; le
/// périphérique enregistré absent de la liste est ajouté en tête.
pub(crate) fn device_choice(devices: &[(String, String)], source: Option<&Source>) -> DeviceChoice {
    let mut items = vec![("Désactivé".to_owned(), "disabled".to_owned())];
    if !devices.is_empty() {
        items.push(("Par défaut".to_owned(), "default".to_owned()));
    }
    items.extend(devices.iter().cloned());
    let Some(s) = source else {
        return DeviceChoice { current: "disabled".into(), items, missing: false };
    };
    // `obs_source_get_settings` : réglages avec leurs valeurs par défaut.
    let id = match s.settings.get_string("device_id") {
        "" if !s.settings.has_user_value("device_id") => "default",
        v => v,
    }
    .to_owned();
    let missing = !items.iter().any(|(_, v)| *v == id);
    if missing {
        items.insert(0, (UNKNOWN_DEVICE.to_owned(), id.clone()));
    }
    DeviceChoice { items, current: id, missing }
}

/// Réglages « appuyer pour couper / parler » d'une source.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PushRow {
    pub uuid: String,
    pub name: String,
    pub ptm: bool,
    pub ptm_delay: i64,
    pub ptt: bool,
    pub ptt_delay: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AudioChanged {
    pub sample_rate: bool,
    pub channels: bool,
    pub decay: bool,
    pub peak: bool,
    pub low_latency: bool,
    /// Un périphérique global ou un réglage de source touché.
    pub sources: bool,
}

/// Confirmation demandée avant d'accepter un choix (`OBSMessageBox::question`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AudioAsk {
    /// Passage à une disposition multicanal (index choisi, index d'avant).
    Surround(usize, usize),
    LowLatency,
}

#[derive(Clone, Debug)]
pub(crate) struct AudioForm {
    pub sample_rate: usize,
    pub channels: usize,
    pub decay: usize,
    pub peak: usize,
    pub low_latency: bool,
    /// Valeurs au chargement (`channelIndex`, `sampleRateIndex`,
    /// `llBufferingEnabled`) : un écart demande un redémarrage.
    loaded: (usize, usize, bool),
    pub devices: Vec<DeviceChoice>,
    pub push: Vec<PushRow>,
    pub changed: AudioChanged,
    pub ask: Option<AudioAsk>,
}

impl AudioForm {
    /// `basic` : `basic.ini` du profil ; `user` : `user.ini`.
    pub fn load(basic: &Config, user: &Config, l: Option<&Loaded>) -> Self {
        let rate =
            if basic.has_user_value("Audio", "SampleRate") { basic.get_uint("Audio", "SampleRate") } else { 48000 };
        let sample_rate = if rate == 48000 { 1 } else { 0 };
        let speakers = basic.get_string("Audio", "ChannelSetup").unwrap_or("Stereo");
        let channels = match speakers {
            "Mono" => 0,
            "2.1" => 2,
            "4.0" => 3,
            "4.1" => 4,
            "5.1" => 5,
            "7.1" => 6,
            _ => 1,
        };
        let rate_d = if basic.has_user_value("Audio", "MeterDecayRate") {
            basic.get_double("Audio", "MeterDecayRate")
        } else {
            23.53
        };
        let decay = if rate_d == 11.76 {
            1
        } else if rate_d == 8.57 {
            2
        } else {
            0
        };
        let peak = match basic.get_uint("Audio", "PeakMeterType") {
            p @ 0..=1 => p as usize,
            _ => 0,
        };
        let low_latency = user.get_bool("Audio", "LowLatencyAudioBuffering");

        let globals: Vec<(String, Source)> = l.map(|l| l.globals.clone()).unwrap_or_default();
        let devices = GLOBALS
            .iter()
            .map(|(key, input, _, _)| {
                let list = crate::props::audio_devices(*input);
                device_choice(&list, globals.iter().find(|(k, _)| k == key).map(|(_, s)| s))
            })
            .collect();
        // `obs_enum_sources` : sources audio, périphériques globaux compris.
        let mut push = Vec::new();
        if let Some(l) = l {
            for s in globals.iter().map(|(_, s)| s).chain(l.sources.iter()) {
                if crate::model::has_audio(s) && !push.iter().any(|p: &PushRow| p.uuid == s.uuid) {
                    push.push(PushRow {
                        uuid: s.uuid.clone(),
                        name: s.name.clone(),
                        ptm: s.push_to_mute,
                        ptm_delay: s.push_to_mute_delay as i64,
                        ptt: s.push_to_talk,
                        ptt_delay: s.push_to_talk_delay as i64,
                    });
                }
            }
        }
        Self {
            sample_rate,
            channels,
            decay,
            peak,
            low_latency,
            loaded: (channels, sample_rate, low_latency),
            devices,
            push,
            changed: AudioChanged::default(),
            ask: None,
        }
    }

    /// `AudioChangedRestart` : message affiché tant qu'une valeur qui ne
    /// prend effet qu'au redémarrage diffère du chargement.
    pub fn restart_needed(&self) -> bool {
        (self.channels, self.sample_rate, self.low_latency) != self.loaded
    }

    /// `UpdateAudioWarnings`
    pub fn warnings(&self) -> String {
        let mut text = String::new();
        if is_surround(CHANNELS[self.channels]) {
            text = format!("ATTENTION : le son multicanal est activé.\n\n{MULTI_WARNING}");
        }
        if self.low_latency {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str("ATTENTION : La mise en mémoire tampon audio basse latence est activée.\n\n");
            text.push_str(LL_WARNING);
        }
        text
    }

    /// Choix des canaux (`SurroundWarning`) : passer au multicanal depuis
    /// une disposition qui ne l'est pas demande confirmation.
    pub fn pick_channels(&mut self, idx: usize) {
        if idx == self.channels {
            return;
        }
        let before = self.channels;
        self.channels = idx;
        self.changed.channels = true;
        if is_surround(CHANNELS[idx]) && !is_surround(CHANNELS[before]) {
            self.ask = Some(AudioAsk::Surround(idx, before));
        }
    }

    /// Case du tampon faible latence : l'activer demande confirmation.
    pub fn toggle_low_latency(&mut self, on: bool) {
        self.low_latency = on;
        self.changed.low_latency = true;
        if on {
            self.ask = Some(AudioAsk::LowLatency);
        }
    }

    /// Réponse à la confirmation : « Non » revient en arrière.
    pub fn answer(&mut self, yes: bool) {
        match self.ask.take() {
            Some(AudioAsk::Surround(_, before)) if !yes => self.channels = before,
            Some(AudioAsk::LowLatency) if !yes => self.low_latency = false,
            _ => {}
        }
    }

    pub fn any(&self) -> bool {
        self.changed != AudioChanged::default()
    }

    /// Tampon faible latence enregistré (case en orange s'il diffère).
    pub fn loaded_low_latency(&self) -> bool {
        self.loaded.2
    }

    /// Partie `basic.ini` / `user.ini` de `SaveAudioSettings`.
    pub fn save_config(&self, basic: &mut Config, user: &mut Config) {
        if self.changed.sample_rate {
            basic.set_uint("Audio", "SampleRate", if self.sample_rate == 1 { 48000 } else { 44100 });
        }
        if self.changed.channels {
            basic.set_string("Audio", "ChannelSetup", CHANNELS[self.channels]);
        }
        if self.changed.decay {
            basic.set_double("Audio", "MeterDecayRate", DECAYS[self.decay].1);
        }
        if self.changed.peak {
            basic.set_uint("Audio", "PeakMeterType", self.peak as u64);
        }
        if self.changed.low_latency {
            user.set_bool("Audio", "LowLatencyAudioBuffering", self.low_latency);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obs_data::Data;

    fn src(device: Option<&str>) -> Source {
        let mut d = Data::new();
        d.set_string("id", "wasapi_input_capture");
        let mut s = Data::new();
        if let Some(v) = device {
            s.set_string("device_id", v);
        }
        d.set_obj("settings", s);
        Source::from_data(&d)
    }

    #[test]
    fn listes_des_peripheriques_globaux() {
        let list = vec![("Micro".to_owned(), "{a}".to_owned())];
        let none = device_choice(&list, None);
        assert_eq!(none.current, "disabled");
        assert_eq!(none.items.iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), ["disabled", "default", "{a}"]);
        // Réglage absent : la valeur par défaut du type.
        assert_eq!(device_choice(&list, Some(&src(None))).current, "default");
        let gone = device_choice(&list, Some(&src(Some("{b}"))));
        assert!(gone.missing);
        assert_eq!(gone.items[0], (UNKNOWN_DEVICE.to_owned(), "{b}".to_owned()));
        // Aucun périphérique : pas de « Par défaut ».
        assert_eq!(device_choice(&[], None).items.len(), 1);
    }

    fn cfg(text: &str) -> Config {
        Config::parse(text)
    }

    #[test]
    fn chargement_confirmations_et_ecriture() {
        let basic = cfg("[Audio]\nSampleRate=44100\nChannelSetup=5.1\nMeterDecayRate=8.57\nPeakMeterType=9\n");
        let f = AudioForm::load(&basic, &cfg(""), None);
        assert_eq!((f.sample_rate, f.channels, f.decay, f.peak), (0, 5, 2, 0));
        assert!(f.warnings().starts_with("ATTENTION : le son multicanal est activé."));

        let mut f = AudioForm::load(&cfg(""), &cfg(""), None);
        assert_eq!((f.sample_rate, f.channels, f.decay), (1, 1, 0));
        assert!(!f.restart_needed() && f.warnings().is_empty());
        // Stéréo vers 5.1 : confirmation ; « Non » revient en stéréo.
        f.pick_channels(5);
        assert_eq!(f.ask, Some(AudioAsk::Surround(5, 1)));
        f.answer(false);
        assert_eq!(f.channels, 1);
        f.pick_channels(5);
        f.answer(true);
        assert_eq!(f.channels, 5);
        assert!(f.restart_needed());
        // 5.1 vers 7.1 : déjà multicanal, pas de question.
        f.pick_channels(6);
        assert_eq!(f.ask, None);
        f.toggle_low_latency(true);
        assert_eq!(f.ask, Some(AudioAsk::LowLatency));
        f.answer(false);
        assert!(!f.low_latency);
        f.decay = 1;
        f.changed.decay = true;
        let (mut b, mut u) = (cfg("[Twitch]\nToken=x\n"), cfg(""));
        f.save_config(&mut b, &mut u);
        assert_eq!(b.get_string("Audio", "ChannelSetup"), Some("7.1"));
        assert_eq!(b.get_double("Audio", "MeterDecayRate"), 11.76);
        assert!(!b.has_user_value("Audio", "SampleRate"));
        assert!(u.has_user_value("Audio", "LowLatencyAudioBuffering"));
        assert!(!u.get_bool("Audio", "LowLatencyAudioBuffering"));
        assert_eq!(b.get_string("Twitch", "Token"), Some("x"));
    }
}
