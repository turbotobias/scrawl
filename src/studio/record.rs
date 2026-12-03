//! Records the pointer beside a Studio capture: where it is 60 times a second and, 10 times a
//! second, which shape macOS shows (`NSCursor.currentSystemCursor`, kept once per distinct
//! picture). `finish` writes `cursor.json` and `cursors/N.png` into the bundle.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::cursor::{SHAPES_DIR, Sample, Shape, Track};
use crate::model::TargetFrame;

pub const HZ: u32 = 60;
/// The shape is read every this many ticks.
const SHAPE_EVERY: u32 = 6;

struct Recorded {
    track: Track,
    pictures: Vec<Vec<u8>>,
}

pub struct Recorder {
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<Recorded>>,
}

impl Recorder {
    /// Starts sampling; times are ms since `started_at` (the capture clock).
    pub fn start(frame: TargetFrame, started_at: Instant) -> Option<Self> {
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopping);
        let worker = thread::Builder::new()
            .name("scrawl-cursor".into())
            .spawn(move || run(frame, started_at, &stop))
            .ok()?;
        Some(Self {
            stopping,
            worker: Some(worker),
        })
    }

    /// Stops and writes the track into `dir`. `None` if nothing was recorded.
    pub fn finish(mut self, dir: &Path) -> Option<Track> {
        self.stopping.store(true, Ordering::Release);
        let Some(Ok(recorded)) = self.worker.take().map(JoinHandle::join) else {
            crate::capture::scrawl_log("Pointer track: the recorder stopped early");
            return None;
        };
        if recorded.track.samples.is_empty() {
            crate::capture::scrawl_log("Pointer track: no samples");
            return None;
        }
        let shapes = dir.join(SHAPES_DIR);
        let _ = std::fs::create_dir_all(&shapes);
        for (shape, png) in recorded.track.shapes.iter().zip(&recorded.pictures) {
            let _ = std::fs::write(dir.join(&shape.file), png);
        }
        let json = serde_json::to_vec(&recorded.track).ok()?;
        std::fs::write(dir.join(super::cursor::FILE), json).ok()?;
        crate::capture::scrawl_log(format!(
            "Pointer track: {} samples, {} shapes",
            recorded.track.samples.len(),
            recorded.track.shapes.len()
        ));
        Some(recorded.track)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
    }
}

fn run(frame: TargetFrame, started_at: Instant, stopping: &AtomicBool) -> Recorded {
    let tick = Duration::from_secs_f64(1.0 / f64::from(HZ));
    let (w, h) = (frame.width.max(1.0), frame.height.max(1.0));
    let mut track = Track {
        hz: HZ,
        frame: [w as f32, h as f32],
        ..Track::default()
    };
    let mut pictures = Vec::new();
    let mut known: HashMap<u64, u16> = HashMap::new();
    let mut shape = u16::MAX;
    let mut last: Option<(f32, f32, u16)> = None;
    let mut next = Instant::now();
    let mut n = 0_u32;
    while !stopping.load(Ordering::Acquire) {
        if n.is_multiple_of(SHAPE_EVERY)
            && let Some(seen) = system::current()
        {
            shape = *known.entry(seen.key).or_insert_with(|| {
                let index = track.shapes.len() as u16;
                track.shapes.push(Shape {
                    file: format!("{SHAPES_DIR}/{index}.png"),
                    size: seen.size,
                    hotspot: seen.hotspot,
                });
                pictures.push(seen.png());
                index
            });
        }
        n = n.wrapping_add(1);
        if let Some([x, y]) = crate::capture::current_mouse_screen() {
            let nx = ((f64::from(x) - frame.x) / w) as f32;
            let ny = ((f64::from(y) - frame.y) / h) as f32;
            let (nx, ny) = (round5(nx), round5(ny));
            if last != Some((nx, ny, shape)) {
                let t = started_at.elapsed().as_millis() as u64;
                track.samples.push(Sample(t, nx, ny, shape));
                last = Some((nx, ny, shape));
            }
        }
        next += tick;
        let now = Instant::now();
        if next > now {
            thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    Recorded { track, pictures }
}

fn round5(v: f32) -> f32 {
    (v * 100_000.0).round() / 100_000.0
}

#[cfg(target_os = "macos")]
mod system {
    use std::hash::{Hash, Hasher};

    use objc2::encode::{Encode, Encoding};
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }
    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size {
        width: f64,
        height: f64,
    }
    unsafe impl Encode for Size {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }

    pub struct Seen {
        pub key: u64,
        pub size: [f32; 2],
        pub hotspot: [f32; 2],
        tiff: Vec<u8>,
    }

    impl Seen {
        /// The sharpest representation as PNG.
        pub fn png(&self) -> Vec<u8> {
            objc2::rc::autoreleasepool(|_| unsafe { to_png(&self.tiff) }).unwrap_or_default()
        }
    }

    unsafe fn bytes_of(data: &AnyObject) -> Vec<u8> {
        let len: usize = unsafe { msg_send![data, length] };
        let ptr: *const std::ffi::c_void = unsafe { msg_send![data, bytes] };
        if ptr.is_null() || len == 0 {
            return Vec::new();
        }
        unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) }.to_vec()
    }

    unsafe fn to_png(tiff: &[u8]) -> Option<Vec<u8>> {
        let ns_data = AnyClass::get(c"NSData")?;
        let data: *mut AnyObject = unsafe {
            msg_send![ns_data, dataWithBytes: tiff.as_ptr().cast::<std::ffi::c_void>(), length: tiff.len()]
        };
        let data = unsafe { data.as_ref() }?;
        let rep_class = AnyClass::get(c"NSBitmapImageRep")?;
        let reps: *mut AnyObject = unsafe { msg_send![rep_class, imageRepsWithData: data] };
        let reps = unsafe { reps.as_ref() }?;
        let count: usize = unsafe { msg_send![reps, count] };
        let mut best: Option<(&AnyObject, isize)> = None;
        for i in 0..count {
            let rep: *mut AnyObject = unsafe { msg_send![reps, objectAtIndex: i] };
            let Some(rep) = (unsafe { rep.as_ref() }) else {
                continue;
            };
            let wide: isize = unsafe { msg_send![rep, pixelsWide] };
            if best.is_none_or(|(_, w)| wide > w) {
                best = Some((rep, wide));
            }
        }
        let (rep, _) = best?;
        let dict_class = AnyClass::get(c"NSDictionary")?;
        let props: *mut AnyObject = unsafe { msg_send![dict_class, dictionary] };
        // NSBitmapImageFileTypePNG
        let png: *mut AnyObject =
            unsafe { msg_send![rep, representationUsingType: 4_usize, properties: props] };
        let png = unsafe { png.as_ref() }?;
        Some(unsafe { bytes_of(png) })
    }

    /// The pointer macOS shows now, whichever app set it.
    pub fn current() -> Option<Seen> {
        objc2::rc::autoreleasepool(|_| unsafe {
            let class = AnyClass::get(c"NSCursor")?;
            let cursor: *mut AnyObject = msg_send![class, currentSystemCursor];
            let cursor = cursor.as_ref()?;
            let hotspot: Point = msg_send![cursor, hotSpot];
            let image: *mut AnyObject = msg_send![cursor, image];
            let image = image.as_ref()?;
            let size: Size = msg_send![image, size];
            let tiff: *mut AnyObject = msg_send![image, TIFFRepresentation];
            let tiff = bytes_of(tiff.as_ref()?);
            if tiff.is_empty() || size.width <= 0.0 {
                return None;
            }
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            tiff.hash(&mut hasher);
            Some(Seen {
                key: hasher.finish(),
                size: [size.width as f32, size.height as f32],
                hotspot: [hotspot.x as f32, hotspot.y as f32],
                tiff,
            })
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    pub struct Seen {
        pub key: u64,
        pub size: [f32; 2],
        pub hotspot: [f32; 2],
    }
    impl Seen {
        pub fn png(&self) -> Vec<u8> {
            Vec::new()
        }
    }
    pub fn current() -> Option<Seen> {
        None
    }
}
