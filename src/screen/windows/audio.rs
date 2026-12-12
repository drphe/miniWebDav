use crate::screen::{Feed, packet};
use anyhow::{Context, Result, ensure};
use std::{
    ptr::{null_mut, read_unaligned},
    slice, thread,
    time::Duration,
};
use windows::Win32::{
    Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
        IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
        WAVEFORMATEXTENSIBLE, eMultimedia, eRender,
    },
    System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    },
};

pub(super) fn capture(feed: &Feed) -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let _com = Com;
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let output = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) }
        .context("No Windows playback device")?;
    let client: IAudioClient = unsafe { output.Activate(CLSCTX_ALL, None)? };
    let format = MixFormat(unsafe { client.GetMixFormat()? });
    ensure!(!format.0.is_null(), "Missing Windows audio format");
    let samples = Samples::from_mix(&format)?;
    let capture: IAudioCaptureClient = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            2_000_000,
            0,
            format.0,
            None,
        )?;
        let capture = client.GetService()?;
        client.Start()?;
        capture
    };
    let _running = Running(client);
    while !feed.stopped() {
        while unsafe { capture.GetNextPacketSize()? } != 0 && !feed.stopped() {
            let (mut data, mut frames, mut flags) = (null_mut(), 0, 0);
            unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)? };
            let pcm = if !data.is_null()
                && frames > 0
                && flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0
                && feed.audio.receiver_count() > 0
            {
                let data = unsafe { slice::from_raw_parts(data, frames as usize * samples.stride) };
                Some(samples.stereo(data))
            } else {
                None
            };
            unsafe { capture.ReleaseBuffer(frames)? };
            if let Some(pcm) = pcm {
                let _ = feed.audio.send(packet(2, &pcm));
            }
        }
        thread::sleep(Duration::from_millis(12));
    }
    Ok(())
}

struct Samples {
    rate: u32,
    channels: usize,
    stride: usize,
    bytes: usize,
    float: bool,
}

impl Samples {
    fn from_mix(mix: &MixFormat) -> Result<Self> {
        let header = unsafe { read_unaligned(mix.0) };
        let tag = if header.wFormatTag == 0xfffe && header.cbSize >= 22 {
            let extended = unsafe { read_unaligned(mix.0.cast::<WAVEFORMATEXTENSIBLE>()) };
            extended.SubFormat.data1
        } else {
            u32::from(header.wFormatTag)
        };
        let bytes = usize::from(header.wBitsPerSample) / 8;
        let channels = usize::from(header.nChannels);
        let stride = usize::from(header.nBlockAlign);
        let rate = header.nSamplesPerSec;
        ensure!(
            matches!((tag, bytes), (1, 2..=4) | (3, 4))
                && (1..=32).contains(&channels)
                && stride == channels * bytes
                && (8000..=192000).contains(&rate),
            "Unsupported Windows playback format"
        );
        Ok(Self {
            rate,
            channels,
            stride,
            bytes,
            float: tag == 3,
        })
    }

    fn stereo(&self, data: &[u8]) -> Vec<u8> {
        let mut pcm = Vec::with_capacity(4 + data.len() / self.stride * 4);
        pcm.extend_from_slice(&self.rate.to_le_bytes());
        for frame in data.chunks_exact(self.stride) {
            let left = self.sample(&frame[..self.bytes]);
            let right = if self.channels > 1 {
                self.sample(&frame[self.bytes..self.bytes * 2])
            } else {
                left
            };
            pcm.extend_from_slice(&left.to_le_bytes());
            pcm.extend_from_slice(&right.to_le_bytes());
        }
        pcm
    }

    fn sample(&self, bytes: &[u8]) -> i16 {
        if self.float {
            (f32::from_le_bytes(bytes.try_into().unwrap()).clamp(-1.0, 1.0) * f32::from(i16::MAX))
                as i16
        } else {
            i16::from_le_bytes(bytes[bytes.len() - 2..].try_into().unwrap())
        }
    }
}

struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

struct MixFormat(*mut WAVEFORMATEX);
impl Drop for MixFormat {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) }
    }
}

struct Running(IAudioClient);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = unsafe { self.0.Stop() };
    }
}
