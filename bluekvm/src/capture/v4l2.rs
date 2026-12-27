//! Linux V4L2 capture of original MJPEG frames from memory-mapped buffers.

use std::time::{Duration, Instant};

use v4l::buffer::{Metadata, Type};
use v4l::io::traits::CaptureStream;
use v4l::video::Capture as _;

use super::{Next, VideoState};

pub const DEFAULT_DEVICE: &str = "/dev/v4l/by-id/usb-MACROSILICON_UGREEN_25854-video-index0";
const BUFFERS: u32 = 4;
/// Startup timeout for the first frame.
const FIRST_FRAME: Duration = Duration::from_secs(3);

/// Capture stream lifecycle.
#[derive(Clone, Copy, PartialEq)]
enum Flow {
    /// The first next call starts streaming.
    Off,
    /// Record when streaming started and whether the first buffer has been taken.
    First { since: Instant, taken: bool },
    /// Receiving frames.
    On,
}

fn trouble(e: &std::io::Error) -> VideoState {
    match e.raw_os_error() {
        Some(libc::EBUSY) => VideoState::Busy,
        Some(libc::ENODEV) | Some(libc::ENOENT) => VideoState::Unplugged,
        _ => VideoState::Failed(e.to_string()),
    }
}

pub struct Camera {
    /// The stream keeps the device open.
    stream: v4l::io::mmap::Stream<'static>,
    fd: i32,
    format: (u32, u32, f64),
    /// Normalized card name.
    name: String,
    /// Streaming starts lazily.
    flow: Flow,
}

impl Camera {
    pub const BACKEND: &str = "V4L2";

    /// Open the device in the requested MJPEG mode and classify failures.
    pub fn open(device: &str, (width, height): (u32, u32), fps: u32) -> Result<Camera, VideoState> {
        if !std::path::Path::new(device).exists() {
            return Err(VideoState::Unplugged);
        }
        let dev = v4l::Device::with_path(device).map_err(|e| trouble(&e))?;
        let name = dev.query_caps().map(|caps| super::card_name(&caps.card)).unwrap_or_default();
        let mjpg = v4l::FourCC::new(b"MJPG");
        let mut fmt = dev.format().map_err(|e| trouble(&e))?;
        // Raw YUYV reaches only about 5 fps at 1080p over USB 2.0.
        (fmt.width, fmt.height, fmt.fourcc) = (width, height, mjpg);
        let fmt = dev.set_format(&fmt).map_err(|e| trouble(&e))?;
        if fmt.fourcc != mjpg {
            return Err(VideoState::NoMjpeg(fmt.fourcc.to_string()));
        }
        let params = dev.set_params(&v4l::video::capture::Parameters::with_fps(fps)).map_err(|e| trouble(&e))?;
        let rate = params.interval.denominator as f64 / params.interval.numerator.max(1) as f64;
        let stream = v4l::io::mmap::Stream::with_buffers(&dev, Type::VideoCapture, BUFFERS).map_err(|e| trouble(&e))?;
        let fd = dev.handle().fd();
        Ok(Camera { stream, fd, format: (fmt.width, fmt.height, rate), name, flow: Flow::Off })
    }

    /// Negotiated width, height and frame rate.
    pub fn format(&self) -> (u32, u32, f64) {
        self.format
    }

    /// Device name, if provided by the driver.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Return the JPEG and the uvcvideo timestamp of the first packet.
    pub fn next(&mut self, wait: Duration) -> Result<Next<'_>, VideoState> {
        if self.flow == Flow::Off {
            // Queue buffers and start streaming on the first call.
            self.flow = Flow::First { since: Instant::now(), taken: false };
            self.stream.set_timeout(wait);
            return match self.stream.next() {
                Ok((buf, meta)) => {
                    self.flow = Flow::On;
                    Ok(Some(frame(buf, meta)))
                }
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(None),
                Err(e) => Err(trouble(&e)),
            };
        }
        // Poll readiness separately to avoid requeuing a buffer after a stream timeout.
        let mut pfd = libc::pollfd { fd: self.fd, events: libc::POLLIN, revents: 0 };
        match unsafe { libc::poll(&mut pfd, 1, wait.as_millis() as i32) } {
            0 => {
                return match self.flow {
                    Flow::First { since, .. } if since.elapsed() >= FIRST_FRAME => Err(VideoState::NoSignal),
                    _ => Ok(None),
                };
            }
            n if n < 0 => return Ok(None), // EINTR
            // Reopen the card when it returns.
            _ if pfd.revents & (libc::POLLERR | libc::POLLHUP) != 0 => return Err(VideoState::Unplugged),
            _ => {}
        }
        if let Flow::First { since, taken: false } = self.flow {
            // Recover a first frame that arrived after the initial timeout.
            CaptureStream::dequeue(&mut self.stream).map_err(|e| trouble(&e))?;
            self.flow = Flow::First { since, taken: true };
            return Ok(None);
        }
        let (buf, meta) = self.stream.next().map_err(|e| trouble(&e))?;
        self.flow = Flow::On;
        Ok(Some(frame(buf, meta)))
    }
}

/// Trim unused buffer capacity and convert the uvcvideo timestamp to seconds.
fn frame<'a>(buf: &'a [u8], meta: &Metadata) -> (&'a [u8], Option<f64>) {
    let jpeg = &buf[..(meta.bytesused as usize).min(buf.len())];
    (jpeg, Some(meta.timestamp.sec as f64 + meta.timestamp.usec as f64 / 1e6))
}
