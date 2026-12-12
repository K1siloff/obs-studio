//! Sorties sans relecture (Windows, DX12) : la conversion NV12 est rendue
//! dans une texture partagée avec un périphérique Direct3D 11 de la même
//! carte, que l'encodeur matériel lit sur place, comme OBS
//! (`obs_encoder_initialize` avec `OBS_ENCODER_CAP_PASS_TEXTURE`,
//! `gs_texture_get_shared_handle`, `nvenc_encode_tex`). Le GPU attend le GPU :
//! une barrière partagée dit à Direct3D 11 que l'image est prête, une autre
//! dit à Direct3D 12 que la copie de l'encodeur est faite avant de réécrire
//! la texture.

#![allow(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, HMODULE};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device, ID3D11Device5,
    ID3D11DeviceContext4, ID3D11Fence, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FENCE_FLAG_SHARED, ID3D12CommandQueue, ID3D12Device, ID3D12Fence, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter, IDXGIFactory4,
    IDXGIResource1,
};
use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW};
use windows::core::{Interface, PCWSTR, w};

type Dx12 = wgpu::hal::api::Dx12;

/// Textures en vol au plus, par taille : au-delà, l'image passe par la
/// relecture (l'encodeur ne suit pas).
const SLOTS: usize = 6;

/// Poignée partagée, fermée une fois ouverte de l'autre côté.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY : poignée NT rendue par `CreateSharedHandle`, à nous.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Barrière Direct3D 12 ouverte par Direct3D 11.
fn shared_fence(d12: &ID3D12Device, d11: &ID3D11Device5) -> Result<(ID3D12Fence, ID3D11Fence), String> {
    // SAFETY : appels COM sur des périphériques vivants ; la poignée est
    // fermée après ouverture.
    unsafe {
        let f12: ID3D12Fence = d12.CreateFence(0, D3D12_FENCE_FLAG_SHARED).map_err(|e| format!("CreateFence : {e}"))?;
        let h = Handle(
            d12.CreateSharedHandle(&f12, None, GENERIC_ALL.0, PCWSTR::null())
                .map_err(|e| format!("CreateSharedHandle (barrière) : {e}"))?,
        );
        let mut f11: Option<ID3D11Fence> = None;
        d11.OpenSharedFence(h.0, &mut f11).map_err(|e| format!("OpenSharedFence : {e}"))?;
        Ok((f12, f11.ok_or("OpenSharedFence vide")?))
    }
}

/// Le périphérique Direct3D 12 de wgpu.
fn d3d12(device: &wgpu::Device) -> Option<ID3D12Device> {
    // SAFETY : lecture du périphérique natif, gardé par wgpu.
    let hal = unsafe { device.as_hal::<Dx12>() }?;
    Some(hal.raw_device().clone())
}

/// La file Direct3D 12 où wgpu soumet son travail.
fn d3d12_queue(queue: &wgpu::Queue) -> Option<ID3D12CommandQueue> {
    // SAFETY : lecture de la file native, gardée par wgpu.
    let hal = unsafe { queue.as_hal::<Dx12>() }?;
    Some(hal.as_raw().clone())
}

/// Texture NV12 partagée et ses vues de plans.
struct Slot {
    size: (u32, u32),
    tex11: ID3D11Texture2D,
    tex: wgpu::Texture,
    y: wgpu::TextureView,
    uv: wgpu::TextureView,
    busy: Arc<AtomicBool>,
    /// Valeur de `done` atteinte quand la dernière copie de l'encodeur est
    /// faite.
    done_at: Arc<AtomicU64>,
}

/// Le périphérique Direct3D 11 partagé avec l'encodeur, et les textures.
pub(crate) struct Share {
    pub(crate) device: ID3D11Device,
    queue12: ID3D12CommandQueue,
    d12: ID3D12Device,
    ready12: ID3D12Fence,
    ready11: ID3D11Fence,
    ready: u64,
    done12: ID3D12Fence,
    done11: ID3D11Fence,
    done: Arc<AtomicU64>,
    slots: Vec<Slot>,
}

/// Image NV12 rendue dans une texture partagée, à copier par l'encodeur
/// sur le périphérique [`Share`] après avoir attendu `fence` = `value`.
pub struct SharedFrame {
    pub texture: ID3D11Texture2D,
    pub fence: ID3D11Fence,
    pub value: u64,
    pub width: u32,
    pub height: u32,
    done11: ID3D11Fence,
    done: Arc<AtomicU64>,
    done_at: Arc<AtomicU64>,
    busy: Arc<AtomicBool>,
}

impl SharedFrame {
    /// À appeler sous le verrou du périphérique (`ID3D11Multithread`), la
    /// copie de la texture tout juste mise dans `ctx` : la texture pourra
    /// être réécrite une fois cette copie faite par le GPU.
    pub fn copied(&self, ctx: &ID3D11DeviceContext4) {
        let v = self.done.fetch_add(1, Ordering::AcqRel) + 1;
        // SAFETY : barrière partagée vivante ; valeurs croissantes sous le
        // verrou du périphérique.
        unsafe {
            let _ = ctx.Signal(&self.done11, v);
        }
        self.done_at.fetch_max(v, Ordering::AcqRel);
    }
}

impl Drop for SharedFrame {
    fn drop(&mut self) {
        self.busy.store(false, Ordering::Release);
    }
}

impl Share {
    /// Un périphérique Direct3D 11 sur la carte de wgpu (par son LUID),
    /// protégé pour plusieurs fils, et les deux barrières partagées ; rien
    /// hors de DX12.
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self, String> {
        let d12 = d3d12(device).ok_or("rendu hors de DX12")?;
        let queue12 = d3d12_queue(queue).ok_or("file DX12")?;
        // SAFETY : appels COM ; la carte est celle du périphérique de wgpu.
        unsafe {
            // wgpu charge `d3d12.dll` et la décharge avec son instance : nos
            // objets Direct3D 12 (et ceux que tiennent encore les encodeurs)
            // seraient relâchés dans du code déchargé. Elle reste chargée.
            let mut pinned = HMODULE::default();
            GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, w!("d3d12.dll"), &mut pinned)
                .map_err(|e| format!("d3d12.dll : {e}"))?;
            let luid = d12.GetAdapterLuid();
            let factory: IDXGIFactory4 = CreateDXGIFactory1().map_err(|e| format!("DXGI : {e}"))?;
            let adapter: IDXGIAdapter = factory.EnumAdapterByLuid(luid).map_err(|e| format!("carte : {e}"))?;
            let mut dev: Option<ID3D11Device> = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                None,
            )
            .map_err(|e| format!("D3D11CreateDevice : {e}"))?;
            let dev = dev.ok_or("D3D11CreateDevice vide")?;
            let _ = dev
                .cast::<ID3D11Multithread>()
                .map_err(|e| format!("ID3D11Multithread : {e}"))?
                .SetMultithreadProtected(true);
            let d11: ID3D11Device5 = dev.cast().map_err(|e| format!("ID3D11Device5 : {e}"))?;
            let (ready12, ready11) = shared_fence(&d12, &d11)?;
            let (done12, done11) = shared_fence(&d12, &d11)?;
            Ok(Self {
                device: dev,
                queue12,
                d12,
                ready12,
                ready11,
                ready: 0,
                done12,
                done11,
                done: Arc::new(AtomicU64::new(0)),
                slots: Vec::new(),
            })
        }
    }

    fn slot(&self, device: &wgpu::Device, (w, h): (u32, u32)) -> Option<Slot> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0) as u32,
        };
        // SAFETY : texture créée par Direct3D 11, ouverte par Direct3D 12 sur
        // la même carte, puis confiée à wgpu avec sa description exacte.
        unsafe {
            let mut tex11: Option<ID3D11Texture2D> = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut tex11)).ok()?;
            let tex11 = tex11?;
            let shared = Handle(
                tex11
                    .cast::<IDXGIResource1>()
                    .ok()?
                    .CreateSharedHandle(
                        None,
                        DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
                        PCWSTR::null(),
                    )
                    .ok()?,
            );
            let mut res: Option<ID3D12Resource> = None;
            self.d12.OpenSharedHandle(shared.0, &mut res).ok()?;
            drop(shared);
            let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
            let hal = wgpu::hal::dx12::Device::texture_from_raw(
                res?,
                wgpu::TextureFormat::NV12,
                wgpu::TextureDimension::D2,
                size,
                1,
                1,
            );
            let tex = device.create_texture_from_hal::<Dx12>(
                hal,
                &wgpu::TextureDescriptor {
                    label: Some("obs-video NV12 partagée"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::NV12,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                },
                wgpu::TextureUses::UNINITIALIZED,
            );
            let view = |format, aspect| {
                tex.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("obs-video plan partagé"),
                    format: Some(format),
                    aspect,
                    ..Default::default()
                })
            };
            let y = view(wgpu::TextureFormat::R8Unorm, wgpu::TextureAspect::Plane0);
            let uv = view(wgpu::TextureFormat::Rg8Unorm, wgpu::TextureAspect::Plane1);
            Some(Slot {
                size: (w, h),
                tex11,
                tex,
                y,
                uv,
                busy: Arc::new(AtomicBool::new(false)),
                done_at: Arc::new(AtomicU64::new(0)),
            })
        }
    }

    /// Rend `src` en NV12 dans une texture libre de sa taille (créée au
    /// besoin, [`SLOTS`] au plus) ; aucune si toutes sont chez l'encodeur.
    pub(crate) fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        conv: &mut crate::nv12::Converter,
        src: &crate::Texture,
        rows: &[[f32; 4]; 3],
    ) -> Option<SharedFrame> {
        let size = (src.width, src.height);
        self.slots.retain(|s| s.size == size || s.busy.load(Ordering::Acquire));
        let free = self.slots.iter().position(|s| s.size == size && !s.busy.load(Ordering::Acquire));
        let i = match free {
            Some(i) => i,
            None if self.slots.iter().filter(|s| s.size == size).count() < SLOTS => {
                let s = self.slot(device, size)?;
                self.slots.push(s);
                self.slots.len() - 1
            }
            None => return None,
        };
        let slot = &self.slots[i];
        slot.busy.store(true, Ordering::Release);
        // La dernière copie de cette texture par l'encodeur est faite avant
        // de la réécrire (attente sur le GPU, dans la file de wgpu).
        let after = slot.done_at.load(Ordering::Acquire);
        if after > 0 {
            // SAFETY : file et barrière vivantes.
            unsafe {
                let _ = self.queue12.Wait(&self.done12, after);
            }
        }
        let mut enc =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("obs-video NV12 partagée") });
        conv.passes(device, queue, src, rows, (&slot.y, &slot.uv), &mut enc);
        // État COMMON (`PRESENT`) avant que Direct3D 11 ne la lise.
        enc.transition_resources(
            std::iter::empty(),
            std::iter::once(wgpu::TextureTransition {
                texture: &slot.tex,
                selector: None,
                state: wgpu::TextureUses::PRESENT,
            }),
        );
        queue.submit([enc.finish()]);
        self.ready += 1;
        // SAFETY : signalée après le travail tout juste soumis, même file.
        unsafe {
            self.queue12.Signal(&self.ready12, self.ready).ok()?;
        }
        Some(SharedFrame {
            texture: slot.tex11.clone(),
            fence: self.ready11.clone(),
            value: self.ready,
            width: size.0,
            height: size.1,
            done11: self.done11.clone(),
            done: self.done.clone(),
            done_at: slot.done_at.clone(),
            busy: slot.busy.clone(),
        })
    }
}
