//! Linux capture through ALSA with playback on the default output.
//!
//! Read the capture device directly, bypassing PipeWire's recording stream.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ::alsa::pcm::{Access, Format, Frames, HwParams, IO, PCM};
use ::alsa::{Direction, ValueOr};

use super::{HOLD, LOW, QUEUED, RETRY, TARGET};

/// Common sample rate and channel count. ALSA plugins convert as needed.
const RATE: u32 = 48_000;
const CHANNELS: usize = 2;
/// Duration of each capture and playback block.
const PERIOD: f64 = 0.005;
const SPEAKERS_PERIOD: f64 = 0.01;
/// Allow capture to continue while the playback device opens.
const BUFFER: f64 = 0.25;
/// Maximum queued playback time.
const FULL: f64 = 0.2;
/// Treat samples below −72 dB as silence.
const QUIET: u16 = 8;

/// Convert seconds to audio frames.
fn frames(seconds: f64) -> usize {
    (f64::from(RATE) * seconds) as usize
}

/// Include the failed ALSA operation in its error.
fn text(e: ::alsa::Error) -> String {
    format!("{}: {}", e.func(), std::io::Error::from_raw_os_error(e.errno()))
}

/// Configure 16-bit samples, rate, channels, period and buffer size.
fn setup(pcm: &PCM, period: usize) -> ::alsa::Result<()> {
    let hw = HwParams::any(pcm)?;
    hw.set_access(Access::RWInterleaved)?;
    hw.set_format(Format::s16())?;
    hw.set_channels(CHANNELS as u32)?;
    hw.set_rate(RATE, ValueOr::Nearest)?;
    hw.set_period_size_near(period as Frames, ValueOr::Nearest)?;
    hw.set_buffer_size_near(frames(BUFFER) as Frames)?;
    pcm.hw_params(&hw)
}

/// Reopen failed capture streams after a delay.
pub fn run(source: &str, stop: &AtomicBool, ready: mpsc::Sender<Result<String, String>>) {
    let mut ready = Some(ready);
    let mut reported = String::new(); // Suppress duplicate errors.
    loop {
        match Card::open(source) {
            Ok(Some(card)) => {
                match ready.take() {
                    Some(ready) => {
                        let _ = ready.send(Ok(card.name.clone()));
                    }
                    None => log::info!("audio resumed: {}", card.name),
                }
                reported.clear();
                match card.run(stop) {
                    Ok(()) => break,
                    Err(e) => log::warn!("audio interrupted: {} — reopening", text(e)),
                }
            }
            Ok(None) => {
                let missing = format!("waiting for audio device “{source}”");
                match ready.take() {
                    Some(ready) => {
                        let _ = ready.send(Ok(format!("{source} when available")));
                    }
                    None if missing != reported => log::info!("{missing}"),
                    None => {}
                }
                reported = missing;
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
}

/// Open ALSA recording device.
struct Card {
    pcm: PCM,
    /// Diagnostic name.
    name: String,
}

impl Card {
    /// Find the first capture device whose card name matches the source.
    fn open(source: &str) -> Result<Option<Card>, String> {
        let wanted = source.to_lowercase();
        let Some(card) = ::alsa::card::Iter::new().filter_map(Result::ok).find(|card| {
            [card.get_name(), card.get_longname()].into_iter().flatten().any(|n| n.to_lowercase().contains(&wanted))
        }) else {
            return Ok(None);
        };
        let name = card.get_name().unwrap_or_else(|_| source.to_owned());
        let failed = |e: ::alsa::Error| match e.errno() {
            libc::EBUSY => format!("another application is using {name}"),
            _ => format!("{name}: {}", text(e)),
        };
        let pcm = PCM::new(&format!("plughw:{},0", card.get_index()), Direction::Capture, true).map_err(failed)?;
        setup(&pcm, frames(PERIOD)).map_err(failed)?;
        Ok(Some(Card { pcm, name }))
    }

    /// Forward audio until stopped. Keep playback open only while needed.
    fn run(&self, stop: &AtomicBool) -> ::alsa::Result<()> {
        let io = self.pcm.io_i16()?;
        let mut chunk = vec![0i16; frames(PERIOD) * CHANNELS];
        let mut speakers: Option<Speakers> = None;
        let mut heard: Option<Instant> = None; // Last audible sample.
        let mut retry = Instant::now(); // Earliest playback retry time.
        let mut reported = String::new(); // Last reported playback error.
        self.pcm.start()?;
        while !stop.load(Ordering::Acquire) {
            match self.pcm.wait(Some(100)) {
                Ok(_) => {}
                Err(e) => self.overrun(e)?,
            }
            loop {
                let n = match io.readi(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.errno() == libc::EAGAIN => break,
                    Err(e) => {
                        self.overrun(e)?;
                        break;
                    }
                };
                let sound = &chunk[..n * CHANNELS];
                let loud = sound.iter().any(|s| s.unsigned_abs() > QUIET);
                if loud {
                    heard = Some(Instant::now());
                    if speakers.is_none() && Instant::now() >= retry {
                        match Speakers::open() {
                            Ok(s) => {
                                log::debug!("Mac audio active. Speakers open.");
                                speakers = Some(s);
                                reported.clear();
                            }
                            Err(e) => {
                                let e = text(e);
                                if e != reported {
                                    log::warn!("failed to open speakers: {e} — retrying");
                                    reported = e;
                                }
                                retry = Instant::now() + RETRY;
                            }
                        }
                    }
                }
                if let Some(s) = &mut speakers
                    && let Err(e) = s.play(sound, loud)
                {
                    log::warn!("speakers: {} — reopening", text(e));
                    speakers = None;
                }
            }
            if speakers.is_some() && heard.is_none_or(|t| t.elapsed() > HOLD) {
                let s = speakers.take().expect("speakers open");
                log::debug!("Mac silent. Speakers closed: {s}");
            }
        }
        Ok(())
    }

    /// Recover from capture overrun and continue.
    fn overrun(&self, e: ::alsa::Error) -> ::alsa::Result<()> {
        if e.errno() != libc::EPIPE {
            return Err(e);
        }
        log::debug!("capture overrun. Lost an audio block.");
        self.pcm.prepare()?;
        self.pcm.start()
    }
}

/// ALSA default playback, usually through PipeWire.
struct Speakers {
    pcm: PCM,
    /// Buffer capacity in frames.
    size: usize,
    /// Track start time, silence padding and dropped blocks.
    opened: Instant,
    padded: u32,
    dropped: u32,
    peak: usize,
}

impl std::fmt::Display for Speakers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ms = |frames: usize| frames * 1000 / RATE as usize;
        write!(
            f,
            "played {:.1} s, inserted silence {} times, dropped {} blocks, peak buffer {} ms",
            self.opened.elapsed().as_secs_f64(),
            self.padded,
            self.dropped,
            ms(self.peak)
        )
    }
}

impl Speakers {
    /// Prime the output with silence up to the target and start playback.
    fn open() -> ::alsa::Result<Speakers> {
        let pcm = PCM::new("default", Direction::Playback, true)?;
        setup(&pcm, frames(SPEAKERS_PERIOD))?;
        {
            let sw = pcm.sw_params_current()?;
            sw.set_start_threshold(frames(TARGET) as Frames)?;
            pcm.sw_params(&sw)?;
        }
        let size = pcm.hw_params_current()?.get_buffer_size()? as usize;
        silence(&pcm.io_i16()?, frames(TARGET))?;
        Ok(Speakers { pcm, size, opened: Instant::now(), padded: 0, dropped: 0, peak: 0 })
    }

    /// Keep playback near the target. Drop excess silence first and bound total queue depth.
    fn play(&mut self, sound: &[i16], loud: bool) -> ::alsa::Result<()> {
        let io = self.pcm.io_i16()?;
        let queued = match self.pcm.avail_update() {
            Ok(avail) => self.size.saturating_sub(avail as usize),
            Err(e) if e.errno() == libc::EPIPE => {
                // Restart after an underrun.
                self.pcm.prepare()?;
                0
            }
            Err(e) => return Err(e),
        };
        self.peak = self.peak.max(queued);
        if queued < frames(LOW) {
            // Pad a nearly empty queue to avoid clicks.
            silence(&io, frames(TARGET) - queued)?;
            self.padded += 1;
        } else if queued > frames(FULL) || (queued > frames(QUEUED) && !loud) {
            self.dropped += 1;
            return Ok(());
        }
        write(&io, sound)
    }
}

/// Queue the requested number of silent frames.
fn silence(io: &IO<'_, i16>, n: usize) -> ::alsa::Result<()> {
    write(io, &vec![0; n * CHANNELS])
}

/// Write what fits and discard the remainder.
fn write(io: &IO<'_, i16>, sound: &[i16]) -> ::alsa::Result<()> {
    match io.writei(sound) {
        Err(e) if e.errno() != libc::EAGAIN => Err(e),
        _ => Ok(()),
    }
}
