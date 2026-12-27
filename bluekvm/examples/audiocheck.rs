//! Check the capture card's WASAPI recording levels during silence and playback.
//!
//! Run `cargo run --release --example audiocheck -- [SECONDS] [NAME_FRAGMENT]`.
//!
//! Defaults to 20 seconds and UGREEN 25854.

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    use std::time::{Duration, Instant};
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    use windows::Win32::System::Com::*;

    let mut args = std::env::args().skip(1);
    let seconds: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(20);
    let wanted = args.next().unwrap_or_else(|| "UGREEN 25854".into()).to_lowercase();
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let mics = devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        let mut mic = None;
        for i in 0..mics.GetCount()? {
            let device = mics.Item(i)?;
            let store = device.OpenPropertyStore(STGM_READ)?;
            let name = PropVariantToStringAlloc(&store.GetValue(&PKEY_Device_FriendlyName)?)?.to_string()?;
            println!("Input: {name}");
            if mic.is_none() && name.to_lowercase().contains(&wanted) {
                mic = Some(device);
            }
        }
        let Some(mic) = mic else {
            println!("Capture device “{wanted}” not found");
            return Ok(());
        };
        let capture: IAudioClient = mic.Activate(CLSCTX_ALL, None)?;
        let format = capture.GetMixFormat()?;
        let f = *format;
        let float = if f.wFormatTag == 0xFFFE {
            // WAVE_FORMAT_EXTENSIBLE
            let ext = *(format as *const WAVEFORMATEXTENSIBLE);
            // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: 00000003-0000-0010-8000-00aa00389b71
            ext.SubFormat.data1 == 3
        } else {
            f.wFormatTag == 3 // WAVE_FORMAT_IEEE_FLOAT
        };
        let (bits, channels, rate) = (f.wBitsPerSample, f.nChannels, f.nSamplesPerSec);
        println!("Format: {rate} Hz, {channels} ch, {bits} bit, {}", if float { "float" } else { "integer" });
        capture.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 300_000, 0, format, None)?;
        let from: IAudioCaptureClient = capture.GetService()?;
        capture.Start()?;
        let frame_bytes = f.nBlockAlign as usize;
        let start = Instant::now();
        let (mut packets, mut flagged, mut zero, mut peak, mut nonzero, mut samples) = (0, 0, 0, 0f64, 0u64, 0u64);
        let mut report = Instant::now() + Duration::from_secs(1);
        while start.elapsed() < Duration::from_secs(seconds) {
            std::thread::sleep(Duration::from_millis(10));
            while from.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                from.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                let bytes = std::slice::from_raw_parts(data, count as usize * frame_bytes);
                packets += 1;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    flagged += 1;
                } else {
                    if bytes.iter().all(|&b| b == 0) {
                        zero += 1;
                    }
                    for s in bytes.chunks_exact(bits as usize / 8) {
                        let v = match (float, bits) {
                            (true, 32) => f32::from_le_bytes(s.try_into().unwrap()).abs() as f64,
                            (false, 16) => i16::from_le_bytes(s.try_into().unwrap()).unsigned_abs() as f64 / 32768.0,
                            (false, 32) => {
                                i32::from_le_bytes(s.try_into().unwrap()).unsigned_abs() as f64 / 2147483648.0
                            }
                            _ => 0.0,
                        };
                        samples += 1;
                        if v != 0.0 {
                            nonzero += 1;
                        }
                        peak = peak.max(v);
                    }
                }
                from.ReleaseBuffer(count)?;
            }
            if Instant::now() >= report {
                let db = if peak > 0.0 { format!("{:.1} dB", 20.0 * peak.log10()) } else { "−∞".into() };
                println!(
                    "{:>3} s: {packets} packets, SILENT {flagged}, zeros {zero}, peak {peak:.7} ({db}), {nonzero} nonzero samples out of {samples}",
                    start.elapsed().as_secs()
                );
                (packets, flagged, zero, peak, nonzero, samples) = (0, 0, 0, 0.0, 0, 0);
                report += Duration::from_secs(1);
            }
        }
        capture.Stop()?;
        CoTaskMemFree(Some(format as _));
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("audiocheck requires Windows");
}
