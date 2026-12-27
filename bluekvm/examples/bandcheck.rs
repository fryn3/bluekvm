//! Headless GPU check. Compare partial redraws with full-frame scaling.
//!
//!     cargo run --release --example bandcheck
//!
//! Start with 1920 × 1080 4:2:0 noise, then change one to three 16-pixel MCU rows per frame.

use bluekvm::jpeg::{Chroma, Frame, Planes};
use bluekvm::render::{Drawn, VideoPipeline, View, copy_out, read_rgb};

const W: u32 = 1920;
const H: u32 = 1080;
const MCU: u32 = 16;

/// Reproducible pseudorandom input.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn fill(&mut self, buf: &mut [u8]) {
        for b in buf {
            *b = self.next() as u8;
        }
    }
}

/// Complete Y, Cb and Cr planes.
struct Image {
    y: Vec<u8>,
    cb: Vec<u8>,
    cr: Vec<u8>,
}

const CHROMA: Chroma = Chroma::Planes { x: 2, y: 2 };

impl Image {
    fn strip(&self, top: u32, bottom: u32) -> Planes {
        let (cw, _) = CHROMA.plane(W, H);
        let y = self.y[(top * W) as usize..(bottom * W) as usize].to_vec();
        let c = |p: &[u8]| p[(top / 2 * cw) as usize..(bottom / 2 * cw) as usize].to_vec();
        Planes { top, bottom, y, cb: c(&self.cb), cr: c(&self.cr) }
    }

    fn frame(&self, rows: &[(u32, u32)], full: bool) -> Frame {
        let strips = rows.iter().map(|&(t, b)| self.strip(t, b)).collect();
        Frame { width: W, height: H, chroma: CHROMA, strips, full }
    }
}

fn target(device: &wgpu::Device, (w, h): (u32, u32)) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("check"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

/// Upload, convert to RGB and draw into the target via `redraw`. Read back the RGB image.
#[allow(clippy::too_many_arguments)]
fn draw(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &mut VideoPipeline,
    frame: &Frame,
    target: &(wgpu::Texture, wgpu::TextureView),
    size: (u32, u32),
    view: View,
    drawn: &mut Option<Drawn>,
) -> Vec<u8> {
    assert!(pipeline.upload(device, queue, frame));
    let mut encoder = device.create_command_encoder(&Default::default());
    pipeline.convert(&mut encoder);
    assert!(pipeline.prepare(queue, view, 1.0));
    pipeline.redraw(&mut encoder, &target.1, size, view, 1.0, drawn);
    let (buffer, bpr) = copy_out(device, &mut encoder, &target.0, size);
    queue.submit([encoder.finish()]);
    read_rgb(device, &buffer, bpr, size, false).expect("image")
}

fn main() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .expect("GPU");
    println!("GPU: {}", adapter.get_info().name);
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let cases = [
        ("full screen, sharp", (2880, 1800), View { x: 0, y: 90, w: 2880, h: 1620 }, true),
        ("full screen, efficient", (2880, 1800), View { x: 0, y: 90, w: 2880, h: 1620 }, false),
        ("window smaller than frame", (1500, 900), View { x: 30, y: 20, w: 1440, h: 810 }, true),
        ("1:1", (1920, 1080), View { x: 0, y: 0, w: 1920, h: 1080 }, true),
        ("fractional scaling", (2100, 1200), View { x: 3, y: 7, w: 2053, h: 1155 }, true),
    ];
    let mut failed = false;
    for (name, size, view, sharp) in cases {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let (cw, ch) = CHROMA.plane(W, H);
        let mut image =
            Image { y: vec![0; (W * H) as usize], cb: vec![0; (cw * ch) as usize], cr: vec![0; (cw * ch) as usize] };
        rng.fill(&mut image.y);
        rng.fill(&mut image.cb);
        rng.fill(&mut image.cr);
        let mut bands = VideoPipeline::new(&device, format);
        let mut whole = VideoPipeline::new(&device, format);
        bands.sharp = sharp;
        whole.sharp = sharp;
        let (band_target, whole_target) = (target(&device, size), target(&device, size));
        let mut drawn = None;
        draw(&device, &queue, &mut bands, &image.frame(&[(0, H)], true), &band_target, size, view, &mut drawn);
        let mut worst = 0u8;
        for step in 0..40 {
            // Change one to three MCU rows, including edge cases.
            let mut rows = Vec::new();
            for _ in 0..1 + rng.next() % 3 {
                let mcu = match step % 7 {
                    0 => 0,
                    1 => H / MCU - 1,
                    _ => (rng.next() % (H as u64 / MCU as u64)) as u32,
                };
                let (top, bottom) = (mcu * MCU, (mcu + 1) * MCU);
                let (cw, _) = CHROMA.plane(W, H);
                rng.fill(&mut image.y[(top * W) as usize..(bottom * W) as usize]);
                rng.fill(&mut image.cb[(top / 2 * cw) as usize..(bottom / 2 * cw) as usize]);
                rng.fill(&mut image.cr[(top / 2 * cw) as usize..(bottom / 2 * cw) as usize]);
                rows.push((top, bottom));
            }
            let got =
                draw(&device, &queue, &mut bands, &image.frame(&rows, false), &band_target, size, view, &mut drawn);
            let mut fresh = None;
            let expected =
                draw(&device, &queue, &mut whole, &image.frame(&[(0, H)], true), &whole_target, size, view, &mut fresh);
            let diff = got.iter().zip(&expected).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            if diff > 0 {
                let first = got.iter().zip(&expected).position(|(a, b)| a != b).unwrap() / 3;
                println!(
                    "  step {step}, rows {rows:?}: difference {diff}, first at ({}, {})",
                    first as u32 % size.0,
                    first as u32 / size.0
                );
            }
            worst = worst.max(diff);
        }
        println!("{name}: maximum difference from full redraw {worst}");
        failed |= worst > 0;
    }
    if failed {
        std::process::exit(1);
    }
}
