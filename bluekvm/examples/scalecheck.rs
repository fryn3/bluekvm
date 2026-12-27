//! Headless GPU test. Decode to YCbCr, convert and scale into the destination texture.
//!
//! Run `cargo run --release --example scalecheck -- FRAMES REFERENCES`.
//!
//! The frame_NNN-WxH.rgb references use OpenCV area downsampling or cubic upsampling.

use bluekvm::jpeg::StripDecoder;
use bluekvm::render::{VideoPipeline, View, copy_out, read_rgb, write_ppm};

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
    let (frames, refs) = (&args[1], &args[2]);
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
    let mut pipeline = VideoPipeline::new(&device, format);
    let mut decoder = StripDecoder::new(4);

    let mut names: Vec<String> = std::fs::read_dir(refs)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.contains('-') && n.ends_with(".rgb"))
        .collect();
    names.sort();
    let mut worst: std::collections::BTreeMap<String, (f64, u8)> = Default::default();
    for name in &names {
        // frame_000-1440x810.rgb
        let (stem, size) = name.trim_end_matches(".rgb").split_once('-').unwrap();
        let (w, h) = size.split_once('x').map(|(w, h)| (w.parse::<u32>().unwrap(), h.parse::<u32>().unwrap())).unwrap();
        let jpeg = std::fs::read(format!("{frames}/{stem}.jpg")).unwrap();
        let expected = std::fs::read(format!("{refs}/{name}")).unwrap();
        let frame = decoder.decode(&jpeg, None).unwrap();
        assert!(pipeline.upload(&device, &queue, &frame));
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("check"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        pipeline.convert(&mut encoder);
        let view = View { x: 0, y: 0, w, h };
        assert!(pipeline.prepare(&queue, view, 1.0));
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scale"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::RED), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pipeline.draw(&mut pass, view, (w, h));
        }
        let (buffer, bpr) = copy_out(&device, &mut encoder, &target, (w, h));
        queue.submit([encoder.finish()]);
        let rgb = read_rgb(&device, &buffer, bpr, (w, h), false).unwrap();
        let p = psnr(&rgb, &expected);
        println!("{name}: PSNR {:.1} dB, max difference {}", p.0, p.1);
        let e = worst.entry(size.to_string()).or_insert((f64::INFINITY, 0));
        *e = (e.0.min(p.0), e.1.max(p.1));
        if std::env::var_os("SAVE").is_some() {
            let _ = write_ppm(std::path::Path::new(&format!("{refs}/{stem}-{size}.gpu.ppm")), (w, h), &rgb);
        }
    }
    for (size, (p, d)) in worst {
        println!("summary {size}: min PSNR {p:.1} dB, max difference {d}");
    }
}
