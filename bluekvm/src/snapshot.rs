//! Save the original JPEG and prepare a clipboard image.
//!
//! Take the JPEG for the displayed frame from the capture worker, then encode the clipboard image off the UI
//! thread.

use std::ffi::{CStr, c_char, c_void};
use std::fs::File;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use crate::jpeg::Decoder;

/// Clipboard image representation.
#[cfg(not(windows))]
const MIME: &CStr = c"image/png";
#[cfg(windows)]
const MIME: &CStr = c"image/bmp";

/// Completed screenshot operation.
pub struct Shot {
    /// Saved path or filesystem error.
    pub file: Result<PathBuf, String>,
    /// Clipboard image or encoding error.
    pub image: Result<Vec<u8>, String>,
}

/// Each capture has a worker. Completed results wait for the main thread.
pub struct Snapshots {
    done: mpsc::Sender<Shot>,
    ready: mpsc::Receiver<Shot>,
}

impl Snapshots {
    pub fn new() -> Snapshots {
        let (done, ready) = mpsc::channel();
        Snapshots { done, ready }
    }

    /// Save a JPEG to the requested directory and wake the viewer on completion.
    pub fn take(&self, jpeg: Vec<u8>, folder: PathBuf, wake: impl FnOnce() + Send + 'static) {
        let done = self.done.clone();
        let started = std::thread::Builder::new().name("shot".into()).spawn(move || {
            let shot = Shot { file: save(&folder, &jpeg), image: image(&jpeg) };
            if done.send(shot).is_ok() {
                wake();
            }
        });
        if let Err(e) = started {
            let _ = self.done.send(Shot { file: Err(e.to_string()), image: Err(e.to_string()) });
        }
    }

    /// Take the next finished screenshot.
    pub fn ready(&self) -> Option<Shot> {
        self.ready.try_recv().ok()
    }
}

impl Default for Snapshots {
    fn default() -> Self {
        Snapshots::new()
    }
}

/// Prefer a bluekvm folder under Pictures, with a fallback when SDL cannot locate it.
pub fn folder() -> PathBuf {
    let pictures = sdl3::filesystem::get_user_folder(sdl3::filesystem::Folder::PICTURES)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| {
            let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            std::env::var_os(home).map(PathBuf::from).unwrap_or_default().join("Pictures")
        });
    pictures.join("bluekvm")
}

/// Use a timestamp without colons for Windows compatibility.
fn name(date: &str, (h, m, s): (i32, i32, i32), n: u32) -> String {
    let stem = format!("Mac {date} {h:02}-{m:02}-{s:02}");
    if n > 1 { format!("{stem} ({n}).jpg") } else { format!("{stem}.jpg") }
}

/// Save unmodified JPEG bytes to a new file and return its path.
fn save(folder: &Path, jpeg: &[u8]) -> Result<PathBuf, String> {
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(folder).map_err(|e| failed(folder, e))?;
    let ((h, m, s, _), date) = crate::logger::local_time();
    for n in 1..100 {
        let path = folder.join(name(&date, (h, m, s), n));
        // Use exclusive creation to avoid overwriting shots taken within one second.
        match File::options().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                return match file.write_all(jpeg) {
                    Ok(()) => Ok(path),
                    Err(e) => {
                        let _ = std::fs::remove_file(&path);
                        Err(failed(&path, e))
                    }
                };
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(failed(&path, e)),
        }
    }
    Err("too many screenshots in one second".into())
}

/// Encode PNG for the clipboard or BMP on Windows.
fn image(jpeg: &[u8]) -> Result<Vec<u8>, String> {
    let (width, height, rgb) = Decoder::new().rgb(jpeg)?;
    #[cfg(windows)]
    return Ok(bmp(width, height, &rgb));
    #[cfg(not(windows))]
    return png(width, height, &rgb);
}

/// Favor fast PNG encoding for interactive use.
#[cfg(any(not(windows), test))]
fn png(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgb).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// Build the 24-bit bottom-up BMP required by Windows DIB clipboard handling.
#[cfg(any(windows, test))]
fn bmp(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    const HEADERS: usize = 14 + 40; // File header and bitmap information header.
    let (w, h) = (width as usize, height as usize);
    let row = (w * 3).next_multiple_of(4);
    let pixels = row * h;
    let mut out = Vec::with_capacity(HEADERS + pixels);
    out.extend_from_slice(b"BM");
    for v in [(HEADERS + pixels) as u32, 0, HEADERS as u32, 40, width, height] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes()); // Plane count.
    out.extend_from_slice(&24u16.to_le_bytes()); // Bits per pixel.
    // Uncompressed pixels at 72 DPI with no palette.
    for v in [0, pixels as u32, 2835, 2835, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for line in rgb.chunks_exact(w * 3).rev() {
        let start = out.len();
        out.extend(line.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [b, g, r]));
        out.resize(start + row, 0);
    }
    out
}

/// Publish the screenshot on the main thread.
pub fn copy(image: Vec<u8>) -> Result<(), String> {
    unsafe extern "C" fn data(userdata: *mut c_void, _mime: *const c_char, size: *mut usize) -> *const c_void {
        let image = unsafe { &*(userdata as *const Vec<u8>) };
        unsafe { *size = image.len() };
        image.as_ptr().cast()
    }
    unsafe extern "C" fn cleanup(userdata: *mut c_void) {
        drop(unsafe { Box::from_raw(userdata as *mut Vec<u8>) });
    }
    let userdata = Box::into_raw(Box::new(image)).cast();
    let mimes = [MIME.as_ptr()];
    // SDL assumes ownership and invokes cleanup even if publication fails.
    let copied = unsafe {
        sdl3::sys::clipboard::SDL_SetClipboardData(Some(data), Some(cleanup), userdata, mimes.as_ptr(), mimes.len())
    };
    if copied { Ok(()) } else { Err(sdl3::get_error().to_string()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use turbojpeg_sys as tj;

    /// Test gradient across both axes.
    fn picture(width: u32, height: u32) -> Vec<u8> {
        let mut rgb = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgb.extend([(x * 255 / width) as u8, (y * 255 / height) as u8, 128]);
            }
        }
        rgb
    }

    /// Encode a 4:2:2 JPEG matching the reference card.
    fn jpeg(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
        unsafe {
            let h = tj::tj3Init(tj::TJINIT_TJINIT_COMPRESS as i32);
            tj::tj3Set(h, tj::TJPARAM_TJPARAM_QUALITY as i32, 95);
            tj::tj3Set(h, tj::TJPARAM_TJPARAM_SUBSAMP as i32, tj::TJSAMP_TJSAMP_422);
            let (mut buf, mut size) = (std::ptr::null_mut(), 0);
            let (w, hh) = (width as i32, height as i32);
            assert_eq!(tj::tj3Compress8(h, rgb.as_ptr(), w, w * 3, hh, tj::TJPF_TJPF_RGB, &mut buf, &mut size), 0);
            let out = std::slice::from_raw_parts(buf, size as usize).to_vec();
            tj::tj3Free(buf.cast());
            tj::tj3Destroy(h);
            out
        }
    }

    #[test]
    fn png_is_the_frame() {
        let (width, height) = (64, 40);
        let rgb = picture(width, height);
        let png = png(width, height, &Decoder::new().rgb(&jpeg(width, height, &rgb)).unwrap().2).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut out = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut out).unwrap();
        assert_eq!((info.width, info.height, info.color_type), (width, height, png::ColorType::Rgb));
        // Allow small differences from lossy JPEG compression.
        let worst = rgb.iter().zip(&out).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= 12, "pixel difference {worst}");
    }

    #[test]
    fn bmp_for_windows() {
        // A three-pixel row takes nine bytes plus three padding bytes.
        let rgb = [[1, 2, 3], [4, 5, 6], [7, 8, 9], [10, 11, 12], [13, 14, 15], [16, 17, 18]].concat();
        let bmp = bmp(3, 2, &rgb);
        assert_eq!(bmp.len(), 54 + 2 * 12);
        assert_eq!(&bmp[..2], b"BM");
        let u32_at = |at: usize| u32::from_le_bytes(bmp[at..at + 4].try_into().unwrap());
        assert_eq!((u32_at(2), u32_at(10), u32_at(14)), (78, 54, 40), "file size, pixel offset and header");
        assert_eq!((u32_at(18), u32_at(22), u32_at(34)), (3, 2, 24), "width, height and pixel size");
        // Start with the bottom row in blue, green, red byte order.
        assert_eq!(&bmp[54..66], &[12, 11, 10, 15, 14, 13, 18, 17, 16, 0, 0, 0]);
        assert_eq!(&bmp[66..69], &[3, 2, 1]);
    }

    #[test]
    fn names_never_overwrite() {
        assert_eq!(name("2026-11-04", (4, 5, 6), 1), "Mac 2026-11-04 04-05-06.jpg");
        assert_eq!(name("2026-11-04", (23, 59, 0), 2), "Mac 2026-11-04 23-59-00 (2).jpg");
        let folder = std::env::temp_dir().join(format!("bluekvm-snapshot-test-{}", std::process::id()));
        let first = save(&folder, b"first").unwrap();
        let second = save(&folder, b"second").unwrap();
        assert_ne!(first, second, "Second screenshot within the same second gets a new file");
        assert_eq!(std::fs::read(&first).unwrap(), b"first");
        assert_eq!(std::fs::read(&second).unwrap(), b"second");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn broken_frame_is_an_error() {
        let shot = Snapshots::new();
        let folder = std::env::temp_dir().join(format!("bluekvm-snapshot-broken-{}", std::process::id()));
        let (wake, woken) = mpsc::channel();
        shot.take(b"not a jpeg".to_vec(), folder.clone(), move || wake.send(()).unwrap());
        woken.recv_timeout(std::time::Duration::from_secs(5)).expect("Screenshot ready");
        let done = shot.ready().expect("Screenshot delivered to window");
        assert!(done.image.is_err(), "Corrupt frame produces no image");
        assert!(done.file.is_ok(), "Original frame saved unchanged");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
