//! Réglages matériels d'un périphérique de capture vidéo DirectShow
//! (`IAMCameraControl` : panoramique, zoom, mise au point… ;
//! `IAMVideoProcAmp` : luminosité, contraste, gain…), pour le filtre
//! « Move Video Capture Device » du module Move
//! (`move-directshow-filter.cpp`).
//!
//! Les interfaces COM restent dans un fil à elles, en appartement simple ;
//! [`DeviceControl`] lui passe chaque appel et attend la réponse.

use std::sync::mpsc;

/// L'interface visée.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Iface {
    /// `IAMCameraControl`
    Camera,
    /// `IAMVideoProcAmp`
    ProcAmp,
}

/// `GetRange` : minimum, maximum, pas, valeur par défaut, drapeaux.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Range {
    pub min: i32,
    pub max: i32,
    pub delta: i32,
    pub default: i32,
    pub caps: i32,
}

/// `encode_dstr` : « # » puis « : » échappés.
pub fn encode(s: &str) -> String {
    s.replace('#', "#22").replace(':', "#3A")
}

/// Identifiant d'un périphérique : nom et chemin échappés, joints par
/// « : » (`move_directshow_properties`, `LoadDevice`).
pub fn device_id(name: &str, path: &str) -> String {
    format!("{}:{}", encode(name), encode(path))
}

enum Cmd {
    Has(Iface, mpsc::Sender<bool>),
    Get(Iface, i32, mpsc::Sender<Option<(i32, i32)>>),
    Range(Iface, i32, mpsc::Sender<Option<Range>>),
    Set(Iface, i32, i32, i32),
}

/// Les interfaces d'un périphérique, dans leur fil. Rien n'est lié tant
/// que le périphérique n'est pas trouvé : chaque appel rend alors `None`.
pub struct DeviceControl {
    tx: mpsc::Sender<Cmd>,
}

impl DeviceControl {
    /// `LoadDevice` : le périphérique dont l'identifiant est `id` (vide :
    /// aucun).
    pub fn open(id: &str) -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let id = id.to_owned();
        let _ = std::thread::Builder::new().name("move_directshow_thread".into()).spawn(move || imp::serve(&id, rx));
        Self { tx }
    }

    /// L'interface est présente.
    pub fn has(&self, iface: Iface) -> bool {
        let (tx, rx) = mpsc::channel();
        self.tx.send(Cmd::Has(iface, tx)).ok().and_then(|_| rx.recv().ok()).unwrap_or(false)
    }

    /// `Get` : valeur et drapeaux, `None` sans l'interface ou si l'appel ne
    /// rend pas `S_OK`.
    pub fn get(&self, iface: Iface, prop: i32) -> Option<(i32, i32)> {
        let (tx, rx) = mpsc::channel();
        self.tx.send(Cmd::Get(iface, prop, tx)).ok()?;
        rx.recv().ok().flatten()
    }

    /// `GetRange`
    pub fn range(&self, iface: Iface, prop: i32) -> Option<Range> {
        let (tx, rx) = mpsc::channel();
        self.tx.send(Cmd::Range(iface, prop, tx)).ok()?;
        rx.recv().ok().flatten()
    }

    /// `Set`
    pub fn set(&self, iface: Iface, prop: i32, value: i32, flags: i32) {
        let _ = self.tx.send(Cmd::Set(iface, prop, value, flags));
    }
}

/// Noms et identifiants des périphériques de capture vidéo, sans les
/// ouvrir (`move_directshow_properties`).
pub fn video_devices() -> Vec<(String, String)> {
    imp::video_devices()
}

#[cfg(windows)]
mod imp {
    use super::{Cmd, Iface, Range, device_id};
    use std::sync::mpsc;
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::Media::DirectShow::{IAMCameraControl, IAMVideoProcAmp, IBaseFilter, ICreateDevEnum};
    use windows::Win32::Media::MediaFoundation::{CLSID_SystemDeviceEnum, CLSID_VideoInputDeviceCategory};
    use windows::Win32::System::Com::StructuredStorage::IPropertyBag;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IEnumMoniker,
        IMoniker,
    };
    use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VariantClear};
    use windows::core::{Interface, PCWSTR, w};

    fn read_bstr(bag: &IPropertyBag, key: PCWSTR) -> Option<String> {
        let mut v = VARIANT::default();
        // SAFETY: VARIANT de sortie, vidé après lecture.
        unsafe {
            if bag.Read(key, &mut v, None).is_err() {
                return None;
            }
            let out =
                (v.Anonymous.Anonymous.vt == VT_BSTR).then(|| v.Anonymous.Anonymous.Anonymous.bstrVal.to_string());
            let _ = VariantClear(&mut v);
            out
        }
    }

    /// Chaque moniker de la catégorie vidéo, avec son identifiant.
    fn monikers() -> Vec<(IMoniker, String, String)> {
        let mut out = Vec::new();
        // SAFETY: création de l'énumérateur système de DirectShow.
        let Ok(e): windows::core::Result<ICreateDevEnum> =
            (unsafe { CoCreateInstance(&CLSID_SystemDeviceEnum, None, CLSCTX_INPROC_SERVER) })
        else {
            return out;
        };
        let mut list: Option<IEnumMoniker> = None;
        // SAFETY: énumérateur de sortie ; S_FALSE (aucun périphérique) le laisse vide.
        if unsafe { e.CreateClassEnumerator(&CLSID_VideoInputDeviceCategory, &mut list, 0) }.is_err() {
            return out;
        }
        let Some(list) = list else { return out };
        loop {
            let mut m = [None];
            // SAFETY: un moniker à la fois.
            if unsafe { list.Next(&mut m, None) } != S_OK {
                break;
            }
            let Some(m) = m[0].take() else { break };
            // SAFETY: propriétés du moniker (nom, chemin).
            let Ok(bag) = (unsafe { m.BindToStorage::<_, _, IPropertyBag>(None, None) }) else { continue };
            let name = read_bstr(&bag, w!("FriendlyName")).unwrap_or_default();
            let path = read_bstr(&bag, w!("DevicePath")).unwrap_or_default();
            let id = device_id(&name, &path);
            out.push((m, name, id));
        }
        out
    }

    pub fn video_devices() -> Vec<(String, String)> {
        with_com(|| monikers().into_iter().map(|(_, n, id)| (n, id)).collect())
    }

    fn with_com<T>(f: impl FnOnce() -> T) -> T {
        // SAFETY: initialisation COM du fil courant, défaite à la fin.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let out = f();
        if hr.is_ok() {
            // SAFETY: équilibre le CoInitializeEx réussi de ce fil.
            unsafe { CoUninitialize() };
        }
        out
    }

    /// `LoadDevice` : le filtre du périphérique, puis ses deux interfaces.
    fn load(id: &str) -> (Option<IAMCameraControl>, Option<IAMVideoProcAmp>) {
        if id.is_empty() {
            return (None, None);
        }
        let Some((m, ..)) = monikers().into_iter().find(|(_, _, x)| x == id) else { return (None, None) };
        // SAFETY: liaison du moniker à son filtre.
        let Ok(filter) = (unsafe { m.BindToObject::<_, _, IBaseFilter>(None, None) }) else { return (None, None) };
        (filter.cast().ok(), filter.cast().ok())
    }

    pub(super) fn serve(id: &str, rx: mpsc::Receiver<Cmd>) {
        with_com(|| {
            let (cam, amp) = load(id);
            for cmd in rx {
                match cmd {
                    Cmd::Has(i, tx) => {
                        let _ = tx.send(match i {
                            Iface::Camera => cam.is_some(),
                            Iface::ProcAmp => amp.is_some(),
                        });
                    }
                    Cmd::Get(i, p, tx) => {
                        let (mut v, mut f) = (0i32, 0i32);
                        // SAFETY: deux entiers de sortie valides ; le code
                        // rendu est comparé à S_OK comme le module.
                        let hr = unsafe {
                            match i {
                                Iface::Camera => cam
                                    .as_ref()
                                    .map(|c| (Interface::vtable(c).Get)(Interface::as_raw(c), p, &mut v, &mut f)),
                                Iface::ProcAmp => amp
                                    .as_ref()
                                    .map(|c| (Interface::vtable(c).Get)(Interface::as_raw(c), p, &mut v, &mut f)),
                            }
                        };
                        let _ = tx.send((hr == Some(S_OK)).then_some((v, f)));
                    }
                    Cmd::Range(i, p, tx) => {
                        let mut r = Range::default();
                        // SAFETY: cinq entiers de sortie valides.
                        let hr = unsafe {
                            match i {
                                Iface::Camera => cam.as_ref().map(|c| {
                                    (Interface::vtable(c).GetRange)(
                                        Interface::as_raw(c),
                                        p,
                                        &mut r.min,
                                        &mut r.max,
                                        &mut r.delta,
                                        &mut r.default,
                                        &mut r.caps,
                                    )
                                }),
                                Iface::ProcAmp => amp.as_ref().map(|c| {
                                    (Interface::vtable(c).GetRange)(
                                        Interface::as_raw(c),
                                        p,
                                        &mut r.min,
                                        &mut r.max,
                                        &mut r.delta,
                                        &mut r.default,
                                        &mut r.caps,
                                    )
                                }),
                            }
                        };
                        let _ = tx.send((hr == Some(S_OK)).then_some(r));
                    }
                    Cmd::Set(i, p, v, f) => {
                        // SAFETY: appel simple de l'interface présente.
                        unsafe {
                            let _ = match i {
                                Iface::Camera => cam.as_ref().map(|c| c.Set(p, v, f)),
                                Iface::ProcAmp => amp.as_ref().map(|c| c.Set(p, v, f)),
                            };
                        }
                    }
                }
            }
        });
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Cmd;
    use std::sync::mpsc;

    pub fn video_devices() -> Vec<(String, String)> {
        Vec::new()
    }

    pub(super) fn serve(_: &str, rx: mpsc::Receiver<Cmd>) {
        for cmd in rx {
            match cmd {
                Cmd::Has(_, tx) => {
                    let _ = tx.send(false);
                }
                Cmd::Get(_, _, tx) => {
                    let _ = tx.send(None);
                }
                Cmd::Range(_, _, tx) => {
                    let _ = tx.send(None);
                }
                Cmd::Set(..) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiant_echappe() {
        assert_eq!(device_id("Cam #1: x", r"\\?\usb#vid"), r"Cam #221#3A x:\\?\usb#22vid");
    }

    /// Sans périphérique : aucune interface, aucun appel n'aboutit.
    #[test]
    fn aucun_peripherique() {
        let d = DeviceControl::open("");
        assert!(!d.has(Iface::Camera) && !d.has(Iface::ProcAmp));
        assert_eq!(d.get(Iface::Camera, 0), None);
        assert_eq!(d.range(Iface::ProcAmp, 0), None);
        d.set(Iface::Camera, 0, 1, 0);
    }
}
