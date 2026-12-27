//! Windows audio forwarding from the capture endpoint to the default output via WASAPI.
//!
//! Wait for recording events on an MMCSS Pro Audio thread and forward each packet to playback.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE,
    IAudioCaptureClient, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, STGM_READ,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, WaitForSingleObject,
};
use windows::core::w;

use super::{HOLD, LOW, QUEUED, RETRY, TARGET};
use crate::win::error_text;

/// 30 ms in 100 ns units.
const LATENCY: i64 = 300_000;
/// Noise floor of −72 dB, matching the Linux threshold of 8/32768.
const QUIET: f32 = 8.0 / 32768.0;

/// Sample encoding in capture packets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Samples {
    /// Typical shared-mode WASAPI format.
    Float,
    /// Bytes per signed integer sample.
    Int(usize),
}

impl Samples {
    /// Recognize native and extensible IEEE float and PCM formats.
    unsafe fn of(format: *const WAVEFORMATEX) -> Samples {
        unsafe {
            let f = *format;
            let float = match f.wFormatTag {
                3 => true, // WAVE_FORMAT_IEEE_FLOAT
                // WAVE_FORMAT_EXTENSIBLE: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT — 00000003-0000-0010-…
                0xFFFE => (*(format as *const WAVEFORMATEXTENSIBLE)).SubFormat.data1 == 3,
                _ => false,
            };
            if float && f.wBitsPerSample == 32 { Samples::Float } else { Samples::Int(f.wBitsPerSample as usize / 8) }
        }
    }

    /// Test whether any sample exceeds the silence threshold.
    fn loud(self, data: &[u8]) -> bool {
        match self {
            Samples::Float => data.as_chunks::<4>().0.iter().any(|s| f32::from_le_bytes(*s).abs() > QUIET),
            Samples::Int(0) => data.iter().any(|&b| b != 0),
            Samples::Int(n) => data.chunks_exact(n).any(|s| {
                // Use the high two bytes of a little-endian sample as a signed 16-bit value.
                let hi = i16::from_le_bytes([if n > 1 { s[n - 2] } else { 0 }, s[n - 1]]);
                hi.unsigned_abs() > QUIET_I16
            }),
        }
    }
}

/// Silence threshold for 16-bit samples.
const QUIET_I16: u16 = 8;

/// Retry interrupted streams after a delay.
pub fn run(source: &str, stop: &AtomicBool, ready: mpsc::Sender<Result<String, String>>) {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    // Give audio processing priority to minimize packet delays.
    let mut task = 0u32;
    let mmcss = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) }.ok();
    let mut ready = Some(ready);
    let mut reported = String::new(); // Suppress duplicate errors.
    loop {
        match unsafe { Streams::open(source) } {
            Ok(streams) => {
                match ready.take() {
                    Some(ready) => {
                        let _ = ready.send(Ok(streams.card.clone()));
                    }
                    None => log::info!("audio resumed: {}", streams.card),
                }
                reported.clear();
                match unsafe { streams.run(stop) } {
                    Ok(()) => break,
                    Err(e) => log::warn!("audio interrupted: {} — reopening", error_text(&e)),
                }
            }
            Err(e) => {
                if let Some(ready) = ready.take() {
                    let _ = ready.send(Err(e));
                    break;
                }
                if e != reported {
                    log::warn!("failed to open audio: {e} — retrying");
                    reported = e;
                }
            }
        }
        let until = Instant::now() + RETRY;
        while !stop.load(Ordering::Acquire) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
    }
    if let Some(handle) = mmcss {
        let _ = unsafe { AvRevertMmThreadCharacteristics(handle) };
    }
    if com {
        unsafe { CoUninitialize() };
    }
}

/// The mix format is allocated by COM.
struct Format(*mut WAVEFORMATEX);

impl Drop for Format {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0 as _)) };
    }
}

/// Capture endpoint and the information needed to open its output.
struct Streams {
    devices: IMMDeviceEnumerator,
    capture: IAudioClient,
    from: IAudioCaptureClient,
    format: Format,
    event: HANDLE,
    /// Bytes per frame across all channels.
    frame_bytes: usize,
    /// Sample format.
    samples: Samples,
    /// Audio frames per second.
    rate: f64,
    /// Capture endpoint name for diagnostics.
    card: String,
}

impl Drop for Streams {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.event) };
    }
}

/// Keep the default output open only while Mac audio is active.
struct Speakers {
    render: IAudioClient,
    to: IAudioRenderClient,
    /// Buffer capacity in frames.
    size: u32,
    /// Bytes per frame across all channels.
    frame_bytes: usize,
    /// Queue thresholds in audio frames.
    target: u32,
    low: u32,
    queued: u32,
}

impl Drop for Speakers {
    fn drop(&mut self) {
        let _ = unsafe { self.render.Stop() };
    }
}

/// Friendly name shown by Windows Sound settings.
fn name(device: &IMMDevice) -> String {
    unsafe {
        let Ok(store) = device.OpenPropertyStore(STGM_READ) else { return String::new() };
        let Ok(mut value) = store.GetValue(&PKEY_Device_FriendlyName) else { return String::new() };
        let text = match PropVariantToStringAlloc(&value) {
            Ok(text) => {
                let s = text.to_string().unwrap_or_default();
                CoTaskMemFree(Some(text.0 as _));
                s
            }
            Err(_) => String::new(),
        };
        let _ = PropVariantClear(&mut value);
        text
    }
}

impl Streams {
    unsafe fn open(source: &str) -> Result<Streams, String> {
        let wanted = source.to_lowercase();
        let e = |e: windows::core::Error| error_text(&e);
        unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(e)?;
            let mics = devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE).map_err(e)?;
            let mut mic = None;
            for i in 0..mics.GetCount().map_err(e)? {
                let device = mics.Item(i).map_err(e)?;
                if name(&device).to_lowercase().contains(&wanted) {
                    mic = Some(device);
                    break;
                }
            }
            let mic = mic.ok_or_else(|| format!("recording device “{source}” not found"))?;
            let capture: IAudioClient = mic.Activate(CLSCTX_ALL, None).map_err(e)?;
            let format = Format(capture.GetMixFormat().map_err(e)?);
            capture
                .Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, LATENCY, 0, format.0, None)
                .map_err(e)?;
            let (frame_bytes, rate) = ((*format.0).nBlockAlign as usize, (*format.0).nSamplesPerSec as f64);
            let samples = Samples::of(format.0);
            let from: IAudioCaptureClient = capture.GetService().map_err(e)?;
            let event = CreateEventW(None, false, false, None).map_err(e)?;
            let card = name(&mic);
            let streams = Streams { devices, capture, from, format, event, frame_bytes, samples, rate, card };
            streams.capture.SetEventHandle(event).map_err(e)?;
            Ok(streams)
        }
    }

    /// Start playback primed with the target amount of silence.
    unsafe fn speakers(&self) -> windows::core::Result<Speakers> {
        let frames = |seconds: f64| (self.rate * seconds) as u32;
        unsafe {
            let device = self.devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let render: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            // Let Windows resample when capture and output rates differ.
            let convert = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            render.Initialize(AUDCLNT_SHAREMODE_SHARED, convert, 4 * LATENCY, 0, self.format.0, None)?;
            let to: IAudioRenderClient = render.GetService()?;
            let size = render.GetBufferSize()?;
            let (target, low, queued) = (frames(TARGET).min(size), frames(LOW), frames(QUEUED));
            let speakers = Speakers { render, to, size, frame_bytes: self.frame_bytes, target, low, queued };
            speakers.silence(target)?;
            speakers.render.Start()?;
            log::debug!("Mac audio active. Speakers open: {}", name(&device));
            Ok(speakers)
        }
    }

    /// Forward audio until stopped. Keep playback open only while needed.
    unsafe fn run(&self, stop: &AtomicBool) -> windows::core::Result<()> {
        let mut speakers: Option<Speakers> = None;
        let mut heard: Option<Instant> = None; // Last audible sample.
        unsafe {
            self.capture.Start()?;
            while !stop.load(Ordering::Acquire) {
                if WaitForSingleObject(self.event, 100) == WAIT_OBJECT_0 {
                    while self.from.GetNextPacketSize()? > 0 {
                        let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                        self.from.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                        let bytes = count as usize * self.frame_bytes;
                        let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                        if !silent && self.samples.loud(std::slice::from_raw_parts(data, bytes)) {
                            heard = Some(Instant::now());
                            if speakers.is_none() {
                                speakers = Some(self.speakers()?);
                            }
                        }
                        if let Some(s) = &speakers {
                            s.put(data, count, silent)?;
                        }
                        self.from.ReleaseBuffer(count)?;
                    }
                }
                if speakers.is_some() && heard.is_none_or(|t| t.elapsed() > HOLD) {
                    speakers = None;
                    log::debug!("Mac silent. Speakers closed.");
                }
            }
            let _ = self.capture.Stop();
            Ok(())
        }
    }
}

impl Speakers {
    /// Write silent frames to the playback buffer.
    unsafe fn silence(&self, frames: u32) -> windows::core::Result<()> {
        if frames > 0 {
            unsafe {
                self.to.GetBuffer(frames)?;
                self.to.ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
            }
        }
        Ok(())
    }

    /// Maintain the target queue depth with silence padding and bounded buffering.
    unsafe fn put(&self, data: *const u8, count: u32, silent: bool) -> windows::core::Result<()> {
        unsafe {
            let mut padding = self.render.GetCurrentPadding()?;
            if padding < self.low {
                // Pad a nearly empty queue to avoid clicks.
                self.silence(self.target - padding)?;
                padding = self.target;
            }
            let n = if padding > self.queued { 0 } else { count.min(self.size - padding) };
            if n > 0 {
                let out = self.to.GetBuffer(n)?;
                if silent {
                    self.to.ReleaseBuffer(n, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
                } else {
                    std::ptr::copy_nonoverlapping(data, out, n as usize * self.frame_bytes);
                    self.to.ReleaseBuffer(n, 0)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floats(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    #[test]
    fn float_quiet_is_silence() {
        // Reference fade on UGREEN 25854. Treat −90 dB as silence and −64 dB as audible.
        assert!(!Samples::Float.loud(&floats(&[0.0, -0.0, 0.000_030_5, -0.000_2])));
        assert!(Samples::Float.loud(&floats(&[0.0, 0.000_61])));
        assert!(Samples::Float.loud(&floats(&[-0.2])));
    }

    #[test]
    fn int_quiet_is_silence() {
        let i16s = |v: &[i16]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        assert!(!Samples::Int(2).loud(&i16s(&[0, 8, -8])));
        assert!(Samples::Int(2).loud(&i16s(&[0, 9])));
        assert!(Samples::Int(2).loud(&i16s(&[-9])));
        // The low byte of 24-bit PCM is below the threshold.
        assert!(!Samples::Int(3).loud(&[0xFF, 0x07, 0x00]));
        assert!(Samples::Int(3).loud(&[0x00, 0x00, 0x01]));
    }
}
