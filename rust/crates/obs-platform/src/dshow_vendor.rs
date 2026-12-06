//! Réglages propres à certaines cartes de capture (`device-vendor.cpp` de
//! libdshowcapture, avec le `capture-device-support` d'Elgato) : signal HDR
//! de l'entrée HDMI du 4K60 S+ (InfoFrame « Dynamic Range and Mastering »),
//! choix de son encodeur, et mappage tonal matériel des cartes AVerMedia
//! et Elgato (propriété du pilote, ou commande HID des HD60).

/// `HDMI_PACKET_SIZE` : paquet HDR lu en deux moitiés.
pub const HDMI_PACKET_SIZE: usize = 32;
/// `HDMI_INFOFRAME_TYPE_DR`
const INFOFRAME_TYPE_DR: u8 = 0x07;

/// `EGAVDeviceProperties::IsVideoHDR` sur un paquet lu : `None` quand il
/// est rejeté (somme fausse, type inattendu), sinon le signal HDR (EOTF
/// autre que le gamma SDR).
pub fn infoframe_hdr(buf: &[u8; HDMI_PACKET_SIZE]) -> Option<bool> {
    // `HDMI_IsInfoFrameValid` : en-tête de 3 octets, somme, charge utile ;
    // tous les octets s'additionnent à zéro (bornés au paquet lu).
    let size = (3 + 1 + usize::from(buf[2])).min(HDMI_PACKET_SIZE);
    if buf[..size].iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 {
        return None;
    }
    match buf[0] & 0x7f {
        INFOFRAME_TYPE_DR => Some(buf[4] & 0x07 != 0),
        // Paquet vide : pas de HDR (HD60 S+ hors HDR).
        0 if buf.iter().all(|b| *b == 0) => Some(false),
        _ => None,
    }
}

/// `GetElgatoUVCDeviceIDs` : HD60 S+, HD60 X, HD60 X rév. 2
/// (fabricant, produit).
pub const ELGATO_UVC_DEVICES: [(u16, u16); 3] = [(0x0FD9, 0x006A), (0x0FD9, 0x0082), (0x0FD9, 0x008A)];

/// `IsNewDeviceType` : tout sauf le HD60 S+.
pub fn is_new_device_type(product: u16) -> bool {
    product != 0x006A
}

/// `I2CAddress::MCU`
pub const I2C_MCU: u8 = 0x55;
/// `MCU_I2C_REGISTER::XET_HDR_TONEMAPPING`
pub const MCU_HDR_TONEMAPPING: u8 = 0x0A;

/// `ElgatoUVCDevice::WriteI2cData` : message et identifiant du rapport
/// HID (`HID_REPORT_ID_NEW::I2C_WRITE` ou `HID_REPORT_ID::I2C_WRITE_ID`).
pub fn i2c_write(new_type: bool, address: u8, register: u8, data: &[u8]) -> (Vec<u8>, u8) {
    let n = data.len() as u8;
    let mut m = if new_type {
        // Longueur du rapport, `REPORT_IIC_WRITE`, adresse, longueur écrite
        // (registre compris), registre.
        vec![4 + 1 + n, 6, address, 1 + n, register]
    } else {
        vec![address, register, n]
    };
    m.extend_from_slice(data);
    (m, if new_type { 6 } else { 11 })
}

/// `EGAVHID::WriteHID` : rapport de sortie de `output_len` octets,
/// l'identifiant en tête puis le message, le reste à zéro ; `None` si le
/// message n'y tient pas.
pub fn output_report(message: &[u8], report_id: u8, output_len: usize) -> Option<Vec<u8>> {
    if output_len == 0 || message.len() > output_len - 1 {
        return None;
    }
    let mut r = vec![0u8; output_len];
    r[0] = report_id;
    r[1..=message.len()].copy_from_slice(message);
    Some(r)
}

#[cfg(windows)]
pub(crate) mod imp {
    use std::ffi::c_void;
    use windows::Win32::Media::DirectShow::IBaseFilter;
    use windows::Win32::Media::KernelStreaming::{
        IKsControl, IKsPropertySet, IKsTopologyInfo, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0,
        KSNODETYPE_DEV_SPECIFIC, KSP_NODE, KSPROPERTY_TYPE_GET, KSPROPERTY_TYPE_SET, KSPROPERTY_TYPE_TOPOLOGY,
    };
    use windows::core::{GUID, Interface};

    /// Jeux de propriétés du pilote Elgato (4K60 Pro MK.2, 4K60 S+).
    const ELGATO_GC4K60_PRO_MK2: GUID = GUID::from_u128(0xd1e5209f_68fd_4529_bee0_5e7a1f479226);
    const ELGATO_GC4K60_S_PLUS: GUID = GUID::from_u128(0xd1e5209f_68fd_4529_bee0_5e7a1f479224);
    /// `DriverProperty`
    const XET_ENCODER_VIDEO_FORMAT: u32 = 400;
    const GET_HDMI_HDR_PACKET_00_15: u32 = 720;
    const GET_HDMI_HDR_PACKET_16_31: u32 = 721;
    const XET_HDMI_HDR_TO_SDR: u32 = 722;
    /// `KSPROPSETID_AVER_HDR_PROPERTY`
    const KSPROPSETID_AVER_HDR: GUID = GUID::from_u128(0x8a80d56f_fac5_4692_a416_cf20d4a18f47);
    /// `GUID_GC553` (unité d'extension de l'AVerMedia GC553).
    const GUID_GC553: GUID = GUID::from_u128(0xc835261b_ff1c_4c9a_b2f7_93c91fcfbe77);

    /// Écrit un `uint32_t` sans données d'instance.
    fn set_u32(set: &IKsPropertySet, guid: &GUID, id: u32, value: u32) -> bool {
        // SAFETY: valeur locale de 4 octets, pas de données d'instance.
        unsafe { set.Set(guid, id, std::ptr::null(), 0, (&raw const value).cast(), 4) }.is_ok()
    }

    /// `IsVendorVideoHDR` : paquet HDR du 4K60 S+ ; faux si la lecture
    /// échoue ou si le paquet est rejeté.
    pub(crate) fn is_vendor_video_hdr(set: &IKsPropertySet) -> bool {
        let mut buf = [0u8; super::HDMI_PACKET_SIZE];
        let mut ret = 0u32;
        for (id, at) in [(GET_HDMI_HDR_PACKET_00_15, 0), (GET_HDMI_HDR_PACKET_16_31, 16)] {
            // SAFETY: 16 octets écrits dans le tampon local.
            let ok = unsafe {
                set.Get(&ELGATO_GC4K60_S_PLUS, id, std::ptr::null(), 0, buf[at..].as_mut_ptr().cast(), 16, &mut ret)
            }
            .is_ok();
            if !ok {
                return false;
            }
        }
        super::infoframe_hdr(&buf).unwrap_or(false)
    }

    /// `SetVendorVideoFormat` : encodeur HEVC pour un signal HDR, AVC sinon
    /// (4K60 S+).
    pub(crate) fn set_vendor_video_format(set: &IKsPropertySet, hevc: bool) {
        if set_u32(set, &ELGATO_GC4K60_S_PLUS, XET_ENCODER_VIDEO_FORMAT, u32::from(hevc)) {
            log::info!("Elgato GC4K60SPlus encoder type={}", if hevc { "HEVC" } else { "AVC" });
        }
    }

    /// `SetTonemapperAvermedia` : `KSPROPERTY_AVER_HW_HDR2SDR`, la propriété
    /// (24 octets) puis `Enable`, l'instance pointant sur `Enable`.
    fn tonemapper_avermedia(set: &IKsPropertySet, enable: bool) {
        let mut data = [0u8; 28];
        data[24..28].copy_from_slice(&u32::from(enable).to_le_bytes());
        // SAFETY: instance et données dans le même tampon, comme l'original.
        let ok = unsafe {
            set.Set(
                &KSPROPSETID_AVER_HDR,
                2,
                data[24..].as_ptr() as *const c_void,
                4,
                data.as_ptr() as *const c_void,
                28,
            )
        }
        .is_ok();
        if ok {
            log::info!("AVerMedia tonemapper enable={}", u32::from(enable));
        }
    }

    /// `FindExtensionUnitNodeID` : le dernier nœud propre au fabricant.
    fn extension_unit_node(filter: &IBaseFilter) -> Option<u32> {
        let topology: IKsTopologyInfo = filter.cast().ok()?;
        // SAFETY: lectures de la topologie du filtre.
        let n = unsafe { topology.NumNodes() }.ok()?;
        let mut node_type = GUID::zeroed();
        let mut found = None;
        for i in 0..n {
            // Un échec garde le type précédent, comme l'original.
            // SAFETY: nœud existant.
            if let Ok(t) = unsafe { topology.get_NodeType(i) } {
                node_type = t;
            }
            if node_type == KSNODETYPE_DEV_SPECIFIC {
                found = Some(i);
            }
        }
        found
    }

    /// `SetTonemapperAvermedia2` : 20 octets de l'unité d'extension (id 11)
    /// relus, octet 15 à 2 et octet 17 au choix, réécrits.
    fn tonemapper_avermedia2(filter: &IBaseFilter, enable: bool) -> bool {
        let Ok(control) = filter.cast::<IKsControl>() else { return false };
        let Some(node) = extension_unit_node(filter) else { return false };
        let mut prop = KSP_NODE {
            Property: KSIDENTIFIER {
                Anonymous: KSIDENTIFIER_0 {
                    Anonymous: KSIDENTIFIER_0_0 {
                        Set: GUID_GC553,
                        Id: 11,
                        Flags: KSPROPERTY_TYPE_GET | KSPROPERTY_TYPE_TOPOLOGY,
                    },
                },
            },
            NodeId: node,
            Reserved: 0,
        };
        let mut data = [0u8; 20];
        let mut returned = 0u32;
        let len = size_of::<KSP_NODE>() as u32;
        // SAFETY: propriété de nœud et tampon local de 20 octets.
        let ok = unsafe { control.KsProperty(&prop.Property, len, data.as_mut_ptr().cast(), 20, &mut returned) };
        if ok.is_err() || returned < 18 {
            return false;
        }
        data[15] = 0x02;
        data[17] = u8::from(enable);
        prop.Property.Anonymous.Anonymous.Flags = KSPROPERTY_TYPE_SET | KSPROPERTY_TYPE_TOPOLOGY;
        // SAFETY: mêmes tampons, en écriture.
        let ok = unsafe { control.KsProperty(&prop.Property, len, data.as_mut_ptr().cast(), 20, &mut returned) };
        if ok.is_ok() {
            log::info!("AVerMedia GC553 tonemapper enable={}", i32::from(enable));
        }
        ok.is_ok()
    }

    /// `SetTonemapperElgato` : propriété du 4K60 Pro MK.2, sinon la
    /// commande HID de chaque HD60 présent.
    fn tonemapper_elgato(set: &IKsPropertySet, enable: bool) {
        if set_u32(set, &ELGATO_GC4K60_PRO_MK2, XET_HDMI_HDR_TO_SDR, u32::from(enable)) {
            log::info!("Elgato GC4K60ProMK2 tonemapper enable={}", i32::from(enable));
            return;
        }
        for (vendor, product) in super::ELGATO_UVC_DEVICES {
            if let Some(hid) = Hid::open(vendor, product) {
                // `ElgatoUVCDevice::SetHDRTonemappingEnabled`
                let (m, id) = super::i2c_write(
                    super::is_new_device_type(product),
                    super::I2C_MCU,
                    super::MCU_HDR_TONEMAPPING,
                    &[u8::from(enable)],
                );
                let _ = hid.write(&m, id);
                log::info!("Elgato UVC device (PID = 0x{product:04X}) tonemapper enable={}", i32::from(enable));
            }
        }
    }

    /// `SetVendorTonemapperUsage`
    pub(crate) fn set_vendor_tonemapper_usage(filter: &IBaseFilter, enable: bool) {
        if let Ok(set) = filter.cast::<IKsPropertySet>() {
            tonemapper_avermedia(&set, enable);
            tonemapper_avermedia2(filter, enable);
            tonemapper_elgato(&set, enable);
        }
    }

    /// `EGAVHID` : l'interface HID d'un appareil ouverte.
    struct Hid {
        handle: windows_sys::Win32::Foundation::HANDLE,
        output_len: usize,
    }

    impl Hid {
        /// `InitHIDInterface` : la première interface HID de ce fabricant
        /// et de ce produit, avec la taille de ses rapports de sortie.
        fn open(vendor: u16, product: u16) -> Option<Self> {
            use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
                DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
                SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
                SetupDiGetDeviceInterfaceDetailW,
            };
            use windows_sys::Win32::Devices::HumanInterfaceDevice::{
                HIDD_ATTRIBUTES, HIDP_CAPS, HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid,
                HidD_GetPreparsedData, HidP_GetCaps,
            };
            use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
            use windows_sys::Win32::Storage::FileSystem::{
                CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
            };
            // SAFETY: liste des interfaces HID créée et détruite ici ;
            // tampons locaux ; chaque poignée ouverte est gardée ou fermée.
            unsafe {
                let mut guid = std::mem::zeroed();
                HidD_GetHidGuid(&mut guid);
                let list = SetupDiGetClassDevsW(
                    &guid,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
                );
                if list == 0 || list == -1 {
                    return None;
                }
                let mut found = None;
                for index in 0.. {
                    let mut did: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
                    did.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
                    if SetupDiEnumDeviceInterfaces(list, std::ptr::null(), &guid, index, &mut did) == 0 {
                        break;
                    }
                    let mut size = 0u32;
                    SetupDiGetDeviceInterfaceDetailW(
                        list,
                        &did,
                        std::ptr::null_mut(),
                        0,
                        &mut size,
                        std::ptr::null_mut(),
                    );
                    let mut buf = vec![0u32; (size as usize).div_ceil(4).max(2)];
                    let detail = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
                    (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                    // Un chemin illisible arrête la recherche, comme l'original.
                    if SetupDiGetDeviceInterfaceDetailW(list, &did, detail, size, &mut size, std::ptr::null_mut()) == 0
                    {
                        break;
                    }
                    let path = (&raw const (*detail).DevicePath).cast::<u16>();
                    let h = CreateFileW(
                        path,
                        GENERIC_READ | GENERIC_WRITE,
                        FILE_SHARE_READ | FILE_SHARE_WRITE,
                        std::ptr::null(),
                        OPEN_EXISTING,
                        0,
                        std::ptr::null_mut(),
                    );
                    if h == INVALID_HANDLE_VALUE {
                        continue;
                    }
                    let mut attr: HIDD_ATTRIBUTES = std::mem::zeroed();
                    attr.Size = size_of::<HIDD_ATTRIBUTES>() as u32;
                    if HidD_GetAttributes(h, &mut attr) && attr.VendorID == vendor && attr.ProductID == product {
                        let mut p = 0;
                        let mut caps: HIDP_CAPS = std::mem::zeroed();
                        if HidD_GetPreparsedData(h, &mut p) {
                            HidP_GetCaps(p, &mut caps);
                            HidD_FreePreparsedData(p);
                        }
                        found = Some(Self { handle: h, output_len: usize::from(caps.OutputReportByteLength) });
                        break;
                    }
                    CloseHandle(h);
                }
                SetupDiDestroyDeviceInfoList(list);
                found
            }
        }

        /// `WriteHID` (`HidD_SetOutputReport`).
        fn write(&self, message: &[u8], report_id: u8) -> bool {
            use windows_sys::Win32::Devices::HumanInterfaceDevice::HidD_SetOutputReport;
            let Some(r) = super::output_report(message, report_id, self.output_len) else { return false };
            // SAFETY: rapport local de la taille attendue par l'appareil.
            unsafe { HidD_SetOutputReport(self.handle, r.as_ptr().cast(), r.len() as u32) }
        }
    }

    impl Drop for Hid {
        fn drop(&mut self) {
            // SAFETY: poignée ouverte par `open`, fermée une fois.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Paquet DR (type 7, version 1, 26 octets) avec sa somme.
    fn dr(eotf: u8) -> [u8; HDMI_PACKET_SIZE] {
        let mut b = [0u8; HDMI_PACKET_SIZE];
        b[0] = 0x87;
        b[1] = 1;
        b[2] = 26;
        b[4] = eotf;
        b[6] = 0x34;
        let sum = b.iter().fold(0u8, |a, v| a.wrapping_add(*v));
        b[3] = 0u8.wrapping_sub(sum);
        b
    }

    /// `IsVideoHDR` : EOTF PQ (2) ou HLG (3) en HDR, gamma SDR (0) non ;
    /// paquet vide en SDR ; somme fausse ou autre type rejetés.
    #[test]
    fn signal_hdr_de_l_infoframe() {
        assert_eq!(infoframe_hdr(&dr(2)), Some(true));
        assert_eq!(infoframe_hdr(&dr(3)), Some(true));
        assert_eq!(infoframe_hdr(&dr(0)), Some(false));
        assert_eq!(infoframe_hdr(&[0; HDMI_PACKET_SIZE]), Some(false));
        let mut bad = dr(2);
        bad[3] ^= 1;
        assert_eq!(infoframe_hdr(&bad), None);
        // InfoFrame AVI (type 2) bien formée : rejetée.
        let mut avi = [0u8; HDMI_PACKET_SIZE];
        avi[0] = 0x82;
        avi[2] = 13;
        avi[3] = 0u8.wrapping_sub(0x82 + 13);
        assert_eq!(infoframe_hdr(&avi), None);
        // Seuls les 3 bits bas de l'EOTF comptent.
        assert_eq!(infoframe_hdr(&dr(0xF8)), Some(false));
    }

    /// `WriteI2cData` et `WriteHID` du mappage tonal des HD60.
    #[test]
    fn commandes_hid_elgato() {
        assert!(!is_new_device_type(0x006A) && is_new_device_type(0x0082) && is_new_device_type(0x008A));
        let (m, id) = i2c_write(true, I2C_MCU, MCU_HDR_TONEMAPPING, &[1]);
        assert_eq!((m.as_slice(), id), (&[6, 6, 0x55, 2, 0x0A, 1][..], 6));
        let (m, id) = i2c_write(false, I2C_MCU, MCU_HDR_TONEMAPPING, &[0]);
        assert_eq!((m.as_slice(), id), (&[0x55, 0x0A, 1, 0][..], 11));
        assert_eq!(output_report(&m, id, 8), Some(vec![11, 0x55, 0x0A, 1, 0, 0, 0, 0]));
        assert_eq!(output_report(&m, id, 5), Some(vec![11, 0x55, 0x0A, 1, 0]));
        assert_eq!(output_report(&m, id, 4), None);
        assert_eq!(output_report(&[], 1, 0), None);
    }
}
