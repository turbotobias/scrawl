//! One process per build of Scrawl uses ScreenCaptureKit.
//!
//! macOS gives ScreenCaptureKit to a program file, not to each of its processes. When two
//! processes of one build use it at once, a listing or a screenshot in one of them never answers
//! (30 s), and when either exits, the other's video ends there, with no error. A `scrawl windows`
//! in a second process was enough (measured on macOS 27). Another app, another build, even a copy
//! of the same build at another path does not do this, and nor does a CoreGraphics screenshot.
//!
//! So every screen recording of one build runs in a single process, the recorder: the app while
//! it runs, else a `scrawl recorder` that the first `scrawl record` starts and that leaves once
//! it has had nothing to record for a moment. `scrawl record` itself only asks, waits and prints:
//! JSON lines over `live/rec-<build>.sock`. The recorder holds `live/rec-<build>.lock` until its
//! process ends, so the next one never overlaps it. Any other process leaves ScreenCaptureKit
//! alone (`mine`): a probe or a screenshot takes the role first, or goes without.
//!
//! The socket is the person's own (their folder, their user). It lets a process of theirs have
//! the screen recorded without a Screen Recording grant of its own, which `open -a Scrawl --args
//! record` already did.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Exit status for "busy right now, try again".
pub const BUSY: i32 = 75;

/// What a recorder's files in `live/` begin with: the live recordings' own sweep passes over them.
pub const FILES: &str = "rec-";

/// What `scrawl record` asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Request {
    /// Part of a window title or app name. Without one, the display under the pointer.
    pub window: Option<String>,
    pub seconds: u64,
    /// `--mic`: honoured by a `scrawl recorder` when no other recording has the microphone,
    /// never by the app, whose own recording is the one with sound.
    pub mic: bool,
    pub note: Option<String>,
    /// The bundle to write, as an absolute path.
    pub out: PathBuf,
    /// The process that asks, for `scrawl live`.
    pub pid: u32,
}

/// A recording has begun.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Started {
    /// "Safari’s window", "the screen".
    pub what: String,
    pub mic: bool,
    /// Why it has no sound though `--mic` asked for it.
    pub silent_because: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub message: String,
    /// The exit status `scrawl record` ends with.
    pub code: i32,
}

impl Failure {
    pub fn busy(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: BUSY,
        }
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        Self {
            message: format!("{error:#}"),
            code: 1,
        }
    }
}

/// Why a recording ends before its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// `scrawl record` asked (Ctrl-C), or went away.
    Asked,
    /// The recorder is leaving: the app started, and records from now on.
    Leaving,
}

/// A recording that was built.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recorded {
    /// The bundle's `summary.md`.
    pub summary: String,
    /// Why it is shorter than asked for, unless `scrawl record` ended it itself.
    pub cut_short: Option<String>,
}

/// Records what a `Request` asks for in this process, until its time is up or the first closure
/// says stop. The second closure is told once what is being recorded, as the recording begins.
pub type Record = dyn Fn(&Request, &dyn Fn() -> Option<Stop>, &dyn Fn(Started)) -> Result<Recorded, Failure>
    + Send
    + Sync;

/// What came of asking.
pub enum Asked {
    Done(Recorded),
    Failed(Failure),
    /// No recorder could be started: this process has the role for as long as it holds this, and
    /// records itself.
    Yourself(Role),
}

#[cfg(unix)]
pub use unix::{Role, ask, mine, ready, serve_app, serve_until_idle};

#[cfg(not(unix))]
pub use other::{Role, ask, mine, ready, serve_app, serve_until_idle};

/// Windows records in the process that was asked, as it always has.
#[cfg(not(unix))]
mod other {
    use super::{Asked, Record, Request, Started};

    pub struct Role;

    pub fn ask(_: &Request, _: &dyn Fn() -> bool, _: &dyn Fn(&Started)) -> Asked {
        Asked::Yourself(Role)
    }

    pub fn serve_app(_: std::sync::Arc<Record>) {}

    pub fn serve_until_idle(_: std::sync::Arc<Record>) {}

    pub fn ready(_: std::time::Duration) -> bool {
        true
    }

    pub fn mine() -> bool {
        true
    }
}

#[cfg(unix)]
mod unix {
    use std::fs::{self, File, TryLockError};
    use std::hash::{Hash, Hasher};
    use std::io::{BufRead, BufReader, ErrorKind, Write};
    use std::net::Shutdown;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Condvar, Mutex, PoisonError};
    use std::time::{Duration, Instant, SystemTime};

    use serde::{Deserialize, Serialize};

    use super::{Asked, FILES, Failure, Record, Recorded, Request, Started, Stop};
    use crate::capture::scrawl_log;

    /// How long a `scrawl recorder` with nothing to record stays for the next request.
    const IDLE: Duration = Duration::from_secs(3);
    /// How many recordings a recorder runs at once: each can hold hundreds of megabytes of
    /// candidate frames.
    const MOST: usize = 6;
    /// How long `scrawl record` looks for a recorder before it gives up.
    const FIND: Duration = Duration::from_secs(10);
    /// How long the app's wish for the role stays written without being written again.
    const WISH: Duration = Duration::from_secs(2);

    /// This process holds the role.
    static MINE: AtomicBool = AtomicBool::new(false);
    /// The app has the role, or needs none (tests).
    static READY: AtomicBool = AtomicBool::new(false);

    #[derive(Debug, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    enum Reply {
        /// The recorder took the request. Without this line, nothing was done with it.
        Accepted,
        Started(Started),
        Done {
            summary: String,
            #[serde(default)]
            cut_short: Option<String>,
        },
        Failed(Failure),
    }

    /// The files of one build's recorder in `live/`.
    #[derive(Debug, Clone)]
    struct Recorder {
        dir: PathBuf,
        key: String,
    }

    impl Recorder {
        /// This build's, beside the live recordings. Tests have none.
        fn shared() -> Option<Self> {
            static SHARED: std::sync::OnceLock<Option<Recorder>> = std::sync::OnceLock::new();
            SHARED
                .get_or_init(|| {
                    if cfg!(test) {
                        return None;
                    }
                    // A build is its file: an install or a rebuild is another one.
                    let exe = std::env::current_exe().ok()?;
                    let exe = fs::canonicalize(&exe).unwrap_or(exe);
                    let meta = fs::metadata(&exe).ok()?;
                    let mut hasher = std::hash::DefaultHasher::new();
                    exe.hash(&mut hasher);
                    meta.len().hash(&mut hasher);
                    meta.modified().ok()?.hash(&mut hasher);
                    Some(Self {
                        dir: crate::handoff::builtin_captures_dir().with_file_name("live"),
                        key: format!("{:012x}", hasher.finish() & 0xffff_ffff_ffff),
                    })
                })
                .clone()
        }

        fn file(&self, kind: &str) -> PathBuf {
            self.dir.join(format!("{FILES}{}.{kind}", self.key))
        }

        /// Takes the role if no process has it.
        fn take(&self) -> Option<Role> {
            use std::os::unix::fs::MetadataExt;
            fs::create_dir_all(&self.dir).ok()?;
            let path = self.file("lock");
            // A look at the lock (`held`, `sweep`) has it for an instant: try more than once.
            for _ in 0..5 {
                let lock = File::options()
                    .create(true)
                    .append(true)
                    .open(&path)
                    .ok()?;
                match lock.try_lock() {
                    Ok(()) => {
                        // It counts on the file that is there now, not on one a sweep took away
                        // in between.
                        let there = fs::metadata(&path).ok().zip(lock.metadata().ok());
                        if there.is_some_and(|(at, held)| {
                            (at.dev(), at.ino()) == (held.dev(), held.ino())
                        }) {
                            return Some(Role {
                                recorder: Some(self.clone()),
                                _lock: Some(lock),
                            });
                        }
                    }
                    Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
                    Err(TryLockError::Error(_)) => return None,
                }
            }
            None
        }

        /// Clears what the recorders of other builds left, when no process has their role: every
        /// install is another build, and an app that is stopped leaves its socket.
        fn sweep(&self) {
            let Ok(files) = fs::read_dir(&self.dir) else {
                return;
            };
            for path in files.flatten().map(|file| file.path()) {
                let Some(key) = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.strip_prefix(FILES))
                    .and_then(|name| name.strip_suffix(".lock"))
                    .filter(|key| *key != self.key)
                else {
                    continue;
                };
                let other = Self {
                    dir: self.dir.clone(),
                    key: key.to_owned(),
                };
                // Held while its files go: a recorder of that build that starts now finds its
                // lock gone and makes another (`take`).
                if File::open(&path).is_ok_and(|lock| lock.try_lock().is_ok()) {
                    for kind in ["sock", "stop", "lock"] {
                        let _ = fs::remove_file(other.file(kind));
                    }
                }
            }
        }

        /// Whether a process has the role.
        fn held(&self) -> bool {
            File::open(self.file("lock")).is_ok_and(|lock| lock.try_lock_shared().is_err())
        }

        /// The app is waiting for the role (`serve_app`).
        fn wanted(&self) -> bool {
            fs::metadata(self.file("stop"))
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|written| SystemTime::now().duration_since(written).ok())
                .is_some_and(|since| since < WISH)
        }

        /// Asks whoever has the role to record, starting a recorder with `start_one` when
        /// nobody has it.
        fn ask(
            &self,
            request: &Request,
            stop: &dyn Fn() -> bool,
            started: &dyn Fn(&Started),
            start_one: &dyn Fn(),
        ) -> Asked {
            let deadline = Instant::now() + FIND;
            let mut started_one: Option<Instant> = None;
            loop {
                match UnixStream::connect(self.file("sock")) {
                    Ok(stream) => {
                        if let Some(asked) = talk(stream, request, stop, started) {
                            return asked;
                        }
                    }
                    // The path is too long for a socket: no recorder listens there.
                    Err(error) if error.kind() == ErrorKind::InvalidInput => break,
                    Err(_) => {
                        // Nobody listens. With nobody in the role either, start a recorder (and
                        // again, should it not come up).
                        if !self.held() && started_one.is_none_or(|at| at.elapsed() > IDLE) {
                            start_one();
                            started_one = Some(Instant::now());
                        }
                    }
                }
                if stop() {
                    return Asked::Failed(Failure {
                        message: "Stopped before a recording began.".into(),
                        code: 130,
                    });
                }
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            // No recorder came up (the socket can't be made here): record in this process, as
            // long as no other has the role.
            match self.take() {
                Some(role) => {
                    scrawl_log("recorder: none came up, recording in this process");
                    MINE.store(true, Ordering::Release);
                    Asked::Yourself(role)
                }
                None => Asked::Failed(Failure::busy(format!(
                    "Scrawl is recording in another process that didn't answer at {}: try again in a moment.",
                    self.file("sock").display()
                ))),
            }
        }
    }

    /// The role of recorder, until this is dropped or the process ends.
    #[derive(Debug)]
    pub struct Role {
        recorder: Option<Recorder>,
        _lock: Option<File>,
    }

    impl Role {
        /// Listens, and records what is asked for with `record`. With `idle`, leaves once that
        /// long has passed with nothing to record, or as soon as the app wants the role (the
        /// recordings in hand end early and are still built).
        fn serve(&self, record: &Arc<Record>, idle: Option<Duration>) {
            let Some(recorder) = self.recorder.clone() else {
                return;
            };
            recorder.sweep();
            let sock = recorder.file("sock");
            // A recorder that died left its socket.
            let _ = fs::remove_file(&sock);
            let listener = match UnixListener::bind(&sock) {
                Ok(listener) => listener,
                Err(error) => {
                    scrawl_log(format!("recorder: no socket at {}: {error}", sock.display()));
                    return;
                }
            };
            let _ = listener.set_nonblocking(true);
            let hands = Arc::new(Hands::default());
            let leaving = Arc::new(AtomicBool::new(false));
            let mut quiet_since = Instant::now();
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        quiet_since = Instant::now();
                        let hand = Hand::new(&hands);
                        let crowded = hands.count() > MOST;
                        let (record, leaving) = (Arc::clone(record), Arc::clone(&leaving));
                        let spawned = std::thread::Builder::new()
                            .name("scrawl-recorder".into())
                            .spawn(move || {
                                let _hand = hand;
                                hear(stream, &*record, &leaving, crowded);
                            });
                        if let Err(error) = spawned {
                            scrawl_log(format!("recorder: no thread for a request: {error}"));
                        }
                    }
                    Err(_) => {
                        if hands.count() > 0 {
                            quiet_since = Instant::now();
                        }
                        if let Some(idle) = idle {
                            if recorder.wanted() {
                                scrawl_log("recorder: Scrawl started and records from now on");
                                leaving.store(true, Ordering::Release);
                                break;
                            }
                            if quiet_since.elapsed() >= idle {
                                break;
                            }
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
            }
            // Whoever asks from now on finds nobody, and waits for the next recorder.
            drop(listener);
            let _ = fs::remove_file(&sock);
            hands.wait_for_none();
        }
    }

    /// The recordings a recorder has in hand.
    #[derive(Default)]
    struct Hands {
        count: Mutex<usize>,
        changed: Condvar,
    }

    impl Hands {
        fn count(&self) -> usize {
            *self.count.lock().unwrap_or_else(PoisonError::into_inner)
        }

        fn wait_for_none(&self) {
            let mut count = self.count.lock().unwrap_or_else(PoisonError::into_inner);
            while *count > 0 {
                count = self
                    .changed
                    .wait(count)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
    }

    /// One of them, until it's dropped (also when its recording panics).
    struct Hand(Arc<Hands>);

    impl Hand {
        fn new(hands: &Arc<Hands>) -> Self {
            *hands.count.lock().unwrap_or_else(PoisonError::into_inner) += 1;
            Self(Arc::clone(hands))
        }
    }

    impl Drop for Hand {
        fn drop(&mut self) {
            *self.0.count.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
            self.0.changed.notify_all();
        }
    }

    fn send(stream: &Mutex<UnixStream>, reply: &Reply) {
        if let Ok(mut line) = serde_json::to_string(reply) {
            line.push('\n');
            let mut stream = stream.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = stream.write_all(line.as_bytes());
        }
    }

    /// The recorder's side of one request.
    fn hear(stream: UnixStream, record: &Record, leaving: &AtomicBool, crowded: bool) {
        // An accepted socket takes after its listener.
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let Ok(reading) = stream.try_clone() else {
            return;
        };
        let mut reader = BufReader::new(reading);
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        let Ok(request) = serde_json::from_str::<Request>(&line) else {
            return;
        };
        // Leaving: closing without `Accepted` sends the request on to the next recorder.
        if leaving.load(Ordering::Acquire) {
            return;
        }
        let stream = Mutex::new(stream);
        if crowded {
            let busy = format!(
                "Scrawl is recording {MOST} captures for other sessions already: try again when one is done (`scrawl live`)."
            );
            send(&stream, &Reply::Failed(Failure::busy(busy)));
            return;
        }
        send(&stream, &Reply::Accepted);
        // `scrawl record` says stop (Ctrl-C), or goes away: either ends the recording, and its
        // bundle is still built.
        let stop = Arc::new(AtomicBool::new(false));
        let watcher = {
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("scrawl-recorder-stop".into())
                .spawn(move || {
                    let _ = reader.get_ref().set_read_timeout(None);
                    let mut line = String::new();
                    let _ = reader.read_line(&mut line);
                    stop.store(true, Ordering::Release);
                })
        };
        let stopped = || {
            if stop.load(Ordering::Acquire) {
                Some(Stop::Asked)
            } else if leaving.load(Ordering::Acquire) {
                Some(Stop::Leaving)
            } else {
                None
            }
        };
        let reply = match record(&request, &stopped, &|started| {
            send(&stream, &Reply::Started(started));
        }) {
            Ok(Recorded { summary, cut_short }) => Reply::Done { summary, cut_short },
            Err(failure) => Reply::Failed(failure),
        };
        send(&stream, &reply);
        let _ = stream
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .shutdown(Shutdown::Both);
        if let Ok(watcher) = watcher {
            let _ = watcher.join();
        }
    }

    /// `scrawl record`'s side of one request. `None` when the recorder went away without taking
    /// it: nothing was done, and the next recorder can be asked.
    fn talk(
        stream: UnixStream,
        request: &Request,
        stop: &dyn Fn() -> bool,
        started: &dyn Fn(&Started),
    ) -> Option<Asked> {
        let mut writing = stream.try_clone().ok()?;
        let mut line = serde_json::to_string(request).ok()?;
        line.push('\n');
        writing.write_all(line.as_bytes()).ok()?;
        // Short waits, so a Ctrl-C is passed on at once.
        stream
            .set_read_timeout(Some(Duration::from_millis(100)))
            .ok()?;
        let mut reader = BufReader::new(stream);
        let mut bytes = Vec::new();
        let (mut accepted, mut told) = (false, false);
        loop {
            match reader.read_until(b'\n', &mut bytes) {
                Ok(0) => break,
                Ok(_) if bytes.ends_with(b"\n") => {
                    let reply = serde_json::from_slice::<Reply>(&bytes);
                    bytes.clear();
                    match reply {
                        Ok(Reply::Accepted) => accepted = true,
                        Ok(Reply::Started(what)) => started(&what),
                        Ok(Reply::Done { summary, cut_short }) => {
                            return Some(Asked::Done(Recorded { summary, cut_short }));
                        }
                        Ok(Reply::Failed(failure)) => return Some(Asked::Failed(failure)),
                        Err(_) => {}
                    }
                }
                // The line ended with the recorder.
                Ok(_) => break,
                // Nothing yet: what has come of a line so far stays in `bytes`.
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
            if !told && stop() {
                told = true;
                let _ = writing.write_all(b"stop\n");
            }
        }
        accepted.then(|| {
            Asked::Failed(Failure {
                message: format!(
                    "Scrawl's recorder ended before {} was built. `scrawl recover` on it rebuilds what was recorded.",
                    request.out.display()
                ),
                code: 1,
            })
        })
    }

    fn start_recorder() {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let spawned = std::process::Command::new(exe)
            .arg("recorder")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if let Err(error) = spawned {
            scrawl_log(format!("recorder: could not start one: {error}"));
        }
    }

    /// Asks this build's recorder to record, starting one when none runs: the app if it is
    /// running, else a `scrawl recorder`. `stop` ends the recording early (its bundle is still
    /// built) and `started` hears what is being recorded as it begins.
    pub fn ask(request: &Request, stop: &dyn Fn() -> bool, started: &dyn Fn(&Started)) -> Asked {
        match Recorder::shared() {
            Some(recorder) => recorder.ask(request, stop, started, &start_recorder),
            None => Asked::Yourself(Role {
                recorder: None,
                _lock: None,
            }),
        }
    }

    /// The app records for every `scrawl record` of its build for as long as it runs. A
    /// `scrawl recorder` that has the role is asked to leave: its recordings end early, and the
    /// app's own never share ScreenCaptureKit with it (`ready`).
    pub fn serve_app(record: Arc<Record>) {
        let Some(recorder) = Recorder::shared() else {
            READY.store(true, Ordering::Release);
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("scrawl-recorder-app".into())
            .spawn(move || {
                let role = loop {
                    if let Some(role) = recorder.take() {
                        break role;
                    }
                    let _ = fs::write(recorder.file("stop"), "");
                    std::thread::sleep(Duration::from_millis(100));
                };
                let _ = fs::remove_file(recorder.file("stop"));
                MINE.store(true, Ordering::Release);
                READY.store(true, Ordering::Release);
                role.serve(&record, None);
                // No socket could be made: the role stays the app's all the same, so nothing
                // else records the screen beside it.
                loop {
                    std::thread::park();
                }
            });
        if let Err(error) = spawned {
            scrawl_log(format!("recorder: the app can't record for others: {error}"));
            READY.store(true, Ordering::Release);
        }
    }

    /// `scrawl recorder`: records for every `scrawl record` of this build until it has had
    /// nothing to do for a moment, or the app starts.
    pub fn serve_until_idle(record: Arc<Record>) {
        let Some(role) = Recorder::shared().and_then(|recorder| recorder.take()) else {
            return;
        };
        MINE.store(true, Ordering::Release);
        role.serve(&record, Some(IDLE));
        // The role goes with the process, not a moment before: the next recorder never overlaps
        // this one.
        std::mem::forget(role);
    }

    /// Whether the app has the role, waiting up to `patience` for a `scrawl recorder` to leave.
    /// The app asks before it uses ScreenCaptureKit for a recording of its own. Any other
    /// process has nothing to wait for (`mine`).
    pub fn ready(patience: Duration) -> bool {
        if !crate::live::is_host() {
            return true;
        }
        let deadline = Instant::now() + patience;
        while !READY.load(Ordering::Acquire) {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    /// Whether this process may use ScreenCaptureKit: it is the recorder, or nobody is and it
    /// takes the role for the rest of its life (a probe, a screenshot of its own window). When
    /// another process has it, this one goes without, or it would end that one's videos. The app
    /// never takes it here: `serve_app` does, and until then the app waits (`ready`).
    pub fn mine() -> bool {
        if MINE.load(Ordering::Acquire) {
            return true;
        }
        let Some(recorder) = Recorder::shared() else {
            return true;
        };
        if crate::live::is_host() {
            return false;
        }
        static KEPT: Mutex<Option<Role>> = Mutex::new(None);
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.is_none() {
            *kept = recorder.take();
        }
        if kept.is_some() {
            MINE.store(true, Ordering::Release);
        }
        kept.is_some()
    }

    #[cfg(test)]
    mod tests {
        use std::sync::atomic::AtomicUsize;

        use super::*;

        static NEXT: AtomicUsize = AtomicUsize::new(0);

        fn recorder() -> Recorder {
            // Short: a socket's path has about a hundred bytes.
            let dir = std::env::temp_dir().join(format!(
                "scrawl-rec-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            Recorder {
                dir,
                key: "t".into(),
            }
        }

        fn request(window: &str) -> Request {
            Request {
                window: Some(window.into()),
                seconds: 10,
                out: PathBuf::from(format!("/captures/{window}.scrawl")),
                pid: 7,
                ..Request::default()
            }
        }

        /// A recorder that "records" until told to stop or `seconds` tenths of a second pass.
        fn fake() -> Arc<Record> {
            Arc::new(|request, stop, started| {
                if request.window.as_deref() == Some("missing") {
                    return Err(Failure::busy("no such window"));
                }
                started(Started {
                    what: format!("{}’s window", request.window.clone().unwrap_or_default()),
                    ..Started::default()
                });
                let began = Instant::now();
                let mut why = None;
                while why.is_none() && began.elapsed() < Duration::from_millis(100 * request.seconds)
                {
                    std::thread::sleep(Duration::from_millis(5));
                    why = stop();
                }
                Ok(Recorded {
                    summary: format!(
                        "{} for {} after {} ms\n",
                        request.out.display(),
                        request.pid,
                        began.elapsed().as_millis()
                    ),
                    cut_short: (why == Some(Stop::Leaving)).then(|| "the app started".to_owned()),
                })
            })
        }

        fn serving(recorder: &Recorder, idle: Option<Duration>) -> std::thread::JoinHandle<()> {
            let role = recorder.take().expect("the role is free");
            let record = fake();
            let serving = std::thread::spawn(move || role.serve(&record, idle));
            let sock = recorder.file("sock");
            let deadline = Instant::now() + Duration::from_secs(5);
            while !sock.exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            serving
        }

        fn never() -> bool {
            false
        }

        #[test]
        fn whoever_has_the_role_records_for_the_others_at_once() {
            let recorder = recorder();
            let serving = serving(&recorder, Some(Duration::from_millis(300)));
            let began = Instant::now();
            let asking: Vec<_> = ["Safari", "Notes", "Xcode"]
                .into_iter()
                .map(|window| {
                    let recorder = recorder.clone();
                    std::thread::spawn(move || {
                        let heard = Mutex::new(Vec::new());
                        let asked = recorder.ask(
                            &request(window),
                            &never,
                            &|started| heard.lock().unwrap().push(started.what.clone()),
                            &|| panic!("a recorder is running"),
                        );
                        (asked, heard.into_inner().unwrap())
                    })
                })
                .collect();
            for (asking, window) in asking.into_iter().zip(["Safari", "Notes", "Xcode"]) {
                let (asked, heard) = asking.join().unwrap();
                let Asked::Done(recorded) = asked else {
                    panic!("{window} was not recorded");
                };
                assert!(
                    recorded
                        .summary
                        .starts_with(&format!("/captures/{window}.scrawl for 7"))
                );
                assert_eq!(recorded.cut_short, None);
                assert_eq!(heard, [format!("{window}’s window")]);
            }
            // Side by side: three of a second each took well under three.
            assert!(began.elapsed() < Duration::from_millis(2500));
            // With nothing left to record it leaves, and takes its socket with it.
            serving.join().unwrap();
            assert!(!recorder.file("sock").exists());
            let _ = fs::remove_dir_all(&recorder.dir);
        }

        #[test]
        fn one_more_than_it_can_hold_is_told_to_try_again() {
            let recorder = recorder();
            let serving = serving(&recorder, Some(Duration::from_millis(300)));
            let asking: Vec<_> = (0..=MOST)
                .map(|n| {
                    let recorder = recorder.clone();
                    std::thread::spawn(move || {
                        let take = Request {
                            seconds: 10,
                            ..request(&format!("w{n}"))
                        };
                        recorder.ask(&take, &never, &|_| {}, &|| panic!("one is running"))
                    })
                })
                .collect();
            let (mut done, mut busy) = (0, 0);
            for asking in asking {
                match asking.join().unwrap() {
                    Asked::Done(_) => done += 1,
                    Asked::Failed(failure) if failure.code == crate::recorder::BUSY => busy += 1,
                    _ => panic!("recorded, or told to try again"),
                }
            }
            assert_eq!((done, busy), (MOST, 1));
            serving.join().unwrap();
            let _ = fs::remove_dir_all(&recorder.dir);
        }

        #[test]
        fn one_process_has_the_role_until_it_ends() {
            let recorder = recorder();
            assert!(!recorder.held());
            let role = recorder.take().expect("free at first");
            assert!(recorder.held());
            assert!(recorder.take().is_none());
            drop(role);
            assert!(!recorder.held());
            assert!(recorder.take().is_some());
            let _ = fs::remove_dir_all(&recorder.dir);
        }

        #[test]
        fn what_other_builds_left_is_cleared_unless_one_still_records() {
            let recorder = recorder();
            let other = |key: &str| Recorder {
                dir: recorder.dir.clone(),
                key: key.into(),
            };
            let (gone, running) = (other("gone"), other("running"));
            // An app that was stopped left its lock and its socket; another still has its role.
            drop(gone.take().expect("free"));
            fs::write(gone.file("sock"), "").unwrap();
            let role = running.take().expect("free");
            fs::write(running.file("sock"), "").unwrap();
            let serving = serving(&recorder, Some(Duration::from_millis(300)));
            serving.join().unwrap();
            assert!(!gone.file("lock").exists() && !gone.file("sock").exists());
            assert!(running.file("lock").exists() && running.file("sock").exists());
            assert!(running.held());
            drop(role);
            let _ = fs::remove_dir_all(&recorder.dir);
        }

        #[test]
        fn stop_ends_a_recording_early_and_it_is_still_built() {
            let recorder = recorder();
            let serving = serving(&recorder, Some(Duration::from_millis(200)));
            let began = Instant::now();
            let long = Request {
                seconds: 600,
                ..request("Safari")
            };
            let stop = || began.elapsed() > Duration::from_millis(150);
            let asked = recorder.ask(&long, &stop, &|_| {}, &|| panic!("one is running"));
            let Asked::Done(recorded) = asked else {
                panic!("stopped, not failed");
            };
            assert!(recorded.summary.starts_with("/captures/Safari.scrawl"));
            // It asked for the stop itself: nothing was cut short behind its back.
            assert_eq!(recorded.cut_short, None);
            assert!(began.elapsed() < Duration::from_secs(5));
            serving.join().unwrap();
            let _ = fs::remove_dir_all(&recorder.dir);
        }

        #[test]
        fn a_scrawl_record_that_goes_away_ends_its_recording() {
            let recorder = recorder();
            let serving = serving(&recorder, Some(Duration::from_millis(200)));
            let mut stream = UnixStream::connect(recorder.file("sock")).unwrap();
            let long = Request {
                seconds: 600,
                ..request("Safari")
            };
            let mut line = serde_json::to_string(&long).unwrap();
            line.push('\n');
            stream.write_all(line.as_bytes()).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut reply = String::new();
            reader.read_line(&mut reply).unwrap();
            assert_eq!(reply.trim(), "\"accepted\"");
            drop(reader);
            drop(stream);
            // The recorder isn't left recording ten minutes for nobody: it goes idle and leaves.
            let began = Instant::now();
            serving.join().unwrap();
            assert!(began.elapsed() < Duration::from_secs(5));
            let _ = fs::remove_dir_all(&recorder.dir);
        }

        #[test]
        fn a_failure_reaches_scrawl_record_with_its_exit_status() {
            let recorder = recorder();
            let serving = serving(&recorder, Some(Duration::from_millis(200)));
            let asked = recorder.ask(&request("missing"), &never, &|_| {}, &|| panic!("running"));
            let Asked::Failed(failure) = asked else {
                panic!("it has no such window");
            };
            assert_eq!(failure, Failure::busy("no such window"));
            serving.join().unwrap();
            let _ = fs::remove_dir_all(&recorder.dir);
        }

        #[test]
        fn with_no_recorder_one_is_started_and_asked() {
            let recorder = recorder();
            let started = Mutex::new(Vec::new());
            let start_one = || {
                // What `scrawl recorder` does, in a thread.
                started.lock().unwrap().push(serving(
                    &recorder,
                    Some(Duration::from_millis(200)),
                ));
            };
            let asked = recorder.ask(&request("Safari"), &never, &|_| {}, &start_one);
            assert!(matches!(asked, Asked::Done(_)));
            let started = started.into_inner().unwrap();
            assert_eq!(started.len(), 1);
            for serving in started {
                serving.join().unwrap();
            }
            let _ = fs::remove_dir_all(&recorder.dir);
        }

        #[test]
        fn a_recorder_leaves_when_the_app_wants_the_role() {
            let recorder = recorder();
            let serving = serving(&recorder, Some(Duration::from_secs(600)));
            let asking = {
                let recorder = recorder.clone();
                std::thread::spawn(move || {
                    let long = Request {
                        seconds: 600,
                        ..request("Safari")
                    };
                    recorder.ask(&long, &never, &|_| {}, &|| {})
                })
            };
            std::thread::sleep(Duration::from_millis(150));
            // The app, starting (`serve_app`).
            fs::write(recorder.file("stop"), "").unwrap();
            let began = Instant::now();
            serving.join().unwrap();
            assert!(began.elapsed() < Duration::from_secs(5));
            // The recording in hand ended early and was built, and `scrawl record` hears why.
            let Asked::Done(recorded) = asking.join().unwrap() else {
                panic!("built, not failed");
            };
            assert_eq!(recorded.cut_short.as_deref(), Some("the app started"));
            assert!(recorder.take().is_some());
            let _ = fs::remove_dir_all(&recorder.dir);
        }
    }
}
