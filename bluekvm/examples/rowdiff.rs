//! Compare compressed MCU rows across consecutive frames using the card's JPEG restart markers.
//!
//! Run `cargo run --release --example rowdiff -- FRAMES...` or supply `--trace` for per-frame data.
//!
//! Use consecutive frame_NNNN.jpg files. Compare each frame with its predecessor and with the frame four
//! captures back.

use bluekvm::jpeg;
use std::path::{Path, PathBuf};

/// Include the JPEG header in every row comparison so table changes invalidate all rows.
fn rows(frame: &[u8]) -> Option<Vec<Vec<u8>>> {
    let layout = jpeg::layout(frame)?;
    Some((0..layout.rows.len()).map(|r| layout.strip(frame, r..r + 1).jpeg).collect())
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn report(name: &str, frames: &[Vec<Vec<u8>>], step: usize) {
    let mut shares = Vec::new();
    let mut runs_total = 0usize;
    let mut same = 0usize;
    for pair in (step..frames.len()).map(|i| (&frames[i - step], &frames[i])) {
        let (a, b) = pair;
        if a.len() != b.len() {
            shares.push(1.0);
            continue;
        }
        let changed: Vec<bool> = a.iter().zip(b).map(|(x, y)| x != y).collect();
        let n = changed.iter().filter(|c| **c).count();
        if n == 0 {
            same += 1;
        }
        runs_total += changed.windows(2).filter(|w| w[1] && !w[0]).count() + changed[0] as usize;
        shares.push(n as f64 / changed.len() as f64);
    }
    let count = shares.len();
    let mean = shares.iter().sum::<f64>() / count as f64;
    let (p50, p90, max) = (percentile(&mut shares, 0.5), percentile(&mut shares, 0.9), percentile(&mut shares, 1.0));
    println!(
        "{name:<12} step {step}: {count} pairs, MCU rows changed {:>5.1}% on average (median {:>5.1}, p90 {:>5.1}, max {:>5.1}), {:.1} contiguous runs per frame, {same} unchanged frames",
        mean * 100.0,
        p50 * 100.0,
        p90 * 100.0,
        max * 100.0,
        runs_total as f64 / count as f64,
    );
}

/// Use the viewer's decode plan. Skipped frames still update the history.
fn schedule(jpegs: &[Vec<u8>], every: usize, rows: usize) -> Vec<usize> {
    let mut changes = jpeg::Changes::new();
    let mut counts = Vec::new();
    for (i, jpeg) in jpegs.iter().enumerate() {
        changes.push(jpeg);
        if i % every == 0 {
            counts.push(match changes.take() {
                jpeg::Update::Nothing => 0,
                jpeg::Update::Full => rows,
                jpeg::Update::Rows(ranges) => ranges.iter().map(|r| r.len()).sum(),
            });
        }
    }
    counts
}

fn plan(counts: &[usize], rows: usize, every: usize) {
    // Exclude the first four frames while history fills.
    let counts = &counts[4usize.div_ceil(every)..];
    let empty = counts.iter().filter(|&&n| n == 0).count();
    let mut shares: Vec<f64> = counts.iter().map(|&n| n as f64 / rows as f64).collect();
    let count = shares.len();
    let mean = shares.iter().sum::<f64>() / count as f64;
    let (p50, p90, max) = (percentile(&mut shares, 0.5), percentile(&mut shares, 0.9), percentile(&mut shares, 1.0));
    println!(
        "    decode interval {every}: average rows {:>5.1}% (median {:>5.1}, p90 {:>5.1}, max {:>5.1}), {empty} of {count} frames with no new rows",
        mean * 100.0,
        p50 * 100.0,
        p90 * 100.0,
        max * 100.0
    );
}

fn trace(frames: &[Vec<Vec<u8>>], counts: &[usize]) {
    println!("frame,rows,vs_previous,vs_four_back,scheduled");
    for (i, (frame, count)) in frames.iter().zip(counts).enumerate() {
        let diff = |step| {
            i.checked_sub(step)
                .map_or_else(String::new, |j| frame.iter().zip(&frames[j]).filter(|(a, b)| a != b).count().to_string())
        };
        println!("{i},{},{},{},{count}", frame.len(), diff(1), diff(4));
    }
}

fn analyze(dir: &Path, csv: bool) -> Result<(), Box<dyn std::error::Error>> {
    let mut names =
        std::fs::read_dir(dir)?.map(|entry| entry.map(|e| e.path())).collect::<Result<Vec<PathBuf>, _>>()?;
    names.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")));
    names.sort();
    if names.len() < 5 {
        return Err("Expected at least five consecutive .jpg frames".into());
    }
    let jpegs = names.iter().map(std::fs::read).collect::<Result<Vec<_>, _>>()?;
    let frames = jpegs
        .iter()
        .map(|f| rows(f))
        .collect::<Option<Vec<_>>>()
        .ok_or("Expected consecutive JPEGs with a restart marker after every MCU")?;
    let n = frames[0].len();
    if frames.iter().any(|f| f.len() != n) {
        return Err("MCU row count changed. Split the recording into separate clips.".into());
    }
    if csv {
        trace(&frames, &schedule(&jpegs, 1, n));
        return Ok(());
    }
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    println!("{name}: {n} MCU rows per frame");
    report(&name, &frames, 1);
    report(&name, &frames, 4);
    for every in [1, 2, 4] {
        plan(&schedule(&jpegs, every, n), n, every);
    }
    drop(frames);
    dither(&jpegs);
    for every in [1, 4] {
        replay(&jpegs, every);
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1).peekable();
    let csv = args.next_if(|a| a == "--trace").is_some();
    if args.len() == 0 || (csv && args.len() != 1) {
        return Err("rowdiff DIR... | rowdiff --trace DIR".into());
    }
    for dir in args {
        analyze(Path::new(&dir), csv)?;
    }
    Ok(())
}

/// Measure dithering and other variation between fully decoded frames.
fn dither(jpegs: &[Vec<u8>]) {
    let mut decoder = jpeg::StripDecoder::new(4);
    let (mut worst, mut most) = (0u8, 0usize);
    let mut last: Option<jpeg::Frame> = None;
    for f in jpegs.iter().take(60) {
        let frame = decoder.decode(f, None).unwrap();
        if let Some(prev) = &last {
            let mut n = 0usize;
            for (a, b) in prev.strips.iter().zip(&frame.strips) {
                for d in a.y.iter().zip(&b.y).map(|(x, y)| x.abs_diff(*y)) {
                    worst = worst.max(d);
                    n += (d > 24) as usize;
                }
            }
            most = most.max(n);
        }
        last = Some(frame);
    }
    println!("    adjacent full frames: max difference {worst}, at most {most} pixels per frame over 24 levels");
}

/// Update the simulated window's luma plane using only changed rows, then compare it with a full decode.
fn replay(jpegs: &[Vec<u8>], every: usize) {
    let mut changes = jpeg::Changes::new();
    let mut decoder = jpeg::StripDecoder::new(4);
    let mut whole = jpeg::StripDecoder::new(4);
    let mut window: Vec<u8> = Vec::new();
    let (mut width, mut worst, mut stale_frames, mut decoded, mut rows_px) = (0usize, 0u8, 0usize, 0usize, 0usize);
    let mut most_stale = 0usize;
    let mut time = std::time::Duration::ZERO;
    for (k, f) in jpegs.iter().enumerate() {
        changes.push(f);
        if k % every != 0 {
            continue;
        }
        let update = changes.take();
        let started = std::time::Instant::now();
        let frame = match (&update, changes.layout()) {
            (jpeg::Update::Nothing, _) => None,
            (jpeg::Update::Rows(rows), Some(layout)) => Some(decoder.decode_rows(f, layout, rows, None).unwrap()),
            _ => Some(decoder.decode(f, None).unwrap()),
        };
        time += started.elapsed();
        if let Some(frame) = frame {
            decoded += 1;
            width = frame.width as usize;
            window.resize(width * frame.height as usize, 0);
            for s in &frame.strips {
                window[s.top as usize * width..s.bottom as usize * width].copy_from_slice(&s.y);
                rows_px += (s.bottom - s.top) as usize;
            }
        }
        let truth = whole.decode(f, None).unwrap();
        let mut diff = 0u8;
        let mut stale = 0;
        for s in &truth.strips {
            for (a, b) in window[s.top as usize * width..s.bottom as usize * width].iter().zip(&s.y) {
                let d = a.abs_diff(*b);
                diff = diff.max(d);
                stale += (d > 24) as usize;
            }
        }
        worst = worst.max(diff);
        most_stale = most_stale.max(stale);
        // A pending row can arrive up to three frames later. Count visible differences as they occur.
        stale_frames += (stale > window.len() / 1000) as usize;
    }
    let height = window.len() / width.max(1);
    println!(
        "    replay interval {every}: {decoded} frames decoded, {:.1}% of full rows, {:.2} ms per decoded frame, {stale_frames} frames with >0.1% of pixels visibly different, max difference {worst},\n         at most {most_stale} pixels over 24 levels",
        rows_px as f64 / (decoded.max(1) * height.max(1)) as f64 * 100.0,
        time.as_secs_f64() * 1e3 / decoded.max(1) as f64,
    );
}
