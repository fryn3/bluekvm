//! Split compatible MJPEG frames at restart markers and decode strips with libjpeg-turbo.
//!
//! The reference card uses DRI = 1 and 120 MCUs per 1080p row. Each aligned row can be decoded independently.

use std::collections::VecDeque;
use std::ffi::CStr;
use std::ops::Range;
use std::ptr;

use turbojpeg_sys as tj;

const SOI: [u8; 2] = [0xFF, 0xD8];
const EOI: [u8; 2] = [0xFF, 0xD9];
const RST7: [u8; 2] = [0xFF, 0xD7];

/// Standalone JPEG for a vertical range of pixels.
pub struct Strip {
    pub jpeg: Vec<u8>,
    pub top: u32,
    pub bottom: u32,
}

/// JPEG frame divided into strips.
pub struct Split {
    pub width: u32,
    pub height: u32,
    pub strips: Vec<Strip>,
}

/// Locate scan byte ranges for individual MCU rows between RST7 markers.
pub struct Layout {
    pub width: u32,
    pub height: u32,
    /// MCU row height in pixels, eight for 4:2:2.
    pub mcu_h: u32,
    /// Height field in the SOF0 header.
    sof: usize,
    /// Scan data offset after the JPEG tables.
    scan: usize,
    /// Row bytes excluding the trailing RST7.
    pub rows: Vec<Range<usize>>,
}

/// Fall back to whole-frame decoding if row boundaries are unsuitable.
///
/// Require a single baseline scan, DRI = 1 and a multiple of eight MCUs per row. Vertical chroma subsampling
/// would introduce seams at strip edges. With 4:2:2 only horizontal interpolation is needed. Byte stuffing
/// prevents FF D7 from appearing inside entropy data.
pub fn layout(jpeg: &[u8]) -> Option<Layout> {
    if !jpeg.starts_with(&SOI) || !jpeg.ends_with(&EOI) {
        return None;
    }
    let mut i = 2;
    let mut sof = None; // Offset of the frame height.
    let (mut precision, mut count, mut width, mut height) = (0, 0, 0u32, 0u32);
    let mut factors: Vec<(u8, u8)> = Vec::new();
    let mut dri = 0;
    let (scan, in_scan) = loop {
        if i + 4 > jpeg.len() || jpeg[i] != 0xFF {
            return None;
        }
        let marker = jpeg[i + 1];
        if marker == 0xFF {
            i += 1; // Marker fill byte.
            continue;
        }
        let length = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        let segment = jpeg.get(i + 4..i + 2 + length)?;
        match marker {
            0xC0 => {
                // SOF0 contains precision, dimensions, component count and three bytes per component.
                if segment.len() < 6 {
                    return None;
                }
                sof = Some(i + 5);
                precision = segment[0];
                height = u16::from_be_bytes([segment[1], segment[2]]) as u32;
                width = u16::from_be_bytes([segment[3], segment[4]]) as u32;
                count = segment[5];
                factors = segment
                    .get(6..6 + 3 * count as usize)?
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|c| (c[1] >> 4, c[1] & 15))
                    .collect();
            }
            // Reject progressive or arithmetic coding and misplaced markers.
            0xC1..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xD0..=0xD9 | 0x01 => {
                return None;
            }
            0xDD => dri = u16::from_be_bytes([*segment.first()?, *segment.get(1)?]),
            0xDA => break (i + 2 + length, *segment.first()?), // Scan data follows SOS.
            _ => {}
        }
        i += 2 + length;
    };
    if sof.is_none() || precision != 8 || dri != 1 || in_scan != count || width == 0 || height == 0 {
        return None;
    }
    let (mcu_w, mcu_h) = if count == 1 {
        (8, 8) // A single-component scan uses one 8 × 8 block per MCU.
    } else {
        let h = factors.iter().map(|f| f.0).max()? as u32;
        let v = factors.iter().map(|f| f.1).max()? as u32;
        if factors.iter().any(|&(x, y)| x == 0 || y == 0 || y as u32 != v) {
            return None;
        }
        (8 * h, 8 * v)
    };
    let per_row = width.div_ceil(mcu_w) as usize;
    let rows = height.div_ceil(mcu_h) as usize;
    if !per_row.is_multiple_of(8) {
        return None;
    }
    let end = jpeg.len() - 2;
    if scan >= end {
        return None;
    }
    let rst7: Vec<usize> = memchr::memmem::find_iter(&jpeg[scan..end], &RST7).map(|p| p + scan).collect();
    if rst7.len() != (per_row * rows - 1) / 8 {
        return None; // Missing restart markers indicate a damaged frame.
    }
    // Each row ends with RST7 except the final row.
    let rows = (0..rows)
        .map(|r| {
            let start = if r == 0 { scan } else { rst7[per_row * r / 8 - 1] + 2 };
            let stop = if r + 1 == rows { end } else { rst7[per_row * (r + 1) / 8 - 1] };
            start..stop
        })
        .collect();
    Some(Layout { width, height, mcu_h, sof: sof?, scan, rows })
}

impl Layout {
    /// Copy the frame header with the new height, append the selected scan data and terminate the JPEG.
    pub fn strip(&self, jpeg: &[u8], rows: Range<usize>) -> Strip {
        let top = rows.start as u32 * self.mcu_h;
        let bottom = self.height.min(rows.end as u32 * self.mcu_h);
        let data = &jpeg[self.rows[rows.start].start..self.rows[rows.end - 1].end];
        let mut strip = Vec::with_capacity(self.scan + data.len() + 2);
        strip.extend_from_slice(&jpeg[..self.scan]);
        strip[self.sof..self.sof + 2].copy_from_slice(&((bottom - top) as u16).to_be_bytes());
        strip.extend_from_slice(data);
        strip.extend_from_slice(&EOI);
        Strip { jpeg: strip, top, bottom }
    }

    /// All bytes preceding scan data, including tables, dimensions and sampling factors.
    fn header<'a>(&self, jpeg: &'a [u8]) -> &'a [u8] {
        &jpeg[..self.scan]
    }
}

/// Split a compatible JPEG into independently decodable images.
pub fn split(jpeg: &[u8], strips: usize) -> Option<Split> {
    if strips < 2 {
        return None;
    }
    let layout = layout(jpeg)?;
    let rows = layout.rows.len();
    if rows < strips {
        return None;
    }
    let bounds: Vec<usize> = (0..=strips).map(|s| (s * rows + strips / 2) / strips).collect();
    let strips = bounds.windows(2).map(|b| layout.strip(jpeg, b[0]..b[1])).collect();
    Some(Split { width: layout.width, height: layout.height, strips })
}

/// Decoding work selected by the change tracker.
#[derive(Debug, PartialEq)]
pub enum Update {
    /// Skip decode and presentation.
    Nothing,
    /// Refresh the entire frame.
    Full,
    /// Decode the selected MCU rows.
    Rows(Vec<Range<usize>>),
}

/// Compare each row with the same phase of the temporal dithering cycle.
const PHASES: usize = 4;

/// A static Mac desktop can differ on nearly every row of adjacent frames. The measured pattern repeats every
/// four frames. Compare each compressed row with the corresponding phase and keep decoding for three extra
/// frames so a one-frame flash cannot linger. Preserve dirty rows across skipped presentations.
///
/// A genuine animation with precisely the same period can appear frozen in one phase.
pub struct Changes {
    /// JPEG history with row boundaries, oldest first.
    past: VecDeque<(Vec<u8>, Option<Layout>)>,
    /// Remaining refreshes per row.
    left: Vec<u8>,
    /// Rows pending the next decode.
    pending: Vec<bool>,
    /// Force a full refresh on the next decode.
    full: bool,
    /// Whether the last two frames were byte-identical.
    same: bool,
}

impl Default for Changes {
    fn default() -> Self {
        Changes::new()
    }
}

impl Changes {
    pub fn new() -> Changes {
        Changes {
            past: VecDeque::with_capacity(PHASES),
            left: Vec::new(),
            pending: Vec::new(),
            full: true,
            same: false,
        }
    }

    /// Track new rows on every incoming frame.
    pub fn push(&mut self, jpeg: &[u8]) {
        self.same = self.past.back().is_some_and(|(last, _)| last.as_slice() == jpeg);
        let layout = layout(jpeg);
        let old = if self.past.len() == PHASES { self.past.pop_front() } else { None };
        match (&layout, &old) {
            (Some(new), Some((old_jpeg, Some(old))))
                if new.rows.len() == self.left.len()
                    && old.rows.len() == new.rows.len()
                    && old.header(old_jpeg) == new.header(jpeg) =>
            {
                for (r, (a, b)) in old.rows.iter().zip(&new.rows).enumerate() {
                    if old_jpeg[a.clone()] != jpeg[b.clone()] {
                        self.left[r] = PHASES as u8;
                    }
                }
            }
            (Some(new), _) => {
                // Reset comparisons on startup or a header change.
                let rows = new.rows.len();
                if self.left.len() != rows {
                    self.full = true;
                }
                self.left = vec![PHASES as u8; rows];
                self.pending.resize(rows, false);
            }
            (None, _) => {
                // Without safe boundaries decode only byte-distinct whole frames.
                self.left.clear();
                self.pending.clear();
                self.full |= !self.same;
            }
        }
        for (left, pending) in self.left.iter_mut().zip(&mut self.pending) {
            if *left > 0 {
                *pending = true;
                *left -= 1;
            }
        }
        let mut buf = old.map(|(b, _)| b).unwrap_or_default();
        buf.clear();
        buf.extend_from_slice(jpeg);
        self.past.push_back((buf, layout));
    }

    /// Identical consecutive frames can indicate a sleeping display.
    pub fn same(&self) -> bool {
        self.same
    }

    /// Row layout for the newest frame, if splittable.
    pub fn layout(&self) -> Option<&Layout> {
        self.past.back().and_then(|(_, l)| l.as_ref())
    }

    /// Consume the current decode plan and clear scheduled work.
    pub fn take(&mut self) -> Update {
        let full = std::mem::take(&mut self.full);
        let mut runs: Vec<Range<usize>> = Vec::new();
        for (r, pending) in self.pending.iter_mut().enumerate() {
            if std::mem::take(pending) {
                match runs.last_mut() {
                    Some(run) if run.end == r => run.end = r + 1,
                    _ => runs.push(r..r + 1),
                }
            }
        }
        let rows = self.pending.len();
        if full || runs.first().is_some_and(|r| *r == (0..rows)) {
            Update::Full
        } else if runs.is_empty() {
            Update::Nothing
        } else {
            Update::Rows(runs)
        }
    }

    /// Force a complete redraw after an image loss or decoder error.
    pub fn want_full(&mut self) {
        self.full = true;
    }

    /// Drop comparison history after a pause in frame consumption.
    pub fn reset(&mut self) {
        self.past.clear();
        self.full = true;
    }
}

/// Horizontal and vertical chroma reduction relative to luma.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chroma {
    Gray,
    Planes { x: u32, y: u32 },
}

/// Decoded strips contain Y, Cb and Cr planes or just Y for grayscale.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub chroma: Chroma,
    pub strips: Vec<Planes>,
    /// True when the strips cover the entire frame.
    pub full: bool,
}

/// Tightly packed rows for a single strip.
pub struct Planes {
    pub top: u32,
    pub bottom: u32,
    pub y: Vec<u8>,
    pub cb: Vec<u8>,
    pub cr: Vec<u8>,
}

impl Chroma {
    fn from_tj(subsamp: i32) -> Option<Chroma> {
        Some(match subsamp {
            tj::TJSAMP_TJSAMP_444 => Chroma::Planes { x: 1, y: 1 },
            tj::TJSAMP_TJSAMP_422 => Chroma::Planes { x: 2, y: 1 },
            tj::TJSAMP_TJSAMP_420 => Chroma::Planes { x: 2, y: 2 },
            tj::TJSAMP_TJSAMP_440 => Chroma::Planes { x: 1, y: 2 },
            tj::TJSAMP_TJSAMP_411 => Chroma::Planes { x: 4, y: 1 },
            tj::TJSAMP_TJSAMP_441 => Chroma::Planes { x: 1, y: 4 },
            tj::TJSAMP_TJSAMP_GRAY => Chroma::Gray,
            _ => return None,
        })
    }

    /// Chroma plane dimensions for the given image.
    pub fn plane(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Chroma::Gray => (0, 0),
            Chroma::Planes { x, y } => (width.div_ceil(x), height.div_ceil(y)),
        }
    }
}

/// One TurboJPEG handle per worker because concurrent access is unsafe.
pub struct Decoder {
    handle: tj::tjhandle,
}

// A handle can change owner as long as only one thread uses it at a time.
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Decoder {
        let handle = unsafe { tj::tj3Init(tj::TJINIT_TJINIT_DECOMPRESS as i32) };
        assert!(!handle.is_null(), "tj3Init failed to create a decoder");
        Decoder { handle }
    }

    /// Decode to reusable YCbCr buffers without RGB conversion.
    pub fn decode(&mut self, jpeg: &[u8], planes: &mut Planes) -> Result<(u32, u32, Chroma), String> {
        let h = self.handle;
        unsafe {
            if tj::tj3DecompressHeader(h, jpeg.as_ptr(), jpeg.len() as _) != 0 {
                return Err(self.error());
            }
            let width = tj::tj3Get(h, tj::TJPARAM_TJPARAM_JPEGWIDTH as i32);
            let height = tj::tj3Get(h, tj::TJPARAM_TJPARAM_JPEGHEIGHT as i32);
            let subsamp = tj::tj3Get(h, tj::TJPARAM_TJPARAM_SUBSAMP as i32);
            let chroma = Chroma::from_tj(subsamp).ok_or("unknown chroma subsampling")?;
            if width <= 0 || height <= 0 {
                return Err("empty frame".into());
            }
            let (w, hh) = (width as u32, height as u32);
            let (cw, ch) = chroma.plane(w, hh);
            // Allow for padding in TurboJPEG plane widths at MCU boundaries.
            let pw = |c: i32| tj::tj3YUVPlaneWidth(c, width, subsamp).max(0) as usize;
            let ph = |c: i32| tj::tj3YUVPlaneHeight(c, height, subsamp).max(0) as usize;
            let (yw, cwp) = (pw(0), if chroma == Chroma::Gray { 0 } else { pw(1) });
            let fit = |buf: &mut Vec<u8>, len: usize| {
                if buf.len() != len {
                    buf.resize(len, 0);
                }
            };
            fit(&mut planes.y, yw * ph(0));
            if chroma == Chroma::Gray {
                planes.cb.clear();
                planes.cr.clear();
            } else {
                fit(&mut planes.cb, cwp * ph(1));
                fit(&mut planes.cr, cwp * ph(2));
            }
            let mut dst = [planes.y.as_mut_ptr(), planes.cb.as_mut_ptr(), planes.cr.as_mut_ptr()];
            if chroma == Chroma::Gray {
                dst[1] = ptr::null_mut();
                dst[2] = ptr::null_mut();
            }
            let mut strides = [yw as i32, cwp as i32, cwp as i32];
            if tj::tj3DecompressToYUVPlanes8(h, jpeg.as_ptr(), jpeg.len() as _, dst.as_mut_ptr(), strides.as_mut_ptr())
                != 0
            {
                return Err(self.error());
            }
            // Remove row padding before GPU upload.
            compact(&mut planes.y, yw, w as usize, hh as usize);
            if chroma != Chroma::Gray {
                compact(&mut planes.cb, cwp, cw as usize, ch as usize);
                compact(&mut planes.cr, cwp, cw as usize, ch as usize);
            }
            Ok((w, hh, chroma))
        }
    }

    /// Decode a full JPEG to interleaved RGB on the CPU.
    pub fn rgb(&mut self, jpeg: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
        let h = self.handle;
        unsafe {
            if tj::tj3DecompressHeader(h, jpeg.as_ptr(), jpeg.len() as _) != 0 {
                return Err(self.error());
            }
            let width = tj::tj3Get(h, tj::TJPARAM_TJPARAM_JPEGWIDTH as i32);
            let height = tj::tj3Get(h, tj::TJPARAM_TJPARAM_JPEGHEIGHT as i32);
            if width <= 0 || height <= 0 {
                return Err("empty frame".into());
            }
            let mut rgb = vec![0u8; width as usize * height as usize * 3];
            if tj::tj3Decompress8(h, jpeg.as_ptr(), jpeg.len() as _, rgb.as_mut_ptr(), width * 3, tj::TJPF_TJPF_RGB)
                != 0
            {
                return Err(self.error());
            }
            Ok((width as u32, height as u32, rgb))
        }
    }

    fn error(&self) -> String {
        unsafe { CStr::from_ptr(tj::tj3GetErrorStr(self.handle)) }.to_string_lossy().into_owned()
    }
}

impl Default for Decoder {
    fn default() -> Self {
        Decoder::new()
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { tj::tj3Destroy(self.handle) }
    }
}

/// Compact the requested rows from the source stride to the visible width.
fn compact(buf: &mut Vec<u8>, stride: usize, width: usize, rows: usize) {
    if stride != width {
        for row in 1..rows {
            buf.copy_within(row * stride..row * stride + width, row * width);
        }
    }
    buf.truncate(width * rows);
}

impl Planes {
    pub fn empty() -> Planes {
        Planes { top: 0, bottom: 0, y: Vec::new(), cb: Vec::new(), cr: Vec::new() }
    }
}

/// Read image dimensions and chroma sampling or return the TurboJPEG error.
type Decoded = Result<(u32, u32, Chroma), String>;

/// Decode strip zero on the caller and distribute the remainder to workers.
pub struct StripDecoder {
    local: Decoder,
    workers: Vec<Worker>,
}

struct Worker {
    jobs: std::sync::mpsc::Sender<(Vec<u8>, Planes)>,
    done: std::sync::mpsc::Receiver<(Planes, Decoded)>,
}

impl StripDecoder {
    /// The strip count includes the calling thread.
    pub fn new(strips: usize) -> StripDecoder {
        let workers = (1..strips.max(1))
            .map(|n| {
                let (jobs, inbox) = std::sync::mpsc::channel::<(Vec<u8>, Planes)>();
                let (outbox, done) = std::sync::mpsc::channel();
                std::thread::Builder::new()
                    .name(format!("strips-{n}"))
                    .spawn(move || {
                        let mut decoder = Decoder::new();
                        for (jpeg, mut planes) in inbox {
                            let result = decoder.decode(&jpeg, &mut planes);
                            if outbox.send((planes, result)).is_err() {
                                break;
                            }
                        }
                    })
                    .expect("failed to start strip decoder");
                Worker { jobs, done }
            })
            .collect();
        StripDecoder { local: Decoder::new(), workers }
    }

    /// Decode the full image and recycle previous buffers where possible.
    pub fn decode(&mut self, jpeg: &[u8], reuse: Option<Frame>) -> Result<Frame, String> {
        let mut spare: Vec<Planes> = reuse.map(|f| f.strips).unwrap_or_default();
        let Some(parts) = split(jpeg, self.workers.len() + 1) else {
            let mut planes = spare.pop().unwrap_or_else(Planes::empty);
            let (width, height, chroma) = self.local.decode(jpeg, &mut planes)?;
            planes.top = 0;
            planes.bottom = height;
            return Ok(Frame { width, height, chroma, strips: vec![planes], full: true });
        };
        let (chroma, strips) = self.run(parts.strips, spare)?;
        Ok(Frame { width: parts.width, height: parts.height, chroma, strips, full: true })
    }

    /// Decode only the MCU rows selected by the change tracker.
    pub fn decode_rows(
        &mut self,
        jpeg: &[u8],
        layout: &Layout,
        rows: &[Range<usize>],
        reuse: Option<Frame>,
    ) -> Result<Frame, String> {
        let spare: Vec<Planes> = reuse.map(|f| f.strips).unwrap_or_default();
        let jobs = pieces(rows, self.workers.len() + 1).into_iter().map(|r| layout.strip(jpeg, r)).collect();
        let (chroma, strips) = self.run(jobs, spare)?;
        Ok(Frame { width: layout.width, height: layout.height, chroma, strips, full: false })
    }

    /// Assign strips to the least-loaded worker by row count, including worker zero on the caller.
    fn run(&mut self, jobs: Vec<Strip>, mut spare: Vec<Planes>) -> Result<(Chroma, Vec<Planes>), String> {
        let threads = self.workers.len() + 1;
        let mut load = vec![0u32; threads];
        let mut queues: Vec<Vec<usize>> = vec![Vec::new(); threads];
        let mut local = Vec::new();
        let mut out: Vec<Planes> = Vec::with_capacity(jobs.len());
        for (i, strip) in jobs.into_iter().enumerate() {
            let t = (0..threads).min_by_key(|&t| load[t]).expect("expected at least one worker");
            load[t] += strip.bottom - strip.top;
            queues[t].push(i);
            let mut planes = spare.pop().unwrap_or_else(Planes::empty);
            planes.top = strip.top;
            planes.bottom = strip.bottom;
            out.push(Planes::empty());
            if t == 0 {
                local.push((i, strip.jpeg, planes));
            } else {
                self.workers[t - 1].jobs.send((strip.jpeg, planes)).map_err(|_| "strip worker exited")?;
            }
        }
        let mut chroma: Result<Option<Chroma>, String> = Ok(None);
        let mut merge = |r: Decoded| match (&chroma, r) {
            (Ok(None), Ok((_, _, c))) => chroma = Ok(Some(c)),
            (Ok(Some(a)), Ok((_, _, c))) if *a != c => chroma = Err("inconsistent subsampling across strips".into()),
            (Ok(_), Err(e)) => chroma = Err(e),
            _ => {}
        };
        for (i, jpeg, mut planes) in local {
            merge(self.local.decode(&jpeg, &mut planes));
            out[i] = planes;
        }
        for (worker, queue) in self.workers.iter().zip(&queues[1..]) {
            for &i in queue {
                let (planes, r) = worker.done.recv().map_err(|_| "strip worker exited")?;
                merge(r);
                out[i] = planes;
            }
        }
        Ok((chroma?.ok_or("no strips")?, out))
    }
}

/// Use a minimum batch size to avoid waking workers for small updates.
const MIN_ROWS: usize = 8;

/// Split contiguous row ranges into chunks no larger than a worker's target share.
fn pieces(rows: &[Range<usize>], threads: usize) -> Vec<Range<usize>> {
    let total: usize = rows.iter().map(|r| r.len()).sum();
    let parts = total.div_ceil(MIN_ROWS).clamp(1, threads);
    let most = total.div_ceil(parts).max(1);
    let mut out = Vec::new();
    for run in rows {
        let mut start = run.start;
        while start < run.end {
            let end = run.end.min(start + most);
            out.push(start..end);
            start = end;
        }
    }
    out
}

/// CPU RGB reference matching the shader's interpolated chroma samples.
pub fn to_rgb(frame: &Frame) -> Vec<u8> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let mut rgb = vec![0u8; w * h * 3];
    for s in &frame.strips {
        let rows = (s.bottom - s.top) as usize;
        let (cw, ch) = frame.chroma.plane(frame.width, s.bottom - s.top);
        let (cw, ch) = (cw as usize, ch as usize);
        for y in 0..rows {
            for x in 0..w {
                let luma = s.y[y * w + x] as f32;
                let (cb, cr) = match frame.chroma {
                    Chroma::Gray => (128.0, 128.0),
                    Chroma::Planes { x: sx, y: sy } => {
                        // Map luma pixel centers into the chroma sample grid.
                        let fx = ((x as f32 + 0.5) / sx as f32 - 0.5).clamp(0.0, (cw - 1) as f32);
                        let fy = ((y as f32 + 0.5) / sy as f32 - 0.5).clamp(0.0, (ch - 1) as f32);
                        (bilinear(&s.cb, cw, fx, fy), bilinear(&s.cr, cw, fx, fy))
                    }
                };
                let (cb, cr) = (cb - 128.0, cr - 128.0);
                let r = luma + 1.402 * cr;
                let g = luma - 0.344_136 * cb - 0.714_136 * cr;
                let b = luma + 1.772 * cb;
                let o = ((s.top as usize + y) * w + x) * 3;
                rgb[o] = r.round().clamp(0.0, 255.0) as u8;
                rgb[o + 1] = g.round().clamp(0.0, 255.0) as u8;
                rgb[o + 2] = b.round().clamp(0.0, 255.0) as u8;
            }
        }
        let _ = h;
    }
    rgb
}

fn bilinear(plane: &[u8], width: usize, x: f32, y: f32) -> f32 {
    let rows = plane.len() / width;
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(width - 1), (y0 + 1).min(rows - 1));
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let at = |x: usize, y: usize| plane[y * width + x] as f32;
    let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
    let bottom = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
    top * (1.0 - ty) + bottom * ty
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Generate a 128 × 64 grayscale scene in a 4:2:2 JPEG with one restart per MCU.
    fn card_jpeg(level: &[u8; 8], phase: usize) -> Vec<u8> {
        let (w, h) = (128usize, 64usize);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let v = level[y / 8] + if (x + y + phase).is_multiple_of(4) { 12 } else { 0 };
                rgb[(y * w + x) * 3..][..3].fill(v);
            }
        }
        unsafe {
            let handle = tj::tj3Init(tj::TJINIT_TJINIT_COMPRESS as i32);
            tj::tj3Set(handle, tj::TJPARAM_TJPARAM_SUBSAMP as i32, tj::TJSAMP_TJSAMP_422);
            tj::tj3Set(handle, tj::TJPARAM_TJPARAM_QUALITY as i32, 75);
            tj::tj3Set(handle, tj::TJPARAM_TJPARAM_RESTARTBLOCKS as i32, 1);
            let (mut buf, mut size) = (ptr::null_mut(), 0);
            let r =
                tj::tj3Compress8(handle, rgb.as_ptr(), w as i32, 0, h as i32, tj::TJPF_TJPF_RGB, &mut buf, &mut size);
            assert_eq!(r, 0, "tj3Compress8");
            let jpeg = std::slice::from_raw_parts(buf, size as usize).to_vec();
            tj::tj3Free(buf as *mut _);
            tj::tj3Destroy(handle);
            jpeg
        }
    }

    #[test]
    fn rows_decode_like_whole_frame() {
        let jpeg = card_jpeg(&[20, 60, 100, 140, 180, 220, 90, 30], 1);
        let layout = layout(&jpeg).expect("can split into rows");
        assert_eq!((layout.width, layout.height, layout.mcu_h, layout.rows.len()), (128, 64, 8, 8));
        let mut decoder = StripDecoder::new(4);
        let whole = decoder.decode(&jpeg, None).unwrap();
        assert!(whole.full);
        let rows = [0..1, 2..5, 7..8];
        let part = decoder.decode_rows(&jpeg, &layout, &rows, None).unwrap();
        assert!(!part.full);
        let w = whole.width as usize;
        let y_of = |f: &Frame, row: usize| -> Vec<u8> {
            let s = f.strips.iter().find(|s| s.top as usize <= row && row < s.bottom as usize).unwrap();
            s.y[(row - s.top as usize) * w..][..w].to_vec()
        };
        let mut covered = 0;
        for s in &part.strips {
            for row in s.top as usize..s.bottom as usize {
                assert_eq!(y_of(&part, row), y_of(&whole, row), "row {row}");
                covered += 1;
            }
        }
        assert_eq!(covered, 5 * 8);
    }

    /// Return the actual MCU rows selected for a test frame, including full and skipped frames.
    fn rows_of(update: Update, all: usize) -> Vec<usize> {
        match update {
            Update::Nothing => vec![],
            Update::Full => (0..all).collect(),
            Update::Rows(runs) => runs.into_iter().flatten().collect(),
        }
    }

    #[test]
    fn dither_alone_is_nothing_new() {
        let level = [50; 8];
        let mut changes = Changes::new();
        let mut taken = Vec::new();
        for k in 0..16 {
            changes.push(&card_jpeg(&level, k % 4));
            assert!(!changes.same(), "dithering changes consecutive frames");
            taken.push(rows_of(changes.take(), 8).len());
        }
        // Fill history with complete frames before skipping repeats.
        assert_eq!(taken[0], 8);
        assert!(taken[8..].iter().all(|n| *n == 0), "{taken:?}");
        // One changed row differs for four matching phases followed by a three-frame tail.
        let mut level = level;
        level[3] = 200;
        let mut new = Vec::new();
        for k in 16..26 {
            changes.push(&card_jpeg(&level, k % 4));
            new.push(rows_of(changes.take(), 8));
        }
        assert!(new[..7].iter().all(|r| *r == [3]), "{new:?}");
        assert!(new[7..].iter().all(Vec::is_empty), "{new:?}");
    }

    /// Check that each stable row reaches the viewer within a complete phase cycle.
    #[test]
    fn window_catches_up() {
        for every in [1, 2, 3, 4] {
            let mut seed = 12345u32;
            let mut random = move || {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                seed >> 16
            };
            let mut changes = Changes::new();
            let mut level = [40u8; 8];
            let mut history: Vec<[u8; 8]> = Vec::new();
            let mut window = [0u8; 8];
            for k in 0..400 {
                // Exercise single-frame flashes, persistent changes and reversions.
                if random() % 3 == 0 {
                    let r = random() as usize % 8;
                    level[r] = [40, 120, 200][random() as usize % 3];
                }
                history.push(level);
                changes.push(&card_jpeg(&level, k % 4));
                if k % every != 0 {
                    continue;
                }
                for r in rows_of(changes.take(), 8) {
                    window[r] = level[r];
                }
                if k >= 3 {
                    for r in 0..8 {
                        let stable = (k - 3..=k).all(|j| history[j][r] == level[r]);
                        if stable {
                            assert_eq!(window[r], level[r], "every {every}, frame {k}, row {r}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn incomplete_scan_and_invalid_sampling_fall_back_to_full_decode() {
        let jpeg = card_jpeg(&[50; 8], 0);
        let sof = jpeg.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        for factor in [0x01, 0x10] {
            let mut broken = jpeg.clone();
            for c in 0..3 {
                broken[sof + 11 + c * 3] = factor;
            }
            assert!(layout(&broken).is_none());
        }
        let scan = layout(&jpeg).unwrap().scan;
        let mut truncated = jpeg[..scan - 1].to_vec();
        truncated.extend_from_slice(&EOI);
        assert!(layout(&truncated).is_none());
    }

    #[test]
    fn same_bytes_and_new_size() {
        let mut changes = Changes::new();
        let a = card_jpeg(&[50; 8], 0);
        changes.push(&a);
        assert_eq!(changes.take(), Update::Full);
        changes.push(&a);
        assert!(changes.same());
        // Unsplittable JPEGs need a full decode only when their bytes differ.
        let mut b = a.clone();
        b.truncate(b.len() - 2);
        changes.push(&b);
        assert!(changes.layout().is_none());
        assert_eq!(changes.take(), Update::Full);
        changes.push(&b);
        assert_eq!(changes.take(), Update::Nothing);
        changes.push(&a);
        assert_eq!(changes.take(), Update::Full);
        changes.want_full();
        assert_eq!(changes.take(), Update::Full);
        changes.reset();
        changes.push(&a);
        assert_eq!(changes.take(), Update::Full);
    }
}
