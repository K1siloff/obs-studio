//! Cartes graphiques de l'ordinateur (`system_gpu_data` de
//! `system-info-windows.cpp`).

/// Une carte graphique.
#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    pub model: String,
    pub vendor_id: u32,
    pub device_id: u32,
    /// Mémoire vidéo propre, en octets.
    pub dedicated: u64,
    /// Mémoire partagée avec le système, en octets.
    pub shared: u64,
    /// Version du pilote.
    pub driver: Option<String>,
}

/// Cartes vues par DXGI, sans le rendu logiciel de Microsoft.
#[cfg(windows)]
pub fn list() -> Vec<Gpu> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1};
    use windows_core::Interface;
    let mut out = Vec::new();
    // SAFETY : énumération COM ordinaire, sorties locales.
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            let Ok(d) = a.GetDesc() else { continue };
            if d.VendorId == 0x1414 && d.DeviceId == 0x8c {
                continue;
            }
            let end = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
            let driver = a
                .CheckInterfaceSupport(&IDXGIDevice::IID)
                .ok()
                .map(|v| format!("{}.{}.{}.{}", v >> 48 & 0xFFFF, v >> 32 & 0xFFFF, v >> 16 & 0xFFFF, v & 0xFFFF));
            out.push(Gpu {
                model: String::from_utf16_lossy(&d.Description[..end]),
                vendor_id: d.VendorId,
                device_id: d.DeviceId,
                dedicated: d.DedicatedVideoMemory as u64,
                shared: d.SharedSystemMemory as u64,
                driver,
            });
        }
    }
    out
}

#[cfg(not(windows))]
pub fn list() -> Vec<Gpu> {
    Vec::new()
}
