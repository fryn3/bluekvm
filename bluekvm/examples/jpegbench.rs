//! Benchmark full and partial libjpeg-turbo YCbCr decoding against zune-jpeg.
//!
//! Run `cargo run --release --example jpegbench -- FRAMES [REFERENCES]`.
//!
//! Use raw capture files named frame_NNN.jpg. Optional references contain headerless RGB from OpenCV.

use std::time::Instant;

use bluekvm::jpeg::{self, Decoder, Frame, Planes, StripDecoder};

fn cpu_seconds() -> f64 {
    bluekvm::metrics::process_cpu()
}

fn measure(name: &str, frames: &[Vec<u8>], mut decode: impl FnMut(&[u8])) {
    for f in frames.iter().take(10) {
        decode(f); // Warm up the decoder.
    }
    let mut times = Vec::with_capacity(frames.len() * 3);
    let cpu0 = cpu_seconds();
    for _ in 0..3 {
        for f in frames {
            let t = Instant::now();
            decode(f);
            times.push(t.elapsed().as_secs_f64());
        }
    }
    let cpu = (cpu_seconds() - cpu0) / times.len() as f64;
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    let p95 = times[times.len() * 95 / 100];
    println!(
        "{name:<28} {:>6.2} ms/frame (p95 {:>5.2}), CPU {:>5.2} ms/frame = {:.2} cores at 60 fps",
        mean * 1e3,
        p95 * 1e3,
        cpu * 1e3,
        cpu * 60.0
    );
}

fn psnr(a: &[u8], b: &[u8]) -> (f64, u8) {
    let mut sum = 0f64;
    let mut worst = 0u8;
    for (x, y) in a.iter().zip(b) {
        let d = x.abs_diff(*y);
        worst = worst.max(d);
        sum += (d as f64).powi(2);
    }
    let mse = sum / a.len() as f64;
    (if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0f64.powi(2) / mse).log10() }, worst)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = args.get(1).expect("frame directory");
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "jpg"))
        .filter(|p| std::fs::metadata(p).unwrap().len() > 150_000) // A sleeping Mac produces black frames.
        .collect();
    names.sort();
    let frames: Vec<Vec<u8>> = names.iter().map(|p| std::fs::read(p).unwrap()).collect();
    println!(
        "{} frames, {} KB on average",
        frames.len(),
        frames.iter().map(Vec::len).sum::<usize>() / frames.len() / 1024
    );

    let split_ok = frames.iter().filter(|f| jpeg::split(f, 4).is_some()).count();
    println!("four-way split available for {split_ok} of {} frames", frames.len());
    measure("split only", &frames, |f| {
        jpeg::split(f, 4).unwrap();
    });

    let mut one = Decoder::new();
    let mut planes = Planes::empty();
    measure("turbo YUV full frame", &frames, |f| {
        one.decode(f, &mut planes).unwrap();
    });
    for strips in [2, 4, 6] {
        let mut dec = StripDecoder::new(strips);
        let mut last: Option<Frame> = None;
        measure(&format!("turbo YUV {strips} strips"), &frames, |f| {
            last = Some(dec.decode(f, last.take()).unwrap());
        });
    }

    let mut rgba = vec![0u8; 1920 * 1080 * 4];
    measure("zune RGBA full frame", &frames, |f| {
        let opts = zune_jpeg::zune_core::options::DecoderOptions::default()
            .jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::RGBA);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(zune_jpeg::zune_core::bytestream::ZCursor::new(f), opts);
        d.decode_into(&mut rgba).unwrap();
    });
    measure("zune RGBA 4 strips (scope)", &frames, |f| {
        let parts = jpeg::split(f, 4).unwrap();
        let w = parts.width as usize;
        let mut rest: &mut [u8] = &mut rgba;
        std::thread::scope(|s| {
            for strip in &parts.strips {
                let rows = (strip.bottom - strip.top) as usize;
                let (mine, tail) = std::mem::take(&mut rest).split_at_mut(rows * w * 4);
                rest = tail;
                s.spawn(move || {
                    let opts = zune_jpeg::zune_core::options::DecoderOptions::default()
                        .jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::RGBA);
                    let mut d = zune_jpeg::JpegDecoder::new_with_options(
                        zune_jpeg::zune_core::bytestream::ZCursor::new(&strip.jpeg),
                        opts,
                    );
                    d.decode_into(mine).unwrap();
                });
            }
        });
    });

    // Compare against OpenCV.
    let Some(refs) = args.get(2) else { return };
    let mut dec = StripDecoder::new(4);
    let (mut worst_turbo, mut worst_zune) = ((f64::INFINITY, 0u8), (f64::INFINITY, 0u8));
    let mut checked = 0;
    for (name, f) in names.iter().zip(&frames) {
        let reference = std::path::Path::new(refs).join(name.file_stem().unwrap()).with_extension("rgb");
        let Ok(expected) = std::fs::read(&reference) else { continue };
        checked += 1;
        let frame = dec.decode(f, None).unwrap();
        let rgb = jpeg::to_rgb(&frame);
        let p = psnr(&rgb, &expected);
        if p.0 < worst_turbo.0 {
            worst_turbo = p;
        }
        let mut d = zune_jpeg::JpegDecoder::new(zune_jpeg::zune_core::bytestream::ZCursor::new(f));
        let zune = d.decode().unwrap();
        let p = psnr(&zune, &expected);
        if p.0 < worst_zune.0 {
            worst_zune = p;
        }
    }
    println!(
        "cv2.imdecode reference, {checked} frames: turbo YUV strips + shader formula min PSNR {:.1} dB, max difference {}. zune RGB min PSNR {:.1} dB, max difference {}",
        worst_turbo.0, worst_turbo.1, worst_zune.0, worst_zune.1
    );
}
