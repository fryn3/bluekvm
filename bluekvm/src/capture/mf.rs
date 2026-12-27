//! Windows MJPEG capture using the Media Foundation source reader.
//!
//! Disable source reader conversion so the card's original JPEG bytes reach the decoder.

use std::time::Duration;

use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFMediaSource, IMFSample, IMFSourceReader, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_E_HW_MFT_FAILED_START_STREAMING, MF_E_NO_MORE_TYPES, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_SUBTYPE,
    MF_READWRITE_DISABLE_CONVERTERS, MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READERF_ERROR, MF_VERSION, MFCreateAttributes, MFCreateSourceReaderFromMediaSource, MFEnumDeviceSources,
    MFSTARTUP_FULL, MFSampleExtension_DeviceTimestamp, MFShutdown, MFStartup, MFVideoFormat_MJPG,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::core::PWSTR;

use super::{Next, VideoState};
use crate::metrics::monotonic;

/// Match part of the video capture device name.
pub const DEFAULT_DEVICE: &str = "UGREEN 25854";
const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Skip stale buffered samples to reduce latency.
const STALE_FRAMES: f64 = 2.0;
/// Bound consecutive skips in case the device clock is inaccurate.
const MAX_SKIPPED: usize = 8;

/// Release thread-local COM and Media Foundation last.
struct Session {
    com: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            if self.com {
                CoUninitialize();
            }
        }
    }
}

pub struct Camera {
    reader: Option<IMFSourceReader>,
    source: Option<IMFMediaSource>,
    activate: IMFActivate,
    /// Windows video endpoint name.
    name: String,
    format: (u32, u32, f64),
    /// Maximum sample age in seconds.
    max_age: f64,
    jpeg: Vec<u8>,
    _session: Session,
}

fn describe(e: &windows::core::Error) -> VideoState {
    if e.code() == MF_E_HW_MFT_FAILED_START_STREAMING {
        VideoState::Busy // A busy card may open without producing any samples.
    } else {
        VideoState::Failed(format!("Media Foundation: {}", crate::win::error_text(e)))
    }
}

impl Camera {
    pub const BACKEND: &str = "Media Foundation";

    /// Find the closest MJPEG mode for the requested size and rate.
    pub fn open(name: &str, (width, height): (u32, u32), fps: u32) -> Result<Camera, VideoState> {
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                if com {
                    CoUninitialize();
                }
                return Err(describe(&e));
            }
            let session = Session { com };
            // Subsequent errors release the device through Drop.
            let (activate, found) = find(name)?;
            let mut camera = Camera {
                reader: None,
                source: None,
                activate,
                name: found,
                format: (0, 0, 0.0),
                max_age: 0.0,
                jpeg: Vec::new(),
                _session: session,
            };
            let source: IMFMediaSource = camera.activate.ActivateObject().map_err(|e| describe(&e))?;
            camera.source = Some(source.clone());
            let attrs = attributes().map_err(|e| describe(&e))?;
            attrs.SetUINT32(&MF_READWRITE_DISABLE_CONVERTERS, 1).map_err(|e| describe(&e))?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, &attrs).map_err(|e| describe(&e))?;
            camera.reader = Some(reader.clone());
            let modes = mjpeg_modes(&reader).map_err(|e| describe(&e))?;
            let distance = |m: &(u32, u32, u32, f64)| {
                (m.1.abs_diff(width) + m.2.abs_diff(height), ((m.3 - fps as f64).abs() * 1000.0) as u64)
            };
            let Some(&(index, w, h, rate)) = modes.iter().min_by_key(|m| distance(m)) else {
                return Err(VideoState::NoMjpeg(String::new()));
            };
            let mtype = reader.GetNativeMediaType(STREAM, index).map_err(|e| describe(&e))?;
            reader.SetCurrentMediaType(STREAM, None, &mtype).map_err(|e| describe(&e))?;
            (camera.format, camera.max_age) = ((w, h, rate), STALE_FRAMES / rate.max(1.0));
            camera.next(Duration::ZERO)?; // Detect an occupied card that never returns its first frame.
            Ok(camera)
        }
    }

    /// Negotiated width, height and frame rate.
    pub fn format(&self) -> (u32, u32, f64) {
        self.format
    }

    /// Windows capture device name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Return JPEG bytes and a capture timestamp on the performance counter clock.
    pub fn next(&mut self, _wait: Duration) -> Result<Next<'_>, VideoState> {
        let Some(reader) = &self.reader else { return Err(VideoState::Stalled) };
        for skipped in 0..=MAX_SKIPPED {
            let mut flags = 0u32;
            let mut sample: Option<IMFSample> = None;
            unsafe { reader.ReadSample(STREAM, 0, None, Some(&mut flags), None, Some(&mut sample)) }
                .map_err(|e| describe(&e))?;
            if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
                // Reopen after removal so a missing device is reported correctly.
                log::info!("video: Media Foundation stopped the stream (flags {flags:#x})");
                return Err(VideoState::Stalled);
            }
            let Some(sample) = sample else { return Ok(None) };
            // Timestamp in 100 ns performance counter units.
            let stamp = unsafe { sample.GetUINT64(&MFSampleExtension_DeviceTimestamp) }.ok().map(|t| t as f64 / 1e7);
            let age = stamp.map_or(0.0, |s| monotonic() - s);
            if skipped == MAX_SKIPPED || !(self.max_age < age && age < 1.0) {
                copy(&sample, &mut self.jpeg).map_err(|e| describe(&e))?;
                return Ok(Some((&self.jpeg, stamp)));
            }
        }
        Ok(None) // Always accept the last candidate.
    }
}

impl Drop for Camera {
    /// Dropping the source reader shuts down its media source.
    fn drop(&mut self) {
        self.reader.take();
        self.source.take();
        let _ = unsafe { self.activate.ShutdownObject() };
    }
}

fn attributes() -> windows::core::Result<IMFAttributes> {
    let mut attrs = None;
    unsafe { MFCreateAttributes(&mut attrs, 1)? };
    attrs.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))
}

/// Copy the valid frame bytes.
fn copy(sample: &IMFSample, out: &mut Vec<u8>) -> windows::core::Result<()> {
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut length) = (std::ptr::null_mut(), 0u32);
        buffer.Lock(&mut data, None, Some(&mut length))?;
        out.clear();
        out.extend_from_slice(std::slice::from_raw_parts(data, length as usize));
        buffer.Unlock()
    }
}

/// Resolve the first matching video endpoint and its full name.
fn find(name: &str) -> Result<(IMFActivate, String), VideoState> {
    let wanted = name.to_lowercase();
    let mut names = Vec::new();
    let mut found = None;
    unsafe {
        let attrs = attributes().map_err(|e| describe(&e))?;
        attrs
            .SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)
            .map_err(|e| describe(&e))?;
        let (mut array, mut count) = (std::ptr::null_mut(), 0u32);
        MFEnumDeviceSources(&attrs, &mut array, &mut count).map_err(|e| describe(&e))?;
        if !array.is_null() {
            for slot in std::slice::from_raw_parts_mut(array, count as usize) {
                let Some(activate) = slot.take() else { continue };
                let (mut text, mut length) = (PWSTR::null(), 0u32);
                if activate.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut text, &mut length).is_ok() {
                    let device = text.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(text.0 as _));
                    if found.is_none() && device.to_lowercase().contains(&wanted) {
                        found = Some((activate, device.clone()));
                    }
                    names.push(device);
                }
            }
            CoTaskMemFree(Some(array as _));
        }
    }
    // Log device enumeration only when the list changes.
    static LAST: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref() != Some(&names) {
        log::debug!("capture devices: {names:?}");
        *last = Some(names);
    }
    found.ok_or(VideoState::Unplugged)
}

/// Enumerate MJPEG mode indices, dimensions and frame rates.
fn mjpeg_modes(reader: &IMFSourceReader) -> windows::core::Result<Vec<(u32, u32, u32, f64)>> {
    let mut modes = Vec::new();
    for index in 0.. {
        let mtype = match unsafe { reader.GetNativeMediaType(STREAM, index) } {
            Ok(t) => t,
            Err(e) if e.code() == MF_E_NO_MORE_TYPES => break,
            Err(e) => return Err(e),
        };
        unsafe {
            if mtype.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_MJPG {
                continue;
            }
            let size = mtype.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let rate = mtype.GetUINT64(&MF_MT_FRAME_RATE)?;
            let fps = (rate >> 32) as f64 / (rate & 0xFFFF_FFFF).max(1) as f64;
            modes.push((index, (size >> 32) as u32, (size & 0xFFFF_FFFF) as u32, fps));
        }
    }
    Ok(modes)
}
