//! The game draws all local views to one swap chain. Our own reads use the
//! game's frame callback. Halo 2 co-op also starts a separate movie renderer.
use crate::{MENU_PRESSED, SHUTDOWN, game, now_ms, options::Settings};
use halo_wire::key::*;
use std::{
    ffi::c_void,
    fs::File,
    io::{self, BufWriter, Write},
    sync::{Mutex, atomic::Ordering::Release},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Gdi::UpdateWindow,
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::Sleep},
        UI::WindowsAndMessaging::*,
    },
    core::{Interface, Result as WinResult, w},
};

unsafe extern "system" fn messages(w: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    match msg {
        WM_CLOSE => SHUTDOWN.store(true, Release),
        WM_KEYDOWN if a.0 == 27 && b.0 & (1 << 30) == 0 => MENU_PRESSED.store(true, Release),
        WM_ERASEBKGND => return LRESULT(1),
        WM_SETCURSOR if b.0 & 65535 == HTCLIENT as isize => {
            unsafe {
                SetCursor(None);
            }
            return LRESULT(1);
        }
        _ => return unsafe { DefWindowProcW(w, msg, a, b) },
    }
    LRESULT(0)
}
pub fn pump() {
    let mut event = MSG::default();
    unsafe {
        while PeekMessageW(&mut event, None, 0, 0, PM_REMOVE).as_bool() {
            if event.message == WM_QUIT {
                SHUTDOWN.store(true, Release)
            }
            let _ = TranslateMessage(&event);
            DispatchMessageW(&event);
        }
    }
}
pub struct Display {
    pub dev: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub chain: IDXGISwapChain,
    window: usize,
    measurements: Mutex<Readback>,
}
// SAFETY: the device supports concurrent creation. We only touch the live
// context in engine callbacks, with additional driver serialization during
// Halo 2 co-op. Only the UI thread pumps the window. These objects live until
// all game threads have finished.
unsafe impl Send for Display {}
unsafe impl Sync for Display {}

impl Display {
    pub fn new(s: &Settings) -> WinResult<Self> {
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let _ = SetProcessDPIAware();
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(messages),
                lpszClassName: w!("HaloCouchGame"),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                fail!(20, "Cannot register the Halo window")
            }
            let style = if s.fullscreen {
                WS_POPUP
            } else {
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX
            };
            let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: if s.fullscreen { sw } else { s.width as i32 },
                bottom: if s.fullscreen { sh } else { s.height as i32 },
            };
            AdjustWindowRect(&mut rect, style, false)?;
            let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
            let window = CreateWindowExW(
                if s.background {
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
                } else {
                    WS_EX_APPWINDOW
                },
                class.lpszClassName,
                w!("Halo Couch"),
                style,
                (sw - width) / 2,
                (sh - height) / 2,
                width,
                height,
                None,
                None,
                Some(instance),
                None,
            )?;
            if !s.background {
                let _ = ShowWindow(window, SW_SHOW);
                let _ = SetForegroundWindow(window);
                let _ = UpdateWindow(window);
            }
            pump();
            let desc = DXGI_SWAP_CHAIN_DESC {
                BufferDesc: DXGI_MODE_DESC {
                    Width: s.width,
                    Height: s.height,
                    RefreshRate: DXGI_RATIONAL {
                        Numerator: s.hz,
                        Denominator: 1,
                    },
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    ..Default::default()
                },
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT
                    | DXGI_USAGE_SHADER_INPUT
                    | DXGI_USAGE_UNORDERED_ACCESS,
                BufferCount: 2,
                OutputWindow: window,
                Windowed: true.into(),
                SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
                Flags: 0,
            };
            let (mut dev, mut ctx, mut chain, mut level) =
                (None, None, None, D3D_FEATURE_LEVEL::default());
            D3D11CreateDeviceAndSwapChain(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&desc),
                Some(&mut chain),
                Some(&mut dev),
                Some(&mut level),
                Some(&mut ctx),
            )?;
            let dev = dev.expect("Direct3D device");
            let ctx = ctx.expect("Immediate display context");
            if s.title == "halo2" && s.mode == 1 {
                // The movie player and level loader can overlap before the
                // first frame. Enable protection before starting either one.
                // Direct3D returns the OLD value, so read back the new one.
                let shared = ctx.cast::<ID3D11Multithread>()?;
                let _ = shared.SetMultithreadProtected(true);
                if !shared.GetMultithreadProtected().as_bool() {
                    fail!(
                        22,
                        "Halo 2 movie and game renderer could not share the display"
                    )
                }
                note!("Halo 2 co-op display synchronized");
            }
            let adapter = dev.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?;
            let name = String::from_utf16_lossy(
                adapter
                    .Description
                    .split(|&n| n == 0)
                    .next()
                    .unwrap_or_default(),
            );
            note!(
                "Renderer {name}, feature {:x}, render {}x{}, display {sw}x{sh}, background={}",
                level.0,
                s.width,
                s.height,
                s.background as u8
            );
            Ok(Self {
                dev,
                ctx,
                chain: chain.unwrap(),
                window: window.0 as usize,
                measurements: Mutex::default(),
            })
        }
    }
    fn window(&self) -> HWND {
        HWND(self.window as _)
    }
    pub fn focus(&self) -> bool {
        unsafe { GetForegroundWindow() == self.window() }
    }
    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.window(), SW_HIDE);
        }
    }
    pub fn limit(&self, s: &Settings) {
        unsafe {
            let Ok(dx) = self.dev.cast::<IDXGIDevice1>() else {
                note!("Queue limit unavailable");
                return;
            };
            let before = dx.GetMaximumFrameLatency().unwrap_or_default();
            if s.queue != 0 && dx.SetMaximumFrameLatency(s.queue).is_err() {
                note!("Queue limit unchanged");
            }
            let after = dx.GetMaximumFrameLatency().unwrap_or_default();
            note!("Graphics frame queue {before} -> {after}");
            if s.response {
                game().status(OBS_QUEUE, after)
            }
        }
    }
    pub fn drain(&self) -> bool {
        unsafe {
            let desc = D3D11_QUERY_DESC {
                Query: D3D11_QUERY_EVENT,
                MiscFlags: 0,
            };
            let mut query = None;
            if self.dev.CreateQuery(&desc, Some(&mut query)).is_err() {
                self.ctx.Flush();
                return false;
            }
            let Some(query) = query else { return false };
            self.ctx.End(&query);
            self.ctx.Flush();
            let end = now_ms() + 420.0;
            loop {
                let mut ready = 0u32;
                if self
                    .ctx
                    .GetData(
                        &query,
                        Some((&raw mut ready).cast()),
                        4,
                        D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
                    )
                    .is_err()
                {
                    return false;
                }
                if ready != 0 {
                    return true;
                }
                if now_ms() >= end {
                    return false;
                }
                Sleep(1);
            }
        }
    }
    pub fn back(&self, swap: *mut c_void) -> WinResult<(ID3D11Texture2D, D3D11_TEXTURE2D_DESC)> {
        unsafe {
            // Borrowed swap chain lives for the complete frame callback.
            let chain = IDXGISwapChain::from_raw_borrowed(&swap).unwrap_or(&self.chain);
            let texture = chain.GetBuffer::<ID3D11Texture2D>(0)?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            Ok((texture, desc))
        }
    }
    pub fn staging(&self, mut d: D3D11_TEXTURE2D_DESC) -> WinResult<ID3D11Texture2D> {
        d.Usage = D3D11_USAGE_STAGING;
        d.BindFlags = 0;
        d.MiscFlags = 0;
        d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut out = None;
        unsafe { self.dev.CreateTexture2D(&d, None, Some(&mut out))? };
        Ok(out.unwrap())
    }
    pub fn capture(&self, path: &str, swap: *mut c_void) -> bool {
        let Ok((back, d)) = self.back(swap) else {
            return false;
        };
        if !supported(&d) {
            note!("Capture unsupported format {}", d.Format.0);
            return false;
        }
        let Ok(cpu) = self.staging(d) else {
            return false;
        };
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.ctx.CopyResource(&cpu, &back);
            if self
                .ctx
                .Map(&cpu, 0, D3D11_MAP_READ, 0, Some(&mut map))
                .is_err()
            {
                return false;
            }
            let result = write_bmp(path, &d, &map);
            self.ctx.Unmap(&cpu, 0);
            result.is_ok()
        }
    }
    pub fn measure(&self, swap: *mut c_void, frame: u32) {
        let g = game();
        let Some(link) = &g.link else { return };
        for i in 0..g.s.seats {
            link.set(OBS_FRAME + i, link.get(OBS_READ + i))
        }
        if g.s.seats == 4 && link.get(OBS_CAPTURE) != 0 {
            let mut data = self.measurements.lock().unwrap();
            if !data.stopped
                && (data.records.len() >= 1000 || data.collect(self, swap, frame).is_err())
            {
                data.stopped = true;
            }
        }
    }
    pub fn finish(&self) {
        let mut data = self.measurements.lock().unwrap();
        data.stopped = true;
        if !data.records.is_empty() {
            if let Err(e) = data.save(&format!(r"C:\Couch\motion-{}.dat", game().s.token)) {
                note!("Cannot export measurements ({e})");
            }
            note!(
                "Readback samples {}, requested frames {}",
                data.records.len(),
                data.count
            );
        }
    }
}
fn rgba(d: &D3D11_TEXTURE2D_DESC) -> bool {
    matches!(
        d.Format,
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
    )
}
fn supported(d: &D3D11_TEXTURE2D_DESC) -> bool {
    (rgba(d)
        || matches!(
            d.Format,
            DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
        ))
        && d.SampleDesc.Count == 1
        && (1..=16384).contains(&d.Width)
        && (1..=16384).contains(&d.Height)
}
fn write_bmp(
    path: &str,
    d: &D3D11_TEXTURE2D_DESC,
    map: &D3D11_MAPPED_SUBRESOURCE,
) -> io::Result<()> {
    let mut out = BufWriter::new(File::create(path)?);
    let amount = d.Width * d.Height * 4;
    let mut header = [0u8; 54];
    header[..2].copy_from_slice(b"BM");
    for (at, value) in [
        (2, 54 + amount),
        (10, 54),
        (14, 40),
        (18, d.Width),
        (22, (-(d.Height as i32)) as u32),
        (26, 1 + 32 * 65536),
        (34, amount),
    ] {
        header[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    out.write_all(&header)?;
    let mut row = vec![0u8; d.Width as usize * 4];
    if map.pData.is_null() || (map.RowPitch as usize) < row.len() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    for y in 0..d.Height as usize {
        unsafe {
            map.pData
                .cast::<u8>()
                .add(y * map.RowPitch as usize)
                .copy_to_nonoverlapping(row.as_mut_ptr(), row.len());
        }
        for p in row.as_chunks_mut::<4>().0 {
            if rgba(d) {
                p.swap(0, 2);
            }
            p[3] = 255;
        }
        out.write_all(&row)?;
    }
    out.flush()
}

const COLUMNS: usize = 224;
const LINES: usize = 12;
const ROWS: usize = 48;
#[derive(Default)]
struct Surface {
    image: Option<ID3D11Texture2D>,
    frame: u32,
}
#[derive(Default)]
struct Readback {
    slots: [Surface; 6],
    records: Vec<(u32, Box<[u8]>)>,
    count: usize,
    stopped: bool,
}
impl Readback {
    // Queue tiny strips from each viewport. A busy GPU skips a sample
    // instead of blocking the game. Disabled for every normal session.
    fn collect(&mut self, display: &Display, swap: *mut c_void, frame: u32) -> WinResult<()> {
        let (back, d) = display.back(swap)?;
        if !supported(&d) || d.Width < 4 * COLUMNS as u32 || d.Height < 480 {
            self.stopped = true;
            return Ok(());
        }
        let slot = &mut self.slots[self.count % 6];
        self.count += 1;
        if let Some(image) = &slot.image {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                if let Err(e) = display.ctx.Map(
                    image,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut m),
                ) {
                    if e.code() == DXGI_ERROR_WAS_STILL_DRAWING {
                        return Ok(());
                    }
                    return Err(e);
                }
                if m.pData.is_null() || m.RowPitch < 4 * COLUMNS as u32 {
                    display.ctx.Unmap(image, 0);
                    self.stopped = true;
                    return Ok(());
                }
                let mut bytes = vec![0; COLUMNS * LINES * 4].into_boxed_slice();
                for i in 0..4 {
                    for y in 0..LINES {
                        let row = m
                            .pData
                            .cast::<u8>()
                            .add((i * ROWS + 4 * y) * m.RowPitch as usize);
                        let start = (i * LINES + y) * COLUMNS;
                        for (x, to) in bytes[start..start + COLUMNS].iter_mut().enumerate() {
                            *to = *row.add(4 * x + 1);
                        }
                    }
                }
                display.ctx.Unmap(image, 0);
                self.records.push((slot.frame, bytes));
            }
        } else {
            self.records.reserve(1000);
            slot.image = Some(display.staging(D3D11_TEXTURE2D_DESC {
                Width: COLUMNS as u32,
                Height: 4 * ROWS as u32,
                ..d
            })?);
        }
        slot.frame = frame;
        for i in 0..4u32 {
            let x = (i % 2) * (d.Width / 2) + d.Width * 21 / 100 - COLUMNS as u32 / 2;
            let y = (i / 2) * (d.Height / 2) + d.Height * 19 / 100 - ROWS as u32 / 2;
            let region = D3D11_BOX {
                left: x,
                top: y,
                front: 0,
                right: x + COLUMNS as u32,
                bottom: y + ROWS as u32,
                back: 1,
            };
            unsafe {
                display.ctx.CopySubresourceRegion(
                    slot.image.as_ref().unwrap(),
                    0,
                    0,
                    i * ROWS as u32,
                    0,
                    &back,
                    0,
                    Some(&region),
                );
            }
        }
        Ok(())
    }
    fn save(&self, path: &str) -> io::Result<()> {
        let mut out = BufWriter::new(File::create(path)?);
        for n in [
            0x314d4348,
            COLUMNS as u32,
            LINES as u32,
            4,
            self.records.len() as u32,
        ] {
            out.write_all(&n.to_le_bytes())?;
        }
        for (frame, pixels) in &self.records {
            out.write_all(&frame.to_le_bytes())?;
            out.write_all(pixels)?;
        }
        out.flush()
    }
}
