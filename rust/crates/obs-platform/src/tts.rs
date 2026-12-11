//! Synthèse vocale de Windows (SAPI 5) : un texte lu par une voix
//! installée, rendu en fichier WAV. Elle sert à lire les messages des dons
//! dans la boîte d'alertes, sans service en ligne.

/// Une voix installée.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    /// Identifiant de SAPI (clé du registre).
    pub id: String,
    /// Nom montré (« Microsoft Hortense Desktop - French »).
    pub name: String,
}

/// Les voix installées : celles de SAPI, puis celles de Windows.
pub fn voices() -> Vec<Voice> {
    #[cfg(windows)]
    {
        imp::voices()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Lit `text` avec la voix `voice` (vide : celle du système) ; `rate` de
/// -10 (lent) à 10 (rapide). Rend un fichier WAV, mono, 16 bits, 22 kHz.
pub fn to_wav(text: &str, voice: &str, rate: i32) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    {
        imp::to_wav(text, voice, rate)
    }
    #[cfg(not(windows))]
    {
        let _ = (text, voice, rate);
        Err("la synthèse vocale n'existe que sous Windows".into())
    }
}

/// Durée d'un WAV de [`to_wav`], en secondes.
pub fn wav_seconds(wav: &[u8]) -> f32 {
    let u32_at = |i: usize| wav.get(i..i + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let rate = u32_at(28).max(1);
    wav.len().saturating_sub(44) as f32 / rate as f32
}

#[cfg(windows)]
mod imp {
    use super::Voice;
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows::Win32::Media::Audio::WAVEFORMATEX;
    use windows::Win32::Media::Speech::{
        IEnumSpObjectTokens, ISpObjectToken, ISpObjectTokenCategory, ISpStream, ISpVoice, SPCAT_VOICES, SPF_IS_NOT_XML,
        SPFM_CREATE_ALWAYS, SpObjectTokenCategory, SpStream, SpVoice,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::core::{GUID, HSTRING, PCWSTR, PWSTR};

    const SPDFID_WAVEFORMATEX: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
    /// Voix de Windows 10 et 11, que SAPI ne liste pas d'elle-même.
    const ONECORE: &str = r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech_OneCore\Voices";

    fn with_com<T>(f: impl FnOnce() -> T) -> T {
        // SAFETY : appariée avec `CoUninitialize` quand elle réussit.
        let ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let r = f();
        if ok {
            // SAFETY : `CoInitializeEx` a réussi sur ce fil.
            unsafe { CoUninitialize() };
        }
        r
    }

    /// # Safety
    /// `p` est une chaîne allouée par COM, ou nulle.
    unsafe fn take(p: PWSTR) -> String {
        if p.is_null() {
            return String::new();
        }
        // SAFETY : chaîne de SAPI terminée par un zéro, rendue une fois.
        unsafe {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const _));
            s
        }
    }

    fn tokens() -> Vec<(Voice, ISpObjectToken)> {
        let mut out: Vec<(Voice, ISpObjectToken)> = Vec::new();
        // SAFETY : appels COM sur des objets valides.
        unsafe {
            for category in [HSTRING::from_wide(SPCAT_VOICES.as_wide()), HSTRING::from(ONECORE)] {
                let Ok(cat) = CoCreateInstance::<_, ISpObjectTokenCategory>(&SpObjectTokenCategory, None, CLSCTX_ALL)
                else {
                    continue;
                };
                if cat.SetId(&category, false).is_err() {
                    continue;
                }
                let Ok(list) = cat.EnumTokens(PCWSTR::null(), PCWSTR::null()) else { continue };
                let list: IEnumSpObjectTokens = list;
                loop {
                    let mut token: Option<ISpObjectToken> = None;
                    if list.Next(1, &mut token, None).is_err() {
                        break;
                    }
                    let Some(t) = token else { break };
                    let id = t.GetId().map(|p| take(p)).unwrap_or_default();
                    let name = t.GetStringValue(PCWSTR::null()).map(|p| take(p)).unwrap_or_default();
                    if !id.is_empty() && !out.iter().any(|(v, _)| v.name == name) {
                        out.push((Voice { id, name }, t));
                    }
                }
            }
        }
        out
    }

    pub fn voices() -> Vec<Voice> {
        with_com(|| tokens().into_iter().map(|(v, _)| v).collect())
    }

    pub fn to_wav(text: &str, voice: &str, rate: i32) -> Result<Vec<u8>, String> {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("obs-rs-voix-{}-{n}.wav", std::process::id()));
        let r = with_com(|| -> windows::core::Result<()> {
            const RATE: u32 = 22_050;
            let f = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 1,
                nSamplesPerSec: RATE,
                nAvgBytesPerSec: RATE * 2,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            // SAFETY : appels COM sur des objets valides ; `f` et les
            // chaînes vivent jusqu'à la fin de l'appel.
            unsafe {
                let v: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
                if !voice.is_empty()
                    && let Some((_, t)) = tokens().into_iter().find(|(x, _)| x.id == voice)
                {
                    v.SetVoice(&t)?;
                }
                v.SetRate(rate.clamp(-10, 10))?;
                let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
                let p = HSTRING::from(path.as_os_str());
                let id = Some(&SPDFID_WAVEFORMATEX as *const GUID);
                stream.BindToFile(&p, SPFM_CREATE_ALWAYS, id, Some(&f as *const _), 0)?;
                v.SetOutput(&stream, true)?;
                // Le texte vient du public : jamais lu comme du XML de SAPI.
                v.Speak(&HSTRING::from(text), SPF_IS_NOT_XML.0 as u32, None)?;
                v.WaitUntilDone(u32::MAX)?;
                stream.Close()
            }
        });
        let bytes = std::fs::read(&path);
        let _ = std::fs::remove_file(&path);
        r.map_err(|e| e.message())?;
        bytes.map_err(|e| e.to_string())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn texte_lu() {
        let v = voices();
        if v.is_empty() {
            eprintln!("aucune voix installée : essai sauté");
            return;
        }
        assert!(v.iter().all(|v| !v.id.is_empty() && !v.name.is_empty()), "{v:?}");
        let wav = to_wav("Merci pour le don <b>de</b> cinq euros !", &v[0].id, 0).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        let secs = wav_seconds(&wav);
        assert!((1.0..20.0).contains(&secs), "{secs} s");
        // Plus vite : plus court.
        let fast = to_wav("Merci pour le don <b>de</b> cinq euros !", &v[0].id, 8).unwrap();
        assert!(wav_seconds(&fast) < secs);
        // Une voix inconnue : celle du système.
        assert!(to_wav("a", "inconnue", 0).is_ok());
    }
}
