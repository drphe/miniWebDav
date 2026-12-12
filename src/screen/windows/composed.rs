use super::{Feed, monitor_info, publish_frame, stream_size};
use anyhow::{Context, Result, ensure};
use std::{
    slice, thread,
    time::{Duration, Instant},
};
use windows::{
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{E_POINTER, HMODULE},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{IDXGIAdapter, IDXGIDevice},
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
            RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
        },
    },
    core::{Interface, factory},
};

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const BUFFERS: i32 = 2;

pub(super) fn capture(feed: &Feed, monitor: usize) -> Result<()> {
    let mut capture = MonitorCapture::new(monitor)?;
    let start = Instant::now();
    let mut received_frame = false;
    while !feed.stopped() {
        let frame_started = Instant::now();
        ensure!(
            monitor_info(monitor as _).is_some(),
            "The display is no longer connected"
        );
        if let Some((size, rgb)) = capture.frame()? {
            publish_frame(feed, size, rgb)?;
            received_frame = true;
        }
        ensure!(
            received_frame || start.elapsed() < Duration::from_secs(2),
            "Windows Graphics Capture produced no frames"
        );
        thread::sleep(Duration::from_millis(83).saturating_sub(frame_started.elapsed()));
    }
    Ok(())
}

struct MonitorCapture {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    readback: Option<Readback>,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    graphics_device: IDirect3DDevice,
    size: SizeInt32,
    _runtime: Runtime,
}

struct Readback {
    size: (u32, u32),
    texture: ID3D11Texture2D,
}

impl MonitorCapture {
    fn new(monitor: usize) -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        let runtime = Runtime;
        ensure!(
            GraphicsCaptureSession::IsSupported()?,
            "Windows Graphics Capture is unavailable"
        );
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem =
            unsafe { interop.CreateForMonitor(HMONITOR(monitor as _))? };
        let size = item.Size()?;
        stream_size(size.Width, size.Height)?;

        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device = device.context("No Direct3D device")?;
        let context = context.context("No Direct3D context")?;
        let graphics_device: IDirect3DDevice = unsafe {
            CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?
        };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &graphics_device,
            FORMAT,
            BUFFERS,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        let capture = Self {
            session,
            pool,
            readback: None,
            context,
            device,
            graphics_device,
            size,
            _runtime: runtime,
        };
        capture.session.SetIsCursorCaptureEnabled(false)?;
        capture.session.StartCapture()?;
        Ok(capture)
    }

    fn next_frame(&self) -> Result<Option<Direct3D11CaptureFrame>> {
        match self.pool.TryGetNextFrame() {
            Ok(frame) => Ok(Some(frame)),
            Err(error) if error.code() == E_POINTER => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn frame(&mut self) -> Result<Option<([usize; 2], Vec<u8>)>> {
        let Some(mut frame) = self.next_frame()? else {
            return Ok(None);
        };
        if let Some(newer) = self.next_frame()? {
            frame.Close()?;
            frame = newer;
        }
        let size = frame.ContentSize()?;
        let (width, height) = stream_size(size.Width, size.Height)?;
        if self.size != size {
            frame.Close()?;
            self.pool
                .Recreate(&self.graphics_device, FORMAT, BUFFERS, size)?;
            self.size = size;
            return Ok(None);
        }

        let surface = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?;
        let source: ID3D11Texture2D = unsafe { surface.GetInterface()? };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { source.GetDesc(&mut desc) };
        let incoming = (desc.Width, desc.Height);
        ensure!(
            desc.Width >= size.Width as u32 && desc.Height >= size.Height as u32,
            "Incomplete captured texture"
        );
        if self
            .readback
            .as_ref()
            .is_none_or(|readback| readback.size != incoming)
        {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            let mut texture = None;
            unsafe {
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut texture))?
            };
            self.readback = Some(Readback {
                size: incoming,
                texture: texture.context("No capture staging texture")?,
            });
        }
        let readback = &self.readback.as_ref().unwrap().texture;
        unsafe { self.context.CopyResource(readback, &source) };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(readback, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?
        };
        let output = [width as usize, height as usize];
        let input = [size.Width as usize, size.Height as usize];
        let stride = mapped.RowPitch as usize;
        let rgb = (!mapped.pData.is_null() && stride >= input[0] * 4).then(|| {
            // Copy pixels before releasing the staging texture. Its rows can be padded.
            let pixels = unsafe {
                slice::from_raw_parts(
                    mapped.pData.cast::<u8>(),
                    (input[1] - 1) * stride + input[0] * 4,
                )
            };
            sample_rgb(pixels, stride, input, output)
        });
        unsafe { self.context.Unmap(readback, 0) };
        frame.Close()?;
        Ok(Some((output, rgb.context("No captured pixels")?)))
    }
}

impl Drop for MonitorCapture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

fn sample_rgb(pixels: &[u8], stride: usize, input: [usize; 2], output: [usize; 2]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(output[0] * output[1] * 3);
    let columns: Vec<usize> = (0..output[0])
        .map(|x| 4 * (x * input[0] / output[0]))
        .collect();
    for y in 0..output[1] {
        let row = stride * (y * input[1] / output[1]);
        for x in &columns {
            let offset = row + x;
            rgb.extend_from_slice(&[pixels[offset + 2], pixels[offset + 1], pixels[offset]]);
        }
    }
    rgb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_compositor_rows_with_padding_and_converts_bgra() {
        let pixels = [
            1, 2, 3, 0, 4, 5, 6, 0, 99, 99, 99, 99, 10, 20, 30, 0, 40, 50, 60, 0,
        ];
        assert_eq!(
            sample_rgb(&pixels, 12, [2, 2], [2, 2]),
            [3, 2, 1, 6, 5, 4, 30, 20, 10, 60, 50, 40]
        );
        assert_eq!(
            sample_rgb(&pixels, 12, [2, 2], [1, 2]),
            [3, 2, 1, 30, 20, 10]
        );
    }
}
