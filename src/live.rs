//! Recordings that are live right now, in every Scrawl process on this Mac.
//!
//! The app records one capture at a time for the person at the keyboard, and `scrawl record` runs
//! any number beside it (an agent filming a window for a video). Each says here what it holds, so
//! the others keep out of its way: the bundle it writes (recovery and an install leave it alone),
//! the microphone and the cabled iPhone (one recording each, the person's first).
//!
//! A recording holds `live/<id>.lock` for as long as it runs or builds. The kernel lets go when
//! the process ends, however it ends, so an entry never outlives its recording. What it holds is
//! in `live/<id>.json`, and `live/<id>.yield` asks it to stop early. The one app holds
//! `live/app.lock` the same way.

use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use crate::capture::scrawl_log;

/// How long the app waits for a `scrawl record` to let go of the iPhone.
const PHONE_PATIENCE: Duration = Duration::from_secs(3);
/// A lock with no entry beside it is left alone this long: its recording may be about to write one.
const LEFTOVER: Duration = Duration::from_secs(60);
const APP: &str = "app";

static NEXT: AtomicU64 = AtomicU64::new(0);
static IS_HOST: OnceLock<bool> = OnceLock::new();

/// What a recording holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Claim {
    pub pid: u32,
    pub started_ms: u64,
    /// The app's own (the person's), which `scrawl record` gives way to.
    pub app: bool,
    /// The bundle it records into, until that is built.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle: Option<PathBuf>,
    /// It has stopped recording and is building the bundle.
    pub building: bool,
    /// It records the microphone.
    pub voice: bool,
    /// The cabled iPhone it shows or records: its id, or empty for whichever is cabled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iphone: Option<String>,
    /// The `scrawl record` it records for, when the recorder isn't that process
    /// (`crate::recorder`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub for_pid: Option<u32>,
}

impl Claim {
    fn same_phone(&self, other: &Claim) -> bool {
        match (&self.iphone, &other.iphone) {
            (Some(mine), Some(theirs)) => mine.is_empty() || theirs.is_empty() || mine == theirs,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub id: String,
    #[serde(flatten)]
    pub claim: Claim,
}

impl Entry {
    /// The app's comes first, then whichever began earlier.
    fn rank(&self) -> (bool, u64, &str) {
        (!self.claim.app, self.claim.started_ms, &self.id)
    }

    pub fn who(&self) -> String {
        let name = if self.claim.app {
            "Scrawl"
        } else {
            "scrawl record"
        };
        format!("{name} (pid {})", self.claim.for_pid.unwrap_or(self.claim.pid))
    }

    /// One line for `scrawl live`.
    pub fn describe(&self, now_ms: u64) -> String {
        let claim = &self.claim;
        let what = match (&claim.bundle, claim.building, &claim.iphone) {
            (Some(_), true, _) => "is building a capture",
            (Some(_), false, _) if claim.voice => "is recording with the microphone",
            (Some(_), false, _) => "is recording without sound",
            (None, _, Some(_)) => "has the iPhone",
            (None, _, None) => "is busy",
        };
        let seconds = now_ms.saturating_sub(claim.started_ms) / 1000;
        let age = format!("{}:{:02}", seconds / 60, seconds % 60);
        match &claim.bundle {
            Some(bundle) => format!("{} {what}, {age}: {}", self.who(), bundle.display()),
            None => format!("{} {what}, {age}", self.who()),
        }
    }
}

/// The iPhone is someone else's for now.
#[derive(Debug)]
pub struct Busy(pub Entry);

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} has the iPhone: try again when it's done.",
            self.0.who()
        )
    }
}

impl std::error::Error for Busy {}

#[derive(Debug)]
pub struct Registry {
    dir: PathBuf,
}

impl Registry {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The one every Scrawl on this Mac shares, beside the built-in captures folder wherever
    /// captures are kept. Tests have none, so they never meet a real recording.
    pub fn shared() -> Option<Self> {
        (!cfg!(test)).then(|| Self::at(crate::handoff::builtin_captures_dir().with_file_name("live")))
    }

    fn file(&self, id: &str, kind: &str) -> PathBuf {
        self.dir.join(format!("{id}.{kind}"))
    }

    /// A recording begins: it is listed until the returned guard is dropped or its process ends.
    pub fn begin(&self, mut claim: Claim) -> std::io::Result<Live> {
        fs::create_dir_all(&self.dir)?;
        claim.pid = std::process::id();
        claim.started_ms = crate::now_epoch_ms();
        claim.bundle = claim
            .bundle
            .map(|bundle| std::path::absolute(&bundle).unwrap_or(bundle));
        // Padded, so two that begin in the same millisecond still sort in the order they began.
        let id = format!(
            "{}-{:x}-{:06}",
            claim.started_ms,
            claim.pid,
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let lock = File::create(self.file(&id, "lock"))?;
        lock.try_lock()?;
        let live = Live {
            registry: Self::at(&self.dir),
            id,
            claim,
            _lock: lock,
        };
        live.write()?;
        Ok(live)
    }

    /// Every live recording, the app's first and then oldest first. What a dead process left
    /// behind is cleared on the way.
    pub fn all(&self) -> Vec<Entry> {
        let Ok(files) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        for path in files.flatten().map(|file| file.path()) {
            let (Some(id), Some(kind)) = (
                path.file_stem().and_then(|stem| stem.to_str()),
                path.extension().and_then(|kind| kind.to_str()),
            ) else {
                continue;
            };
            // The recorder's own files (`crate::recorder`), which it clears itself.
            if id == APP || id.starts_with(crate::recorder::FILES) {
                continue;
            }
            if kind != "json" {
                // Old enough that its recording, had it lived, would have written its entry.
                if !self.file(id, "json").exists()
                    && older_than(&path, LEFTOVER)
                    && !self.held(id)
                {
                    let _ = fs::remove_file(&path);
                }
                continue;
            }
            if !self.held(id) {
                self.clear(id);
                continue;
            }
            let claim = fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Claim>(&bytes).ok());
            if let Some(claim) = claim {
                entries.push(Entry {
                    id: id.to_owned(),
                    claim,
                });
            }
        }
        entries.sort_by(|a, b| a.rank().cmp(&b.rank()));
        entries
    }

    /// Whether a recording into `bundle` is still running or building.
    pub fn holds(&self, bundle: &Path) -> bool {
        let wanted = fs::canonicalize(bundle).unwrap_or_else(|_| bundle.to_owned());
        self.all().iter().any(|entry| {
            entry.claim.bundle.as_deref().is_some_and(|held| {
                held == bundle || fs::canonicalize(held).is_ok_and(|held| held == wanted)
            })
        })
    }

    /// Whether a process holds `<id>.lock`: taking it shared works only when none does, and it's
    /// let go again as the file closes.
    fn held(&self, id: &str) -> bool {
        File::open(self.file(id, "lock")).is_ok_and(|lock| lock.try_lock_shared().is_err())
    }

    fn clear(&self, id: &str) {
        for kind in ["json", "yield", "lock"] {
            let _ = fs::remove_file(self.file(id, kind));
        }
    }

    fn ask_to_yield(&self, entry: &Entry) {
        let _ = fs::write(self.file(&entry.id, "yield"), "");
    }

    /// Takes the cabled iPhone for a mirror or a recording. The app's comes first: a
    /// `scrawl record` that has the phone is asked to stop and given `patience` to let go.
    /// `scrawl record` itself is refused while another recording has the phone.
    pub fn hold_iphone(
        &self,
        device: Option<&str>,
        app: bool,
        patience: Duration,
    ) -> Result<Option<Live>, Busy> {
        let claim = Claim {
            app,
            iphone: Some(device.unwrap_or_default().to_owned()),
            ..Claim::default()
        };
        let Ok(live) = self.begin(claim) else {
            return Ok(None);
        };
        let phone = |claim: &Claim| claim.same_phone(&live.claim);
        if !app {
            return match live.behind(phone) {
                Some(holder) => Err(Busy(holder)),
                None => Ok(Some(live)),
            };
        }
        let deadline = Instant::now() + patience;
        loop {
            let asked = live.make_way(phone);
            if asked.is_empty() {
                break;
            }
            if Instant::now() >= deadline {
                scrawl_log(format!("live: {} kept the iPhone", asked[0].who()));
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(Some(live))
    }

    /// The one app on this Mac holds `app.lock` until it ends. A restart overlaps for a moment,
    /// so the new one waits `patience` for the old one to go.
    fn become_host(&self, patience: Duration) -> bool {
        let lock = fs::create_dir_all(&self.dir).and_then(|()| {
            File::options()
                .create(true)
                .append(true)
                .open(self.file(APP, "lock"))
        });
        // A folder that can't be written is no reason to keep Scrawl from starting.
        let Ok(lock) = lock else {
            return true;
        };
        // Never less than a moment: `host_pid` looks at this lock, for an instant.
        let deadline = Instant::now() + patience.max(Duration::from_millis(60));
        loop {
            match lock.try_lock() {
                Ok(()) => {
                    let _ = fs::write(self.file(APP, "pid"), std::process::id().to_string());
                    // Held until this process ends.
                    std::mem::forget(lock);
                    return true;
                }
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(TryLockError::WouldBlock) => return false,
                Err(TryLockError::Error(_)) => return true,
            }
        }
    }

    /// The app's process, while it runs: what it wrote when it took `app.lock`, as long as that
    /// is still held.
    fn host_pid(&self) -> Option<u32> {
        if !self.held(APP) {
            return None;
        }
        fs::read_to_string(self.file(APP, "pid"))
            .ok()?
            .trim()
            .parse()
            .ok()
    }
}

fn older_than(path: &Path, age: Duration) -> bool {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|since| since > age)
}

/// A live recording's place in the registry.
#[derive(Debug)]
pub struct Live {
    registry: Registry,
    id: String,
    claim: Claim,
    _lock: File,
}

impl Live {
    fn write(&self) -> std::io::Result<()> {
        // Whole or not at all: a reader never meets half an entry.
        let path = self.registry.file(&self.id, "json");
        let draft = self.registry.file(&self.id, "json.tmp");
        fs::write(&draft, serde_json::to_vec(&self.claim)?)?;
        fs::rename(&draft, &path)
    }

    pub fn set(&mut self, change: impl FnOnce(&mut Claim)) {
        change(&mut self.claim);
        if let Err(error) = self.write() {
            scrawl_log(format!("live: could not update {}: {error}", self.id));
        }
    }

    /// The recording has stopped and its bundle is being built: the microphone and the phone are
    /// free again, the bundle is still its own.
    pub fn building(&mut self) {
        self.set(|claim| {
            claim.building = true;
            claim.voice = false;
            claim.iphone = None;
        });
    }

    /// Whether the person's recording wants what this one holds.
    pub fn asked_to_yield(&self) -> bool {
        self.registry.file(&self.id, "yield").exists()
    }

    fn others(&self) -> Vec<Entry> {
        let mut all = self.registry.all();
        all.retain(|entry| entry.id != self.id);
        all
    }

    /// Another recording that holds what `wants` picks and comes before this one.
    pub fn behind(&self, wants: impl Fn(&Claim) -> bool) -> Option<Entry> {
        let mine = (!self.claim.app, self.claim.started_ms, self.id.as_str());
        self.others()
            .into_iter()
            .find(|entry| wants(&entry.claim) && entry.rank() < mine)
    }

    /// The person's recording takes what `wants` picks: every `scrawl record` holding it is
    /// asked to stop. Returns those asked.
    pub fn make_way(&self, wants: impl Fn(&Claim) -> bool) -> Vec<Entry> {
        let mut asked = self.others();
        asked.retain(|entry| !entry.claim.app && wants(&entry.claim));
        for entry in &asked {
            self.registry.ask_to_yield(entry);
        }
        asked
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.registry.clear(&self.id);
    }
}

/// A recording begins. `None` when the registry can't be written: it records all the same, unlisted.
pub fn begin(claim: Claim) -> Option<Live> {
    Registry::shared()?
        .begin(claim)
        .inspect_err(|error| scrawl_log(format!("live: could not list this recording: {error}")))
        .ok()
}

pub fn all() -> Vec<Entry> {
    Registry::shared().map_or_else(Vec::new, |registry| registry.all())
}

pub fn holds(bundle: &Path) -> bool {
    Registry::shared().is_some_and(|registry| registry.holds(bundle))
}

/// A recording that has an iPhone, for `scrawl record --iphone` to give way to before it touches
/// the phone at all.
pub fn iphone_holder() -> Option<Entry> {
    all().into_iter().find(|entry| entry.claim.iphone.is_some())
}

pub fn hold_iphone(device: Option<&str>, app: bool) -> Result<Option<Live>, Busy> {
    match Registry::shared() {
        Some(registry) => registry.hold_iphone(device, app, PHONE_PATIENCE),
        None => Ok(None),
    }
}

/// Whether this process is the one Scrawl app on this Mac, decided on the first call. Any other
/// (a second `scrawl app`, `scrawl preview`) leaves the shortcuts and the background work to it.
pub fn host(patience: Duration) -> bool {
    *IS_HOST
        .get_or_init(|| Registry::shared().is_none_or(|registry| registry.become_host(patience)))
}

/// This process shows a window and is not the app, whether or not one runs (`scrawl preview`).
pub fn guest() {
    let _ = IS_HOST.set(false);
}

/// Whether this process is that app (`false` for the command-line tool).
pub fn is_host() -> bool {
    IS_HOST.get().copied().unwrap_or(false)
}

/// Whether this process shows a window beside the app (`guest`): it never records.
pub fn is_guest() -> bool {
    IS_HOST.get() == Some(&false)
}

/// The running app's process.
pub fn host_pid() -> Option<u32> {
    Registry::shared()?.host_pid()
}

/// The running app's process when it isn't this one: `scrawl record` beside the app.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn other_app() -> Option<u32> {
    host_pid().filter(|_| !is_host())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry(name: &str) -> Registry {
        let dir = std::env::temp_dir().join(format!(
            "scrawl-live-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        Registry::at(dir)
    }

    fn recording(bundle: &str) -> Claim {
        Claim {
            bundle: Some(PathBuf::from(bundle)),
            ..Claim::default()
        }
    }

    #[test]
    fn a_recording_is_listed_while_it_lives() {
        let registry = registry("listed");
        assert!(registry.all().is_empty());
        let first = registry.begin(recording("/tmp/a.scrawl")).unwrap();
        let second = registry.begin(recording("/tmp/b.scrawl")).unwrap();
        let bundles = |registry: &Registry| -> Vec<PathBuf> {
            registry
                .all()
                .into_iter()
                .filter_map(|entry| entry.claim.bundle)
                .collect()
        };
        assert_eq!(bundles(&registry).len(), 2);
        assert!(registry.holds(Path::new("/tmp/a.scrawl")));
        drop(first);
        assert_eq!(bundles(&registry), [PathBuf::from("/tmp/b.scrawl")]);
        assert!(!registry.holds(Path::new("/tmp/a.scrawl")));
        drop(second);
        assert!(registry.all().is_empty());
        assert_eq!(fs::read_dir(&registry.dir).unwrap().count(), 0);
    }

    #[test]
    fn what_a_dead_process_left_is_cleared() {
        let registry = registry("dead");
        fs::create_dir_all(&registry.dir).unwrap();
        // An entry whose lock nobody holds: its process is gone.
        fs::write(registry.file("gone", "lock"), "").unwrap();
        fs::write(
            registry.file("gone", "json"),
            serde_json::to_vec(&recording("/tmp/gone.scrawl")).unwrap(),
        )
        .unwrap();
        fs::write(registry.file("gone", "yield"), "").unwrap();
        // A fresh lock without an entry is a recording about to write one.
        fs::write(registry.file("starting", "lock"), "").unwrap();
        let old = File::create(registry.file("abandoned", "lock")).unwrap();
        old.set_modified(SystemTime::now() - LEFTOVER * 2).unwrap();
        drop(old);
        assert!(registry.all().is_empty());
        let mut left: Vec<String> = fs::read_dir(&registry.dir)
            .unwrap()
            .map(|file| file.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["starting.lock"]);
    }

    #[test]
    fn the_microphone_goes_to_the_app_then_to_whoever_began_first() {
        let registry = registry("voice");
        let voice = |claim: &Claim| claim.voice;
        let spoken = || Claim {
            voice: true,
            ..recording("/tmp/v.scrawl")
        };
        let first = registry.begin(spoken()).unwrap();
        let mut second = registry.begin(spoken()).unwrap();
        assert!(first.behind(voice).is_none());
        assert_eq!(second.behind(voice).map(|entry| entry.id), Some(first.id.clone()));
        // It goes on without sound, and no longer counts as holding the microphone.
        second.set(|claim| claim.voice = false);
        let app = registry
            .begin(Claim {
                app: true,
                ..spoken()
            })
            .unwrap();
        assert!(app.behind(voice).is_none());
        assert_eq!(first.behind(voice).map(|entry| entry.id), Some(app.id.clone()));
        // The person's recording asks the command's to stop, and only the one with the microphone.
        assert!(!first.asked_to_yield());
        let asked = app.make_way(voice);
        assert_eq!(asked.len(), 1);
        assert!(first.asked_to_yield() && !second.asked_to_yield());
    }

    #[test]
    fn building_frees_the_microphone_and_keeps_the_bundle() {
        let registry = registry("building");
        let mut live = registry
            .begin(Claim {
                voice: true,
                iphone: Some(String::new()),
                ..recording("/tmp/built.scrawl")
            })
            .unwrap();
        live.building();
        let listed = registry.all();
        assert_eq!(listed.len(), 1);
        let claim = &listed[0].claim;
        assert!(claim.building && !claim.voice && claim.iphone.is_none());
        assert!(registry.holds(Path::new("/tmp/built.scrawl")));
        assert!(listed[0].describe(claim.started_ms + 65_000).contains("is building a capture, 1:05"));
    }

    #[test]
    fn scrawl_record_is_refused_the_iphone_another_recording_has() {
        let registry = registry("phone");
        let none = Duration::ZERO;
        let first = registry.hold_iphone(Some("A"), false, none).unwrap().unwrap();
        // Another phone is free; the same one, or "whichever is cabled", is not.
        assert!(registry.hold_iphone(Some("B"), false, none).is_ok());
        let refused = registry.hold_iphone(Some("A"), false, none).unwrap_err();
        assert_eq!(refused.0.id, first.id);
        assert!(refused.to_string().starts_with("scrawl record (pid "));
        assert!(registry.hold_iphone(None, false, none).is_err());
        // A refusal leaves nothing behind.
        assert_eq!(registry.all().len(), 1);
        drop(first);
        assert!(registry.hold_iphone(Some("A"), false, none).is_ok());
    }

    #[test]
    fn the_app_takes_the_iphone_from_scrawl_record() {
        let registry = registry("take");
        let command = registry.hold_iphone(None, false, Duration::ZERO).unwrap().unwrap();
        let dir = registry.dir.clone();
        let app = std::thread::spawn(move || {
            let began = Instant::now();
            let held = Registry::at(dir).hold_iphone(Some("A"), true, Duration::from_secs(5));
            (held.unwrap().unwrap(), began.elapsed())
        });
        // `scrawl record` polls for the request, stops and lets go.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !command.asked_to_yield() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(command.asked_to_yield());
        drop(command);
        let (held, waited) = app.join().unwrap();
        assert!(waited < Duration::from_secs(4), "waited {waited:?}");
        // Now it's the app's, and the command is refused.
        let refused = registry.hold_iphone(Some("A"), false, Duration::ZERO).unwrap_err();
        assert_eq!(refused.0.id, held.id);
        assert!(refused.to_string().starts_with("Scrawl (pid "));
    }

    #[test]
    fn the_app_does_not_wait_forever_for_the_iphone() {
        let registry = registry("patience");
        let command = registry.hold_iphone(None, false, Duration::ZERO).unwrap().unwrap();
        let began = Instant::now();
        let app = registry.hold_iphone(None, true, Duration::from_millis(60));
        assert!(app.unwrap().is_some());
        assert!(began.elapsed() < Duration::from_secs(2));
        assert!(command.asked_to_yield());
    }

    #[test]
    fn one_app_at_a_time() {
        let registry = registry("host");
        assert_eq!(registry.host_pid(), None);
        assert!(registry.become_host(Duration::ZERO));
        assert_eq!(registry.host_pid(), Some(std::process::id()));
        assert!(!registry.become_host(Duration::from_millis(60)));
        // The app's own lock is not a recording.
        assert!(registry.all().is_empty());
        assert!(registry.file(APP, "lock").exists());
    }
}
