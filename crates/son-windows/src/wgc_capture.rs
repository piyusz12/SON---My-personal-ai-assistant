//! Windows Graphics Capture (WGC) + Direct3D 11 staging capture backend for SON V7.1.
//!
//! Uses `windows::Graphics::Capture` + `Direct3D11CaptureFramePool::CreateFreeThreaded`
//! with a hardware D3D11 device (BGRA support) and WARP fallback. Copies only a single
//! captured frame into a CPU-readable `D3D11_USAGE_STAGING` texture, encodes in-memory JPEG,
//! and strictly disposes the capture session, frame pool, and mapped surface via RAII.

use crate::input::{CaptureResult, InputError};
use image::codecs::jpeg::JpegEncoder;
use image::{ColorType, ImageEncoder};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::io::Cursor;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::core::Interface;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

/// Capture backend selected for a frame grab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureBackendKind {
    WindowsGraphicsCapture,
    GdiBitBlt,
}

impl CaptureBackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WindowsGraphicsCapture => "windows_graphics_capture",
            Self::GdiBitBlt => "gdi_bitblt",
        }
    }
}

/// Returns `true` if Windows Graphics Capture is supported on the current OS/session.
pub fn is_wgc_supported() -> bool {
    // Best-effort MTA init (harmless if thread is already STA or initialized).
    // SAFETY: Standard WinRT thread initialization; return error is ignored safely.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

fn create_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext, IDirect3DDevice), InputError> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;

    // SAFETY: Standard D3D11 device creation with out-pointers valid for the call.
    let hr = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    };
    if hr.is_err() {
        // Fallback to WARP software rasterizer if hardware D3D11 is unavailable.
        // SAFETY: Same contract as hardware D3D11CreateDevice above.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                Default::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(|e| InputError::CaptureFailed(format!("D3D11CreateDevice failed: {e}")))?;
        }
    }

    let dev = device.ok_or_else(|| InputError::CaptureFailed("D3D11 device was null".into()))?;
    let ctx = context.ok_or_else(|| InputError::CaptureFailed("D3D11 context was null".into()))?;
    let dxgi: IDXGIDevice = dev
        .cast()
        .map_err(|e| InputError::CaptureFailed(format!("IDXGIDevice cast failed: {e}")))?;
    // SAFETY: Creates WinRT Direct3D device wrapper from valid `IDXGIDevice`.
    let inspectable = unsafe {
        CreateDirect3D11DeviceFromDXGIDevice(&dxgi).map_err(|e| {
            InputError::CaptureFailed(format!("CreateDirect3D11DeviceFromDXGIDevice failed: {e}"))
        })?
    };
    let winrt_dev: IDirect3DDevice = inspectable
        .cast()
        .map_err(|e| InputError::CaptureFailed(format!("IDirect3DDevice cast failed: {e}")))?;
    Ok((dev, ctx, winrt_dev))
}

fn item_for_monitor(hmonitor: isize) -> Result<GraphicsCaptureItem, InputError> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(|e| InputError::CaptureFailed(format!("WGC interop factory failed: {e}")))?;
    // SAFETY: Caller supplies a valid `HMONITOR` handle from `EnumDisplayMonitors`.
    unsafe {
        interop
            .CreateForMonitor(HMONITOR(hmonitor as *mut c_void))
            .map_err(|e| InputError::CaptureFailed(format!("CreateForMonitor failed: {e}")))
    }
}

fn item_for_window(hwnd: isize) -> Result<GraphicsCaptureItem, InputError> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(|e| InputError::CaptureFailed(format!("WGC interop factory failed: {e}")))?;
    // SAFETY: Caller supplies a valid `HWND` handle.
    unsafe {
        interop
            .CreateForWindow(HWND(hwnd as *mut c_void))
            .map_err(|e| InputError::CaptureFailed(format!("CreateForWindow failed: {e}")))
    }
}

struct SessionCloseGuard {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
}

impl Drop for SessionCloseGuard {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn capture_item_jpeg(
    item: &GraphicsCaptureItem,
    quality: u8,
    timeout: Duration,
) -> Result<CaptureResult, InputError> {
    let (dev, ctx, winrt_dev) = create_d3d11_device()?;
    let size = item
        .Size()
        .map_err(|e| InputError::CaptureFailed(format!("WGC item.Size() failed: {e}")))?;
    if size.Width <= 0 || size.Height <= 0 {
        return Err(InputError::CaptureFailed("WGC target size is empty".into()));
    }

    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &winrt_dev,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        size,
    )
    .map_err(|e| InputError::CaptureFailed(format!("CreateFreeThreaded pool failed: {e}")))?;

    let session = pool
        .CreateCaptureSession(item)
        .map_err(|e| InputError::CaptureFailed(format!("CreateCaptureSession failed: {e}")))?;
    let _guard = SessionCloseGuard {
        session: session.clone(),
        pool: pool.clone(),
    };

    // Best-effort border suppression on Windows 11 builds (ignored if unavailable).
    let _ = session.SetIsBorderRequired(false);
    let _ = session.SetIsCursorCaptureEnabled(true);
    session
        .StartCapture()
        .map_err(|e| InputError::CaptureFailed(format!("StartCapture failed: {e}")))?;

    let deadline = Instant::now() + timeout;
    let frame = loop {
        if let Ok(f) = pool.TryGetNextFrame() {
            break f;
        }
        if Instant::now() >= deadline {
            return Err(InputError::CaptureFailed(
                "Timed out waiting for WGC frame".into(),
            ));
        }
        std::thread::sleep(Duration::from_millis(4));
    };

    let content_size = frame
        .ContentSize()
        .map_err(|e| InputError::CaptureFailed(format!("frame.ContentSize failed: {e}")))?;
    let surface = frame
        .Surface()
        .map_err(|e| InputError::CaptureFailed(format!("frame.Surface failed: {e}")))?;
    let access: IDirect3DDxgiInterfaceAccess = surface
        .cast()
        .map_err(|e| InputError::CaptureFailed(format!("DXGI surface access cast failed: {e}")))?;
    // SAFETY: Extracts the underlying `ID3D11Texture2D` owned by the live capture frame.
    let gpu_tex: ID3D11Texture2D = unsafe {
        access
            .GetInterface()
            .map_err(|e| InputError::CaptureFailed(format!("GetInterface texture failed: {e}")))?
    };

    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: Writes texture descriptor into valid stack struct.
    unsafe { gpu_tex.GetDesc(&mut desc) };
    let copy_w = (content_size.Width.max(1) as u32).min(desc.Width.max(1));
    let copy_h = (content_size.Height.max(1) as u32).min(desc.Height.max(1));

    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: desc.Width,
        Height: desc.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: desc.SampleDesc,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging: Option<ID3D11Texture2D> = None;
    // SAFETY: Valid descriptor and out-pointer on the same D3D11 device.
    unsafe {
        dev.CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .map_err(|e| InputError::CaptureFailed(format!("CreateTexture2D staging failed: {e}")))?;
    }
    let staging = staging
        .ok_or_else(|| InputError::CaptureFailed("Staging texture was null".into()))?;

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let mut rgb = vec![0u8; (copy_w as usize).saturating_mul(copy_h as usize).saturating_mul(3)];
    let mut non_zero = 0u8;
    // SAFETY: Copies GPU texture to CPU staging resource, maps read-only, copies row-by-row
    // respecting `RowPitch`, and always unmaps before returning.
    unsafe {
        ctx.CopyResource(&staging, &gpu_tex);
        ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| InputError::CaptureFailed(format!("Map staging texture failed: {e}")))?;
        let base_ptr = mapped.pData as *const u8;
        let pitch = mapped.RowPitch as usize;
        if !base_ptr.is_null() && pitch >= (copy_w as usize) * 4 {
            for y in 0..copy_h as usize {
                let row = std::slice::from_raw_parts(base_ptr.add(y * pitch), (copy_w as usize) * 4);
                let dst_row = &mut rgb[y * (copy_w as usize) * 3..(y + 1) * (copy_w as usize) * 3];
                for (src, dst) in row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst_row.as_chunks_mut::<3>().0.iter_mut())
                {
                    non_zero |= src[0] | src[1] | src[2];
                    *dst = [src[2], src[1], src[0]];
                }
            }
        }
        ctx.Unmap(&staging, 0);
    }
    let _ = frame.Close();

    if non_zero == 0 {
        return Err(InputError::CaptureFailed(
            "WGC returned an all-black frame (surface may be protected or occluded)".into(),
        ));
    }

    let mut jpeg = Vec::new();
    let encoder = JpegEncoder::new_with_quality(Cursor::new(&mut jpeg), quality.clamp(30, 95));
    encoder
        .write_image(&rgb, copy_w, copy_h, ColorType::Rgb8.into())
        .map_err(|e| InputError::CaptureFailed(e.to_string()))?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);

    Ok(CaptureResult {
        width: copy_w,
        height: copy_h,
        captured_at: now,
        jpeg_bytes: jpeg,
    })
}

/// Capture an attached monitor via Windows Graphics Capture (`HMONITOR`).
pub fn capture_wgc_monitor_jpeg(hmonitor: isize, quality: u8) -> Result<CaptureResult, InputError> {
    if !is_wgc_supported() {
        return Err(InputError::CaptureFailed(
            "Windows Graphics Capture is not supported in this session".into(),
        ));
    }
    let item = item_for_monitor(hmonitor)?;
    capture_item_jpeg(&item, quality, Duration::from_millis(450))
}

/// Capture a specific top-level window via Windows Graphics Capture (`HWND`).
pub fn capture_wgc_window_jpeg(hwnd: isize, quality: u8) -> Result<CaptureResult, InputError> {
    if !is_wgc_supported() {
        return Err(InputError::CaptureFailed(
            "Windows Graphics Capture is not supported in this session".into(),
        ));
    }
    let item = item_for_window(hwnd)?;
    capture_item_jpeg(&item, quality, Duration::from_millis(450))
}
