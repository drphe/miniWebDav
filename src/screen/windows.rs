mod audio;
mod composed;

use super::{Feed, Frame, packet};
use anyhow::{Result, ensure};
use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};
use std::{
    ffi::c_void,
    mem::size_of,
    ptr::{null, null_mut},
    slice,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT},
    Graphics::{
        Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Gdi::*,
    },
    Storage::Xps::PrintWindow,
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        Shell::ShellExecuteW,
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Monitor(usize),
    Window(usize, u32),
}

pub struct Choice {
    pub source: Source,
    pub name: String,
    pub primary: bool,
}

// Handles are passed as integers between threads and revalidated before every capture.
pub fn sources(windows: bool) -> Vec<Choice> {
    let mut result: Vec<Choice> = Vec::new();
    let data = (&mut result as *mut Vec<Choice>) as LPARAM;
    unsafe {
        if windows {
            EnumWindows(Some(list_window), data);
            result.sort_by_cached_key(|window| window.name.to_lowercase());
        } else {
            EnumDisplayMonitors(null_mut(), null(), Some(list_monitor), data);
            result.sort_by_key(|monitor| (!monitor.primary, monitor.name.clone()));
        }
    }
    result
}

fn monitor_info(monitor: HMONITOR) -> Option<MONITORINFOEXW> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    (unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) } != 0).then_some(info)
}

unsafe extern "system" fn list_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    param: LPARAM,
) -> i32 {
    if let Some(info) = monitor_info(monitor) {
        let rect = info.monitorInfo.rcMonitor;
        let mut device = DISPLAY_DEVICEW::default();
        device.cb = size_of::<DISPLAY_DEVICEW>() as u32;
        let description =
            if unsafe { EnumDisplayDevicesW(info.szDevice.as_ptr(), 0, &mut device, 0) } != 0 {
                read_wide(&device.DeviceString)
            } else {
                String::new()
            };
        let id = read_wide(&info.szDevice)
            .trim_start_matches(r"\\.\")
            .to_owned();
        let resolution = format!("{}×{}", rect.right - rect.left, rect.bottom - rect.top);
        let name = if description.is_empty() {
            format!("{id} · {resolution}")
        } else {
            format!("{id} · {description} · {resolution}")
        };
        unsafe { &mut *(param as *mut Vec<Choice>) }.push(Choice {
            source: Source::Monitor(monitor as usize),
            name,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    1
}

unsafe extern "system" fn list_window(window: HWND, param: LPARAM) -> i32 {
    let mut pid = 0;
    let mut cloaked = 0u32;
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            4,
        );
        if pid == std::process::id()
            || IsWindowVisible(window) == 0
            || cloaked != 0
            || GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOOLWINDOW as isize != 0
        {
            return 1;
        }
        let mut title = [0; 256];
        let length = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32);
        if length > 0 {
            (&mut *(param as *mut Vec<Choice>)).push(Choice {
                source: Source::Window(window as usize, pid),
                name: String::from_utf16_lossy(&title[..length as usize]),
                primary: false,
            });
        }
    }
    1
}

fn read_wide(value: &[u16]) -> String {
    let end = value
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(value.len());
    String::from_utf16_lossy(&value[..end])
}

pub fn open_display_settings() -> Result<()> {
    let settings: Vec<_> = "ms-settings:display".encode_utf16().chain([0]).collect();
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            null(),
            settings.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        result as isize > 32,
        "Could not open Windows display settings"
    );
    Ok(())
}

pub fn start(feed: Arc<Feed>, source: Source, sound: bool) -> Result<()> {
    let video = feed.clone();
    thread::Builder::new()
        .name("screen-capture".into())
        .spawn(move || {
            if let Err(error) = capture(&video, source) {
                *video.video_error.lock().unwrap() = Some(format!("{error:#}"));
                video.stop();
            }
        })?;
    if let Source::Monitor(monitor) = source {
        let cursor = feed.clone();
        thread::Builder::new()
            .name("screen-cursor".into())
            .spawn(move || track_cursor(&cursor, monitor))?;
    }
    if sound {
        let sound = feed.clone();
        if let Err(error) = thread::Builder::new()
            .name("screen-audio".into())
            .spawn(move || {
                if let Err(error) = audio::capture(&sound) {
                    *sound.audio_error.lock().unwrap() = Some(format!("{error:#}"));
                }
            })
        {
            *feed.audio_error.lock().unwrap() = Some(error.to_string());
        }
    }
    Ok(())
}

fn capture(feed: &Feed, source: Source) -> Result<()> {
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Source::Monitor(monitor) = source {
        // The compositor supplies the desktop without touching the live mouse cursor.
        // Older Windows builds and some graphics drivers need the GDI path.
        if composed::capture(feed, monitor).is_ok() {
            return Ok(());
        }
    }
    let mut buffers = Buffers::default();
    while !feed.stopped() {
        let frame_started = Instant::now();
        let updated = if let Some((size, rgb)) = buffers.capture(source)? {
            publish_frame(feed, size, rgb)?
        } else {
            if feed.video.borrow().is_some() {
                feed.video.send_replace(None);
            }
            false
        };
        let frame_period = if updated { 83 } else { 100 };
        thread::sleep(Duration::from_millis(frame_period).saturating_sub(frame_started.elapsed()));
    }
    Ok(())
}

fn publish_frame(feed: &Feed, size: [usize; 2], rgb: Vec<u8>) -> Result<bool> {
    if feed.stopped()
        || feed
            .video
            .borrow()
            .as_ref()
            .is_some_and(|previous| previous.size == size && previous.rgb == rgb)
    {
        return Ok(false);
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 68).encode(
        &rgb,
        size[0] as u32,
        size[1] as u32,
        ExtendedColorType::Rgb8,
    )?;
    if !feed.stopped() {
        feed.video.send_replace(Some(Arc::new(Frame {
            size,
            rgb,
            jpeg: packet(1, &jpeg),
        })));
    }
    Ok(true)
}

fn stream_size(width: i32, height: i32) -> Result<(i32, i32)> {
    ensure!(
        (1..=8192).contains(&width) && (1..=8192).contains(&height),
        "Unsupported capture size"
    );
    let scale = (1280.0 / f64::from(width))
        .min(800.0 / f64::from(height))
        .min(1.0);
    Ok((
        (f64::from(width) * scale).round().max(1.0) as i32,
        (f64::from(height) * scale).round().max(1.0) as i32,
    ))
}

#[derive(Default)]
struct Buffers {
    output: Option<Bitmap>,
    window: Option<Bitmap>,
}

impl Buffers {
    fn capture(&mut self, source: Source) -> Result<Option<([usize; 2], Vec<u8>)>> {
        let (rect, window) = match source {
            Source::Monitor(handle) => {
                let info = monitor_info(handle as HMONITOR)
                    .ok_or_else(|| anyhow::anyhow!("The display is no longer connected"))?;
                (info.monitorInfo.rcMonitor, None)
            }
            Source::Window(handle, expected_pid) => {
                let window = handle as HWND;
                let mut pid = 0;
                let mut rect = RECT::default();
                unsafe {
                    GetWindowThreadProcessId(window, &mut pid);
                    ensure!(
                        pid == expected_pid && GetWindowRect(window, &mut rect) != 0,
                        "The selected window was closed"
                    );
                    if IsIconic(window) != 0
                        || IsHungAppWindow(window) != 0
                        || IsWindowVisible(window) == 0
                    {
                        return Ok(None);
                    }
                }
                (rect, Some(window))
            }
        };
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let (output_width, output_height) = stream_size(width, height)?;
        let screen = ScreenDc(unsafe { GetDC(null_mut()) });
        ensure!(
            !screen.0.is_null(),
            "Could not open the desktop for capture"
        );
        let bitmap = Bitmap::ensure_size(&mut self.output, screen.0, output_width, output_height)?;
        let copied = unsafe {
            SetStretchBltMode(bitmap.dc, HALFTONE);
            if let Some(handle) = window {
                let window_bitmap = Bitmap::ensure_size(&mut self.window, screen.0, width, height)?;
                if !window_bitmap.render_window(handle) {
                    return Ok(None);
                }
                StretchBlt(
                    bitmap.dc,
                    0,
                    0,
                    output_width,
                    output_height,
                    window_bitmap.dc,
                    0,
                    0,
                    width,
                    height,
                    SRCCOPY,
                )
            } else {
                StretchBlt(
                    bitmap.dc,
                    0,
                    0,
                    output_width,
                    output_height,
                    screen.0,
                    rect.left,
                    rect.top,
                    width,
                    height,
                    SRCCOPY,
                )
            }
        };
        ensure!(copied != 0, "Windows could not capture the selected source");
        unsafe { GdiFlush() };
        let size = [output_width as usize, output_height as usize];
        let pixels =
            unsafe { slice::from_raw_parts(bitmap.pixels.cast::<u8>(), size[0] * size[1] * 4) };
        let mut rgb = Vec::with_capacity(size[0] * size[1] * 3);
        for bgra in pixels.chunks_exact(4) {
            rgb.extend_from_slice(&[bgra[2], bgra[1], bgra[0]]);
        }
        Ok(Some((size, rgb)))
    }
}

fn track_cursor(feed: &Feed, monitor: usize) {
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    while !feed.stopped() {
        let mut point = POINT::default();
        // A failed sample or an animated/hidden OS cursor must not blank the overlay.
        if unsafe { GetCursorPos(&mut point) } != 0 {
            let position = monitor_info(monitor as HMONITOR)
                .and_then(|info| cursor_on_display(point, info.monitorInfo.rcMonitor));
            feed.cursor.send_if_modified(|previous| {
                if *previous == position {
                    return false;
                }
                *previous = position;
                true
            });
        }
        thread::sleep(Duration::from_millis(33));
    }
}

fn cursor_on_display(point: POINT, rect: RECT) -> Option<[u16; 2]> {
    let x = point.x - rect.left;
    let y = point.y - rect.top;
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if !(0..width).contains(&x) || !(0..height).contains(&y) {
        return None;
    }
    Some([
        (i64::from(x) * 65535 / i64::from(width)) as u16,
        (i64::from(y) * 65535 / i64::from(height)) as u16,
    ])
}

struct ScreenDc(HDC);

impl Drop for ScreenDc {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ReleaseDC(null_mut(), self.0) };
        }
    }
}

struct Bitmap {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut c_void,
    size: (i32, i32),
}

impl Bitmap {
    fn render_window(&self, hwnd: HWND) -> bool {
        // Ask the selected window to paint itself. A desktop crop could reveal other apps.
        unsafe { PatBlt(self.dc, 0, 0, self.size.0, self.size.1, BLACKNESS) };
        let composed = unsafe { PrintWindow(hwnd, self.dc, 2) } != 0;
        if composed && self.has_visible_pixels() {
            return true;
        }
        let painted = unsafe { PrintWindow(hwnd, self.dc, 0) } != 0;
        if painted && self.has_visible_pixels() {
            return true;
        }
        let notified = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_PRINT,
                self.dc as usize,
                (PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND | PRF_CHILDREN) as LPARAM,
                SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                250,
                null_mut(),
            )
        } != 0;
        composed || painted || notified
    }

    fn has_visible_pixels(&self) -> bool {
        unsafe { GdiFlush() };
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let pixels = unsafe { slice::from_raw_parts(self.pixels.cast::<u32>(), width * height) };
        (1..=5).any(|y| {
            (1..=5).any(|x| pixels[height * y / 6 * width + width * x / 6] & 0x00ff_ffff != 0)
        })
    }

    fn ensure_size(slot: &mut Option<Self>, source: HDC, width: i32, height: i32) -> Result<&Self> {
        if slot.as_ref().is_none_or(|old| old.size != (width, height)) {
            *slot = Some(Self::new(source, width, height)?);
        }
        Ok(slot.as_ref().unwrap())
    }

    fn new(source: HDC, width: i32, height: i32) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = null_mut();
        let dc = unsafe { CreateCompatibleDC(source) };
        ensure!(!dc.is_null(), "Could not allocate a screen capture context");
        let mut result = Self {
            dc,
            bitmap: unsafe {
                CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0)
            },
            previous: null_mut(),
            pixels,
            size: (width, height),
        };
        ensure!(
            !result.bitmap.is_null() && !result.pixels.is_null(),
            "Could not allocate an image for screen capture"
        );
        result.previous = unsafe { SelectObject(result.dc, result.bitmap.cast()) };
        ensure!(
            !result.previous.is_null(),
            "Could not select the capture bitmap"
        );
        Ok(result)
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap.cast());
            }
            DeleteDC(self.dc);
        }
    }
}
