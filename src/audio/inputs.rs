//! The inputs one recording records from, kept going for as long as it runs.
//!
//! Every input `mic::capture_inputs` names is opened at once, the Mac's own microphone always
//! among them, and each fills its own take on the recording's clock (`Take`). A worker
//! (`run`, `Supervisor`) owns the streams and looks again whenever CoreAudio says an input came or
//! went, and every few seconds: one that went away (AirPods the iPhone took, a cable pulled), broke
//! (an error, a format change) or stopped sending is closed and opened again as soon as it's back,
//! and one that turns up partway (AirPods moved back to the Mac) joins then. AirPods taken
//! mid-recording are asked back to the Mac (`Reclaim`), a few times at most, so the Mac never
//! fights the iPhone for long.
//!
//! A gap in what an input sent is silence on its take (`place`), so the takes stay lined up with
//! each other and with the video whatever happened. `Watcher` keeps the capsule on the input the
//! recording will use (`input_to_show`, as `merge` will choose), logs when an input goes quiet or
//! comes back, and writes every take into the bundle as it goes (`Spool`), so even a crash keeps
//! the narration.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use cpal::traits::{DeviceTrait, StreamTrait};
use serde::{Deserialize, Serialize};

use super::{DEAD, SAMPLE_RATE, SPEECH_MIN_DB, SPEECH_OVER_QUIET_DB, SPEECH_WINDOWS, WINDOW};
use crate::capture::scrawl_log;
use crate::mic::Kind;

/// A gap longer than this in what an input sent becomes silence on its take; shorter ones are
/// the jitter of its callbacks.
const GAP: usize = SAMPLE_RATE as usize / 2;
/// An open input that sent nothing for this long, or only digital silence for `SILENT`, has
/// stopped, and is opened again; at once when CoreAudio says something changed and it's been
/// silent for `DEAD_AFTER` (AirPods back from the iPhone on a device that never went away).
const STALLED: Duration = Duration::from_secs(3);
const SILENT: Duration = Duration::from_secs(10);
/// How often the inputs are looked at again without CoreAudio saying anything changed.
const RESCAN: Duration = Duration::from_secs(5);
/// The wait before opening an input again that failed or stopped, doubling each time up to
/// `MOST_WAIT`, and forgotten once it has sent sound for `SETTLED`.
const FIRST_WAIT: Duration = Duration::from_secs(2);
const MOST_WAIT: Duration = Duration::from_secs(30);
const SETTLED: Duration = Duration::from_secs(10);
/// An input sending only digital silence (or nothing) this long is dead to the capsule.
pub(super) const DEAD_AFTER: Duration = Duration::from_millis(1_500);
/// The capsule looks at the last 3 s (50 ms windows) for speech, and at the last 30 s for each
/// input's quiet.
const SPEECH_RECENT: usize = 60;
const QUIET_HISTORY: usize = 600;
/// How often `Watcher` looks, and how many looks between writes to the spool.
const LOOK: Duration = Duration::from_millis(50);
const LOOKS_PER_SPOOL: u32 = 20;
/// AirPods taken mid-recording are asked back at most this many times, and no more once they're
/// taken again this soon after coming back twice: someone wants them on the iPhone.
const MOST_RECLAIMS: u32 = 3;
const FIGHT: Duration = Duration::from_secs(30);
/// The spool, inside the bundle: `index.json` and one 16 kHz 16-bit PCM file per input.
pub const SPOOL: &str = ".mics";
const SPOOL_INDEX: &str = "index.json";

/// One input's take, on the recording's clock: sample 0 is when the recording started.
pub(super) struct Take {
    pub id: String,
    pub name: String,
    /// Its place in the order when it was first opened.
    rank: usize,
    pub kind: Kind,
    /// Opened this many inputs into the recording.
    seq: usize,
    pub samples: Arc<Mutex<Vec<f32>>>,
    /// The open stream's error, taken when the stream is closed.
    error: Arc<Mutex<Option<String>>>,
    /// When its latest samples came, and its latest sound (anything but digital silence), in ms
    /// since the recording started plus one (0: never).
    heard: Arc<AtomicU64>,
    sounded: Arc<AtomicU64>,
}

impl Take {
    pub fn new(seq: usize, rank: usize, id: &str, name: &str, kind: Kind) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            rank,
            kind,
            seq,
            samples: Arc::default(),
            error: Arc::default(),
            heard: Arc::default(),
            sounded: Arc::default(),
        }
    }

    /// Preferred first: its place in the order, then any input before the Mac's own microphone
    /// (everyone's backup), then the one opened first.
    fn key(&self) -> (usize, bool, usize) {
        (self.rank, self.kind == Kind::BuiltIn, self.seq)
    }

    fn ago(at: &AtomicU64, start: Instant, now: Instant) -> Option<Duration> {
        let at = at.load(Ordering::Relaxed);
        (at > 0).then(|| now.saturating_duration_since(start + Duration::from_millis(at - 1)))
    }

    /// How long ago it last sent anything but digital silence.
    pub fn sounded_ago(&self, start: Instant, now: Instant) -> Option<Duration> {
        Self::ago(&self.sounded, start, now)
    }
}

pub(super) type Takes = Arc<Mutex<Vec<Arc<Take>>>>;

/// The takes, preferred first.
pub(super) fn sorted(takes: &Takes) -> Vec<Arc<Take>> {
    let mut list = takes.lock().unwrap_or_else(PoisonError::into_inner).clone();
    list.sort_by_key(|take| take.key());
    list
}

pub(super) enum Wake {
    Stop,
    Devices,
}

fn ms(duration: Duration) -> u64 {
    duration.as_millis() as u64
}

/// Appends `fresh`, which ends `elapsed` into the recording, to a take: after silence for the
/// time it missed, when that's more than jitter or this is a stream's first callback (an input
/// opened late, or again).
pub(super) fn place(take: &mut Vec<f32>, fresh: &[f32], elapsed: Duration, first: bool) {
    let end = (elapsed.as_secs_f64() * f64::from(SAMPLE_RATE)) as usize;
    let begins = end.saturating_sub(fresh.len());
    if begins > take.len() + if first { 0 } else { GAP } {
        take.resize(begins, 0.0);
    }
    take.extend_from_slice(fresh);
}

fn open_device(device: &cpal::Device, take: &Take, start: Instant) -> Result<cpal::Stream> {
    let supported = device.default_input_config()?;
    let config = supported.config();
    scrawl_log(format!(
        "Microphone: {} Hz, {} ch, {:?}",
        config.sample_rate,
        config.channels,
        supported.sample_format()
    ));
    ensure!(
        config.channels > 0 && config.sample_rate > 0,
        "Invalid microphone format"
    );
    macro_rules! stream {
        ($ty:ty) => {
            input_stream::<$ty>(device, config, take, start)?
        };
    }
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => stream!(f32),
        cpal::SampleFormat::F64 => stream!(f64),
        cpal::SampleFormat::I8 => stream!(i8),
        cpal::SampleFormat::I16 => stream!(i16),
        cpal::SampleFormat::I24 => stream!(cpal::I24),
        cpal::SampleFormat::I32 => stream!(i32),
        cpal::SampleFormat::I64 => stream!(i64),
        cpal::SampleFormat::U8 => stream!(u8),
        cpal::SampleFormat::U16 => stream!(u16),
        cpal::SampleFormat::U24 => stream!(cpal::U24),
        cpal::SampleFormat::U32 => stream!(u32),
        cpal::SampleFormat::U64 => stream!(u64),
        format => bail!("Unsupported microphone format: {format}"),
    };
    stream.play().context("Could not start microphone")?;
    Ok(stream)
}

fn input_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    take: &Take,
    start: Instant,
) -> Result<cpal::Stream>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let samples = Arc::clone(&take.samples);
    let error = Arc::clone(&take.error);
    let heard = Arc::clone(&take.heard);
    let sounded = Arc::clone(&take.sounded);
    let channels = usize::from(config.channels);
    let rate = config.sample_rate;
    let mut phase = 0_u32;
    let mut sum = 0.0_f64;
    let mut fresh: Vec<f32> = Vec::new();
    let mut first = true;
    Ok(device.build_input_stream::<T, _, _>(
        config,
        move |data, _| {
            let elapsed = start.elapsed();
            fresh.clear();
            for frame in data.chunks_exact(channels) {
                let mono = frame
                    .iter()
                    .map(|sample| sample.to_sample::<f32>() as f64)
                    .sum::<f64>()
                    / channels as f64;
                let mono = if mono.is_finite() { mono } else { 0.0 };
                // Area averaging gives a continuous-phase downmix/decimator,
                // including non-integer ratios such as 44.1 kHz -> 16 kHz.
                let mut remaining = SAMPLE_RATE;
                while remaining > 0 {
                    let weight = remaining.min(rate - phase);
                    sum += mono * weight as f64;
                    phase += weight;
                    remaining -= weight;
                    if phase == rate {
                        fresh.push((sum / rate as f64) as f32);
                        phase = 0;
                        sum = 0.0;
                    }
                }
            }
            let now = ms(elapsed) + 1;
            heard.store(now, Ordering::Relaxed);
            if fresh.iter().any(|s| s.abs() >= DEAD) {
                sounded.store(now, Ordering::Relaxed);
            }
            let Ok(mut output) = samples.lock() else {
                return;
            };
            place(&mut output, &fresh, elapsed, first);
            first = false;
        },
        move |err| {
            // A buffer under- or overrun drops a few samples; the recording goes on.
            if err.kind() == cpal::ErrorKind::Xrun {
                return;
            }
            if let Ok(mut error) = error.lock() {
                *error = Some(err.to_string());
            }
        },
        None,
    )?)
}

/// Asking AirPods back after another device took them: whether to, and when to stop.
#[derive(Default)]
pub(super) struct Reclaim {
    asked: u32,
    fights: u32,
    back_at: Option<Instant>,
    gave_up: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Ask {
    /// Ask, for the nth time.
    Again(u32),
    /// Taken back too often: leave it to the other inputs from now on.
    GiveUp,
    /// Already given up.
    No,
}

impl Reclaim {
    /// It went away (again) at `now`.
    pub fn taken(&mut self, now: Instant) -> Ask {
        if self.gave_up {
            return Ask::No;
        }
        if self
            .back_at
            .is_some_and(|at| now.saturating_duration_since(at) < FIGHT)
        {
            self.fights += 1;
        }
        if self.asked >= MOST_RECLAIMS || self.fights >= 2 {
            self.gave_up = true;
            return Ask::GiveUp;
        }
        self.asked += 1;
        Ask::Again(self.asked)
    }

    pub fn back(&mut self, now: Instant) {
        self.back_at = Some(now);
    }
}

struct Open {
    stream: cpal::Stream,
    opened: Instant,
}

/// Owns the open streams, on the worker thread (they never cross threads).
struct Supervisor {
    start: Instant,
    /// Every input in the order, not just the first.
    all: bool,
    /// Ask taken AirPods back (a recording, not a preview).
    reclaim: bool,
    takes: Takes,
    saved: Option<Vec<crate::mic::Choice>>,
    choice: Option<crate::mic::Choice>,
    open: HashMap<String, Open>,
    /// When each input may be tried again, and how many times it failed in a row.
    waits: HashMap<String, (Instant, u32)>,
    reclaims: HashMap<String, Reclaim>,
}

impl Supervisor {
    fn take(&self, id: &str) -> Option<Arc<Take>> {
        self.takes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|take| take.id == id)
            .cloned()
    }

    fn at(&self, now: Instant) -> String {
        super::clock(ms(now.saturating_duration_since(self.start)))
    }

    fn failed(&mut self, id: &str, now: Instant) {
        let failures = self.waits.get(id).map_or(0, |(_, n)| *n);
        let wait = (FIRST_WAIT * 2_u32.saturating_pow(failures)).min(MOST_WAIT);
        self.waits.insert(id.to_owned(), (now + wait, failures + 1));
    }

    /// Closes what broke, opens what's wanted and connected, and asks taken AirPods back.
    /// `changed`: CoreAudio said an input came, went or became the default, so nothing waits.
    /// `scan`: read the devices even if nothing broke. Returns whether it read them.
    fn check(&mut self, changed: bool, scan: bool) -> bool {
        let now = Instant::now();
        let mut broke = false;
        if changed {
            self.waits.clear();
        }
        let ids: Vec<String> = self.open.keys().cloned().collect();
        for id in ids {
            let Some(take) = self.take(&id) else { continue };
            let opened = self.open[&id].opened;
            let error = take
                .error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            let open_for = now.saturating_duration_since(opened);
            let since = |at: Option<Duration>| at.unwrap_or(open_for).min(open_for);
            let unheard = since(Take::ago(&take.heard, self.start, now));
            let quiet_for = since(take.sounded_ago(self.start, now));
            let stalled = open_for > STALLED
                && (unheard > STALLED || quiet_for > SILENT || (changed && quiet_for > DEAD_AFTER));
            if error.is_none() && !stalled {
                if now.saturating_duration_since(opened) > SETTLED && quiet_for < STALLED {
                    self.waits.remove(&id);
                }
                continue;
            }
            self.open.remove(&id);
            self.failed(&id, now);
            broke = true;
            scrawl_log(format!(
                "Microphone {}: {} at {}; opening it again",
                take.name,
                error.unwrap_or_else(|| if unheard > STALLED {
                    "stopped sending".into()
                } else {
                    "nothing but digital silence".into()
                }),
                self.at(now)
            ));
        }
        // An input closed or failed earlier whose wait is over: look again now.
        let due = self
            .waits
            .iter()
            .any(|(id, (at, _))| now >= *at && !self.open.contains_key(id));
        if !(scan || broke || due) {
            return false;
        }
        let inputs = crate::mic::inputs();
        let kinds = crate::mic::kinds();
        // One that isn't connected waits for CoreAudio to say it's back instead.
        self.waits.retain(|id, _| inputs.find(id).is_some());
        let gone: Vec<String> = self
            .open
            .keys()
            .filter(|id| inputs.find(id).is_none())
            .cloned()
            .collect();
        for id in gone {
            self.open.remove(&id);
            let Some(take) = self.take(&id) else { continue };
            scrawl_log(format!(
                "Microphone {}: gone at {}",
                take.name,
                self.at(now)
            ));
            if self.reclaim && take.kind == Kind::Bluetooth {
                self.ask_back(&take, now);
            }
        }
        let mut wanted = crate::mic::capture_inputs(
            self.saved.as_deref(),
            self.choice.as_ref(),
            &inputs,
            &kinds,
            self.all,
        );
        // An input this recording heard before records again once it's back, wanted or not.
        for take in sorted(&self.takes) {
            if let Some(input) = inputs.find(&take.id)
                && !wanted.iter().any(|w| w.id == take.id)
            {
                wanted.push(input.clone());
            }
        }
        for (rank, input) in wanted.iter().enumerate() {
            if self.open.contains_key(&input.id)
                || self.waits.get(&input.id).is_some_and(|(at, _)| now < *at)
            {
                continue;
            }
            let Some(device) = crate::mic::device(&input.id) else {
                continue;
            };
            let known = self.take(&input.id);
            let take = known.clone().unwrap_or_else(|| {
                let seq = self
                    .takes
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .len();
                let kind = kinds.get(&input.id).copied().unwrap_or(Kind::Other);
                Arc::new(Take::new(seq, rank, &input.id, &input.name, kind))
            });
            match open_device(&device, &take, self.start) {
                Ok(stream) => {
                    if known.is_some() {
                        scrawl_log(format!(
                            "Microphone {}: back at {}",
                            take.name,
                            self.at(now)
                        ));
                        if let Some(reclaim) = self.reclaims.get_mut(&take.id) {
                            reclaim.back(now);
                        }
                    } else {
                        let mut takes = self.takes.lock().unwrap_or_else(PoisonError::into_inner);
                        takes.push(Arc::clone(&take));
                        scrawl_log(format!(
                            "Microphone {} of {}: {}{}",
                            takes.len(),
                            wanted.len().max(takes.len()),
                            take.name,
                            if ms(now.saturating_duration_since(self.start)) > 1_000 {
                                format!(" from {}", self.at(now))
                            } else {
                                String::new()
                            }
                        ));
                    }
                    self.open.insert(
                        input.id.clone(),
                        Open {
                            stream,
                            opened: now,
                        },
                    );
                }
                Err(error) => {
                    self.failed(&input.id, now);
                    scrawl_log(format!(
                        "Microphone: could not open {} ({error:#})",
                        input.name
                    ));
                }
            }
        }
        true
    }

    fn ask_back(&mut self, take: &Take, now: Instant) {
        let Some(address) = crate::mic::bluetooth_address(&take.id) else {
            return;
        };
        match self.reclaims.entry(take.id.clone()).or_default().taken(now) {
            Ask::No => {}
            Ask::GiveUp => scrawl_log(format!(
                "Microphone {}: taken again; leaving it there, the other inputs record",
                take.name
            )),
            Ask::Again(n) => {
                scrawl_log(format!(
                    "Microphone {}: asking it back to this Mac ({n} of {MOST_RECLAIMS})",
                    take.name
                ));
                let name = take.name.clone();
                let _ = std::thread::Builder::new()
                    .name("scrawl-reclaim".into())
                    .spawn(move || match crate::helper::bluetooth_connect(&address) {
                        Ok(()) => scrawl_log(format!("Microphone {name}: reconnected")),
                        Err(error) => scrawl_log(format!(
                            "Microphone {name}: could not reconnect ({error:#})"
                        )),
                    });
            }
        }
    }
}

/// The worker: opens the inputs, calls `ready`, then keeps them going until `Wake::Stop` (or every
/// sender is gone), and closes them.
pub(super) fn run(
    start: Instant,
    all: bool,
    reclaim: bool,
    takes: Takes,
    wake: Receiver<Wake>,
    devices: Sender<Wake>,
    ready: impl FnOnce(),
) {
    let mut supervisor = Supervisor {
        start,
        all,
        reclaim,
        takes,
        saved: crate::mic::order(),
        choice: crate::mic::choice(),
        open: HashMap::new(),
        waits: HashMap::new(),
        reclaims: HashMap::new(),
    };
    supervisor.check(false, true);
    if supervisor.open.is_empty() {
        scrawl_log("Microphone: none could open yet; trying again as inputs come");
    }
    ready();
    let _watch = crate::mic::Watch::start(move || {
        let _ = devices.send(Wake::Devices);
    });
    let mut scanned = Instant::now();
    loop {
        let changed = match wake.recv_timeout(Duration::from_millis(500)) {
            Ok(Wake::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Wake::Devices) => true,
            Err(RecvTimeoutError::Timeout) => false,
        };
        if supervisor.check(changed, changed || scanned.elapsed() >= RESCAN) {
            scanned = Instant::now();
        }
    }
    for (_, open) in supervisor.open.drain() {
        drop(open.stream);
    }
}

/// An input's recent levels, as the capsule judges it.
struct Meter {
    read: usize,
    carry: Vec<f32>,
    /// 50 ms windows, newest last: `None` for digital silence.
    levels: VecDeque<Option<f32>>,
    sounded_at: Instant,
    alive: bool,
}

impl Meter {
    fn new(now: Instant) -> Self {
        Self {
            read: 0,
            carry: Vec::new(),
            levels: VecDeque::new(),
            sounded_at: now,
            alive: true,
        }
    }

    fn feed(&mut self, fresh: &[f32], now: Instant) {
        if fresh.iter().any(|s| s.abs() >= DEAD) {
            self.sounded_at = now;
        }
        self.carry.extend_from_slice(fresh);
        let whole = self.carry.len() / WINDOW * WINDOW;
        for window in self.carry[..whole].chunks(WINDOW) {
            self.levels.push_back(super::level(window));
            if self.levels.len() > QUIET_HISTORY {
                self.levels.pop_front();
            }
        }
        self.carry.drain(..whole);
    }

    fn sending(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.sounded_at) < DEAD_AFTER
    }

    /// Someone spoke into it in the last few seconds, by `merge`'s measure.
    fn speaking(&self) -> bool {
        let mut heard: Vec<f32> = self.levels.iter().flatten().copied().collect();
        heard.sort_by(f32::total_cmp);
        let Some(&quiet) = heard.get(heard.len() / 5) else {
            return false;
        };
        self.levels
            .iter()
            .rev()
            .take(SPEECH_RECENT)
            .flatten()
            .filter(|&&db| db >= quiet + SPEECH_OVER_QUIET_DB && db >= SPEECH_MIN_DB)
            .count()
            >= SPEECH_WINDOWS
    }
}

/// Which input (preferred first) the capsule shows: the first that's sending and heard someone
/// speak lately, as the recording will use; else the one shown while it still sends; else the
/// first that sends. Nothing sending: the one shown, and the red line says so.
pub(super) fn input_to_show(
    sending: &[bool],
    speaking: &[bool],
    showing: Option<usize>,
) -> Option<usize> {
    let n = sending.len();
    (0..n)
        .find(|&i| sending[i] && speaking[i])
        .or_else(|| showing.filter(|&i| i < n && sending[i]))
        .or_else(|| (0..n).find(|&i| sending[i]))
        .or(showing.filter(|&i| i < n))
        .or((n > 0).then_some(0))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpoolIndex {
    started_at_ms: u64,
    inputs: Vec<SpoolInput>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpoolInput {
    name: String,
    file: String,
    rank: usize,
    built_in: bool,
    seq: usize,
}

/// Every take written into the bundle as it records (`SPOOL`).
pub(super) struct Spool {
    dir: PathBuf,
    started_at_ms: u64,
    written: HashMap<usize, usize>,
    indexed: usize,
    failed: bool,
}

impl Spool {
    pub fn new(bundle: &Path, started_at_ms: u64) -> Self {
        Self {
            dir: bundle.join(SPOOL),
            started_at_ms,
            written: HashMap::new(),
            indexed: 0,
            failed: false,
        }
    }

    fn write(&mut self, list: &[Arc<Take>]) {
        if self.failed {
            return;
        }
        if let Err(error) = self.try_write(list) {
            self.failed = true;
            scrawl_log(format!(
                "Microphone: could not keep the narration on disk ({error:#})"
            ));
        }
    }

    fn try_write(&mut self, list: &[Arc<Take>]) -> Result<()> {
        use std::io::Write;
        if list.is_empty() {
            return Ok(());
        }
        if self.indexed != list.len() {
            // Never makes the bundle again once a cancel removed it.
            match std::fs::create_dir(&self.dir) {
                Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                    return Err(error.into());
                }
                _ => {}
            }
            let index = SpoolIndex {
                started_at_ms: self.started_at_ms,
                inputs: list
                    .iter()
                    .map(|take| SpoolInput {
                        name: take.name.clone(),
                        file: format!("{}.pcm", take.seq),
                        rank: take.rank,
                        built_in: take.kind == Kind::BuiltIn,
                        seq: take.seq,
                    })
                    .collect(),
            };
            let temp = self.dir.join(format!("{SPOOL_INDEX}.tmp"));
            std::fs::write(&temp, serde_json::to_vec(&index)?)?;
            std::fs::rename(&temp, self.dir.join(SPOOL_INDEX))?;
            self.indexed = list.len();
        }
        for take in list {
            let from = self.written.get(&take.seq).copied().unwrap_or(0);
            let bytes: Vec<u8> = {
                let samples = take.samples.lock().unwrap_or_else(PoisonError::into_inner);
                if samples.len() <= from {
                    continue;
                }
                self.written.insert(take.seq, samples.len());
                samples[from..]
                    .iter()
                    .flat_map(|&s| super::pcm16(s).to_le_bytes())
                    .collect()
            };
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.dir.join(format!("{}.pcm", take.seq)))?
                .write_all(&bytes)?;
        }
        Ok(())
    }
}

/// What a recording that never finished had heard (`Spool`): when it started (epoch ms) and each
/// input's name and take, preferred first.
pub fn read_spool(bundle: &Path) -> Option<(u64, Vec<(String, Vec<f32>)>)> {
    let dir = bundle.join(SPOOL);
    let mut index: SpoolIndex =
        serde_json::from_slice(&std::fs::read(dir.join(SPOOL_INDEX)).ok()?).ok()?;
    index
        .inputs
        .sort_by_key(|input| (input.rank, input.built_in, input.seq));
    let takes: Vec<(String, Vec<f32>)> = index
        .inputs
        .into_iter()
        .filter_map(|input| {
            let bytes = std::fs::read(dir.join(&input.file)).ok()?;
            let samples = bytes
                .chunks_exact(2)
                .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0)
                .collect();
            Some((input.name, samples))
        })
        .collect();
    (!takes.is_empty()).then_some((index.started_at_ms, takes))
}

/// Watches the takes while recording: the capsule's feed (`mix`), the log, the spool.
pub(super) struct Watcher {
    start: Instant,
    takes: Takes,
    /// The capsule's feed and the live words' (none when neither shows).
    mix: Option<Arc<Mutex<Vec<f32>>>>,
    spool: Option<Spool>,
    meters: HashMap<usize, Meter>,
    showing: Option<usize>,
}

impl Watcher {
    pub fn new(
        start: Instant,
        takes: Takes,
        mix: Option<Arc<Mutex<Vec<f32>>>>,
        spool: Option<Spool>,
    ) -> Self {
        Self {
            start,
            takes,
            mix,
            spool,
            meters: HashMap::new(),
            showing: None,
        }
    }

    fn look(&mut self, now: Instant) -> Vec<Arc<Take>> {
        let list = sorted(&self.takes);
        let at = super::clock(ms(now.saturating_duration_since(self.start)));
        for take in &list {
            let meter = self
                .meters
                .entry(take.seq)
                .or_insert_with(|| Meter::new(now));
            {
                let samples = take.samples.lock().unwrap_or_else(PoisonError::into_inner);
                meter.feed(samples.get(meter.read..).unwrap_or(&[]), now);
                meter.read = samples.len();
            }
            let sending = meter.sending(now);
            if sending != meter.alive {
                meter.alive = sending;
                scrawl_log(if sending {
                    format!("Microphone {}: sound again at {at}", take.name)
                } else {
                    format!("Microphone {}: no sound from {at}", take.name)
                });
            }
        }
        let sending: Vec<bool> = list
            .iter()
            .map(|t| self.meters[&t.seq].sending(now))
            .collect();
        let speaking: Vec<bool> = list
            .iter()
            .map(|t| self.meters[&t.seq].speaking())
            .collect();
        let showing = self
            .showing
            .and_then(|seq| list.iter().position(|t| t.seq == seq));
        if let Some(next) = input_to_show(&sending, &speaking, showing) {
            let take = &list[next];
            if self.showing != Some(take.seq) {
                if self.showing.is_some() {
                    scrawl_log(format!("Live audio: showing {} from {at}", take.name));
                }
                self.showing = Some(take.seq);
            }
            let Some(mix) = &self.mix else {
                return list;
            };
            let samples = take.samples.lock().unwrap_or_else(PoisonError::into_inner);
            let mut mix = mix.lock().unwrap_or_else(PoisonError::into_inner);
            if samples.len() > mix.len() {
                let from = mix.len();
                mix.extend_from_slice(&samples[from..]);
            }
        }
        list
    }

    /// Runs until `done`, then writes the spool one last time.
    pub fn spawn(mut self, done: Arc<AtomicBool>) -> Option<std::thread::JoinHandle<()>> {
        std::thread::Builder::new()
            .name("scrawl-audio-watch".into())
            .spawn(move || {
                let mut looks = 0_u32;
                loop {
                    std::thread::sleep(LOOK);
                    let finished = done.load(Ordering::Acquire);
                    let list = self.look(Instant::now());
                    looks += 1;
                    if let Some(spool) = &mut self.spool
                        && (finished || looks % LOOKS_PER_SPOOL == 0)
                    {
                        spool.write(&list);
                    }
                    if finished {
                        break;
                    }
                }
            })
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: usize = SAMPLE_RATE as usize;

    #[test]
    fn a_gap_in_what_an_input_sent_is_silence_so_its_take_stays_on_the_clock() {
        let at = |s: f64| Duration::from_secs_f64(s);
        let mut take = Vec::new();
        // Opened 0.3 s in: silence before its first samples, however short.
        place(&mut take, &[0.5; 1_600], at(0.4), true);
        assert_eq!(take.len(), 6_400);
        assert_eq!(take[4_799], 0.0);
        assert_eq!(take[4_800], 0.5);
        // A callback a little late: jitter, nothing added.
        place(&mut take, &[0.5; 1_600], at(0.6), false);
        assert_eq!(take.len(), SECOND / 2);
        // Gone for 10 s (AirPods on the iPhone), then back: its words land where they were said.
        place(&mut take, &[0.25; 1_600], at(10.7), false);
        assert_eq!(take.len(), (10.7 * SECOND as f64) as usize);
        assert_eq!(take[(10.6 * SECOND as f64) as usize - 1], 0.0);
        assert_eq!(*take.last().unwrap(), 0.25);
        // Never cut: a take ahead of the clock keeps everything.
        place(&mut take, &[0.1; 1_600], at(1.0), false);
        assert_eq!(*take.last().unwrap(), 0.1);
    }

    #[test]
    fn the_capsule_shows_the_input_the_recording_will_use() {
        // Both send and both hear you: the preferred one.
        assert_eq!(
            input_to_show(&[true, true], &[true, true], Some(1)),
            Some(0)
        );
        // AirPods taken: they send nothing, so the Mac's microphone, and back once they hear you.
        assert_eq!(
            input_to_show(&[false, true], &[false, true], Some(0)),
            Some(1)
        );
        assert_eq!(
            input_to_show(&[true, true], &[true, true], Some(1)),
            Some(0)
        );
        // AirPods still connected but out of reach (only hiss): the input that hears you.
        assert_eq!(
            input_to_show(&[true, true], &[false, true], Some(0)),
            Some(1)
        );
        // A pause: whoever is shown stays while it sends.
        assert_eq!(
            input_to_show(&[true, true], &[false, false], Some(1)),
            Some(1)
        );
        assert_eq!(input_to_show(&[true, true], &[false, false], None), Some(0));
        // Nothing sends: the one shown, so the red line says so.
        assert_eq!(
            input_to_show(&[false, false], &[false, false], Some(1)),
            Some(1)
        );
        assert_eq!(input_to_show(&[], &[], None), None);
    }

    #[test]
    fn a_meter_hears_speech_over_its_own_quiet_and_not_digital_silence() {
        let now = Instant::now();
        let mut meter = Meter::new(now);
        let hiss: Vec<f32> = (0..5 * SECOND)
            .map(|i| if i % 2 == 0 { 0.001 } else { -0.001 })
            .collect();
        meter.feed(&hiss, now);
        assert!(!meter.speaking());
        assert!(meter.sending(now));
        let speech: Vec<f32> = (0..SECOND).map(|i| 0.1 * (i as f32 * 0.2).sin()).collect();
        meter.feed(&speech, now);
        assert!(meter.speaking());
        // Zeros only: it stops sending once they've gone on long enough.
        let later = now + DEAD_AFTER * 2;
        meter.feed(&vec![0.0; 4 * SECOND], later);
        assert!(!meter.sending(later));
        assert!(!meter.speaking(), "3 s of zeros since the words");
    }

    #[test]
    fn airpods_are_asked_back_a_few_times_but_never_fought_over() {
        let now = Instant::now();
        let mut reclaim = Reclaim::default();
        assert_eq!(reclaim.taken(now), Ask::Again(1));
        // Back, and kept for a while: asked again when taken again.
        reclaim.back(now + Duration::from_secs(5));
        assert_eq!(reclaim.taken(now + Duration::from_secs(120)), Ask::Again(2));
        // Back and taken within seconds, twice: someone wants them there.
        reclaim.back(now + Duration::from_secs(125));
        assert_eq!(reclaim.taken(now + Duration::from_secs(130)), Ask::Again(3));
        reclaim.back(now + Duration::from_secs(135));
        assert_eq!(reclaim.taken(now + Duration::from_secs(140)), Ask::GiveUp);
        assert_eq!(reclaim.taken(now + Duration::from_secs(400)), Ask::No);

        let mut often = Reclaim::default();
        for n in 1..=MOST_RECLAIMS {
            assert_eq!(
                often.taken(now + Duration::from_secs(u64::from(n) * 100)),
                Ask::Again(n)
            );
        }
        assert_eq!(often.taken(now + Duration::from_secs(1_000)), Ask::GiveUp);
    }

    #[test]
    fn the_spool_keeps_every_take_so_a_crash_loses_no_narration() {
        let dir = std::env::temp_dir().join(format!("scrawl-spool-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mac = Arc::new(Take::new(
            0,
            0,
            "BuiltInMicrophoneDevice",
            "MacBook",
            Kind::BuiltIn,
        ));
        let airpods = Arc::new(Take::new(1, 0, "34-0E:input", "AirPods", Kind::Bluetooth));
        let mut spool = Spool::new(&dir, 1_234);
        mac.samples.lock().unwrap().extend([0.5; 800]);
        spool.write(&[Arc::clone(&mac)]);
        mac.samples.lock().unwrap().extend([0.25; 800]);
        airpods.samples.lock().unwrap().extend([0.0; 400]);
        spool.write(&[Arc::clone(&mac), Arc::clone(&airpods)]);
        let (started, takes) = read_spool(&dir).unwrap();
        assert_eq!(started, 1_234);
        // Preferred first: AirPods ahead of the Mac's own microphone at the same place.
        assert_eq!(takes[0].0, "AirPods");
        assert_eq!(takes[0].1.len(), 400);
        assert_eq!(takes[1].1.len(), 1_600);
        assert_eq!(takes[1].1[0], 0.5);
        assert!((takes[1].1[1_599] - 0.25).abs() < 1e-4);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
