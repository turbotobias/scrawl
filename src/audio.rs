use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, Result, ensure};

mod inputs;

const SAMPLE_RATE: u32 = 16_000;

#[derive(Clone, Debug)]
pub struct RecordedAudio {
    pub sample_count: usize,
    pub duration_ms: u64,
    pub wav_bytes: Vec<u8>,
    /// The transcription that ran while recording, if one did (`live_transcribe`).
    pub live: crate::live_transcribe::Slot,
    /// Whether the microphone gave anything (`Sound::of`).
    pub sound: Sound,
    /// "used MacBook Pro Microphone from 0:42": a backup input stood in (`merge`).
    pub switched: Option<String>,
    /// Each input's name and samples, lined up on this recording's clock, so the
    /// bundle can keep them to choose from (`tracks`).
    pub tracks: Vec<(String, Vec<f32>)>,
}

/// What a capture's microphone gave, so a muted, wrong or broken input is noticed when the
/// capture finishes rather than when its transcript turns up empty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sound {
    #[default]
    Heard,
    /// No audio, or none louder than `SILENT_DB` all the way through.
    Nothing,
    /// Sound until this many ms in, then the input gave out: it reported an error, or it sent
    /// only digital silence for the last `GAVE_OUT_MS` or more.
    StoppedAt(u64),
}

/// 50 ms windows, as the level is measured.
const WINDOW: usize = SAMPLE_RATE as usize / 20;
/// Quieter than any room heard through a working microphone: its own hiss is louder.
const SILENT_DB: f32 = -70.0;
/// A 16-bit sample of 0 or ±1: nothing is coming from the input at all.
const DEAD: f32 = 1.5 / 32_768.0;
const GAVE_OUT_MS: u64 = 3_000;

impl Sound {
    /// `broke_off`: the input reported an error partway (`AudioRecorder::stop`).
    pub fn of(samples: &[f32], broke_off: bool) -> Self {
        let heard = |w: &[f32]| {
            let rms = (w.iter().map(|x| x * x).sum::<f32>() / w.len() as f32).sqrt();
            20.0 * rms.max(1e-9).log10() >= SILENT_DB
        };
        let Some(last) = samples.chunks(WINDOW).rposition(heard) else {
            return Self::Nothing;
        };
        let end = ((last + 1) * WINDOW).min(samples.len());
        let ms = |n: usize| n as u64 * 1_000 / u64::from(SAMPLE_RATE);
        let tail = &samples[end..];
        if ms(tail.len()) >= GAVE_OUT_MS && tail.iter().all(|x| x.abs() < DEAD) {
            Self::StoppedAt(ms(end))
        } else if broke_off {
            Self::StoppedAt(ms(samples.len()))
        } else {
            Self::Heard
        }
    }

    /// For the capsule when the capture is done: `None` when there was sound.
    pub fn warning(self) -> Option<String> {
        match self {
            Self::Heard => None,
            Self::Nothing => Some("no sound".into()),
            Self::StoppedAt(ms) => Some(format!("no sound after {}", clock(ms))),
        }
    }
}

fn clock(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1_000 % 60)
}

/// Records a capture's narration from every input at once, kept going whatever they do
/// (`inputs`): each input fills a take on the recording's clock, and `stop` merges them (`merge`).
pub struct AudioRecorder {
    worker: Option<std::thread::JoinHandle<()>>,
    wake: Option<std::sync::mpsc::Sender<inputs::Wake>>,
    /// Sample 0 of every take.
    start: Instant,
    takes: inputs::Takes,
    live: Option<crate::live_transcribe::Live>,
    /// A live transcription only for showing the words (`live_audio`), dropped at stop.
    preview: Option<crate::live_transcribe::Live>,
    /// The capsule's view of this recording (`live_audio::begin`).
    shown: Option<u64>,
    watcher: Option<(
        Arc<std::sync::atomic::AtomicBool>,
        std::thread::JoinHandle<()>,
    )>,
}

pub use inputs::{SPOOL, read_spool};

impl AudioRecorder {
    pub fn start() -> Result<Self> {
        Self::open(None)
    }

    /// Like `start`, writing every input's take into `bundle` as it records (`SPOOL`), so the
    /// narration outlives a crash (`recover`).
    pub fn start_in(bundle: &std::path::Path) -> Result<Self> {
        Self::open(Some(bundle))
    }

    fn open(bundle: Option<&std::path::Path>) -> Result<Self> {
        let started = Instant::now();
        let takes: inputs::Takes = Arc::default();
        // What the capsule shows and the words are heard from: the input the recording will use
        // (`inputs::Watcher`), one continuous feed however often that changes.
        let mix = Arc::new(Mutex::new(Vec::new()));
        let (wake, woken) = std::sync::mpsc::channel();
        let devices = wake.clone();
        let worker_takes = Arc::clone(&takes);
        let worker = std::thread::Builder::new()
            .name("scrawl-audio".into())
            .spawn(move || {
                inputs::run(started, true, true, worker_takes, woken, devices, || {
                    crate::ui::start_metric("audio_ready_ms", started);
                });
            })
            .context("Could not spawn microphone worker")?;
        let show = crate::live_audio::wanted();
        let caption = (show && crate::live_audio::captions_possible())
            .then(|| Arc::new(Mutex::new(crate::live_audio::Caption::default())));
        let log = |error: anyhow::Error| {
            crate::capture::scrawl_log(format!("Live transcription: {error:#}"));
        };
        // The experiment's stream shows the words too; without it, one only for showing them.
        let (live, preview) = if crate::live_transcribe::wanted() {
            let live = crate::live_transcribe::Live::start(Arc::clone(&mix), caption.clone());
            (live.map_err(log).ok(), None)
        } else {
            let preview = caption
                .clone()
                .map(|caption| crate::live_transcribe::Live::preview(Arc::clone(&mix), caption));
            (None, preview.and_then(|p| p.map_err(log).ok()))
        };
        let shown = show.then(|| crate::live_audio::begin(Arc::clone(&mix), caption));
        let spool = bundle.map(|dir| inputs::Spool::new(dir, crate::now_epoch_ms()));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mix = (shown.is_some() || live.is_some() || preview.is_some()).then_some(mix);
        let watcher = inputs::Watcher::new(started, Arc::clone(&takes), mix, spool)
            .spawn(Arc::clone(&done))
            .map(|handle| (done, handle));
        Ok(Self {
            worker: Some(worker),
            wake: Some(wake),
            start: started,
            takes,
            live,
            preview,
            shown,
            watcher,
        })
    }

    fn join_worker(&mut self) {
        if let Some(wake) = self.wake.take() {
            let _ = wake.send(inputs::Wake::Stop);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    /// Sample 0 of the recording, so another clock can line it up (`phone`).
    pub fn began(&self) -> Option<Instant> {
        Some(self.start)
    }

    pub fn stop(mut self) -> Result<RecordedAudio> {
        let stopped = Instant::now();
        self.stop_showing();
        // Joining closes the streams before their takes are read.
        self.join_worker();
        self.stop_watching();
        let list = inputs::sorted(&self.takes);
        ensure!(!list.is_empty(), "No microphone was available");
        let sending_at_end = list.iter().any(|take| {
            take.sounded_ago(self.start, stopped)
                .is_some_and(|ago| ago < inputs::DEAD_AFTER)
        });
        let end = (stopped.saturating_duration_since(self.start).as_secs_f64()
            * f64::from(SAMPLE_RATE)) as usize;
        let takes: Vec<(String, Vec<f32>)> = list
            .iter()
            .map(|take| {
                let samples = std::mem::take(
                    &mut *take
                        .samples
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                );
                (take.name.clone(), samples)
            })
            .collect();
        let (samples_16k, switched, tracks) = mixdown(takes, end);
        if switched.is_some() {
            // The words heard live came from the inputs as the capsule followed them.
            self.live.take();
        }
        let sound = Sound::of(&samples_16k, !sending_at_end);
        let sample_count = samples_16k.len();
        let duration_ms = sample_count as u64 * 1_000 / SAMPLE_RATE as u64;
        let wav_bytes = encode_wav_16k(&samples_16k)?;
        Ok(RecordedAudio {
            sample_count,
            duration_ms,
            wav_bytes,
            live: crate::live_transcribe::Slot::new(self.live.take()),
            sound,
            switched,
            tracks,
        })
    }

    /// Takes the recording out of the capsule and stops the words' own transcription.
    fn stop_showing(&mut self) {
        if let Some(id) = self.shown.take() {
            crate::live_audio::end(id);
        }
        self.preview.take();
    }

    /// Stops watching, writing the spool one last time.
    fn stop_watching(&mut self) {
        if let Some((done, handle)) = self.watcher.take() {
            done.store(true, std::sync::atomic::Ordering::Release);
            let _ = handle.join();
        }
    }
}

impl Drop for AudioRecorder {
    fn drop(&mut self) {
        self.stop_showing();
        self.join_worker();
        self.stop_watching();
    }
}

/// The inputs' takes (preferred first, on one clock) as one track `end` samples long, with what
/// stood in for the first ("used MacBook Pro Microphone from 0:42") and each input's own track.
pub fn mixdown(
    takes: Vec<(String, Vec<f32>)>,
    end: usize,
) -> (Vec<f32>, Option<String>, Vec<(String, Vec<f32>)>) {
    let mut tracks = takes;
    // Silence until the stop for an input that went away and never came back.
    let end = tracks
        .iter()
        .map(|(_, s)| s.len())
        .max()
        .unwrap_or(0)
        .max(end);
    for (_, samples) in &mut tracks {
        samples.resize(end, 0.0);
    }
    if tracks.len() < 2 {
        let merged = tracks.first().map(|(_, s)| s.clone()).unwrap_or_default();
        return (merged, None, tracks);
    }
    let takes: Vec<Vec<f32>> = tracks.iter().map(|(_, s)| s.clone()).collect();
    let (merged, chosen) = merge(&takes);
    let switched = chosen.iter().position(|&t| t != 0).map(|seg| {
        let name = &tracks[chosen[seg]].0;
        format!("used {name} from {}", clock(seg as u64 * 1_000))
    });
    crate::capture::scrawl_log(format!(
        "Microphones: {} · {}",
        tracks
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        switched.as_deref().unwrap_or("the first heard it all")
    ));
    (merged, switched, tracks)
}

/// A 50 ms window's level in dBFS, `None` for digital silence.
fn level(window: &[f32]) -> Option<f32> {
    if window.iter().all(|x| x.abs() < DEAD) {
        return None;
    }
    let rms = (window.iter().map(|x| x * x).sum::<f32>() / window.len() as f32).sqrt();
    Some(20.0 * rms.max(1e-9).log10())
}

/// Shifts `samples` later by `late` samples (silence before), or earlier when negative.
pub(crate) fn align(samples: &mut Vec<f32>, late: i64) {
    if late > 0 {
        samples.splice(0..0, std::iter::repeat_n(0.0, late as usize));
    } else {
        samples.drain(..(late.unsigned_abs() as usize).min(samples.len()));
    }
}

/// A second of each input is compared when merging.
const SEGMENT: usize = SAMPLE_RATE as usize;
/// A 50 ms window this much louder than its input's quiet (and louder than `SPEECH_MIN_DB`) is
/// someone speaking into it.
const SPEECH_OVER_QUIET_DB: f32 = 15.0;
const SPEECH_MIN_DB: f32 = -60.0;
/// Windows of speech it takes for an input to have heard a second.
const SPEECH_WINDOWS: usize = 3;
/// A switch between inputs fades across 10 ms.
const FADE: usize = SAMPLE_RATE as usize / 100;

/// One track from inputs recorded at once, lined up and the preferred first: each
/// second comes from the first input that hears speech in it, so the preferred one whenever it
/// hears you. A second nobody speaks in stays with the input before it while that one still has
/// sound. Returns the track and which input each second came from.
pub fn merge(takes: &[Vec<f32>]) -> (Vec<f32>, Vec<usize>) {
    let len = takes.iter().map(Vec::len).max().unwrap_or(0);
    // Each input's level per window; `None` where it sent nothing (or digital silence).
    let levels: Vec<Vec<Option<f32>>> = takes
        .iter()
        .map(|take| take.chunks(WINDOW).map(level).collect())
        .collect();
    // Its quiet: the level a fifth of its windows are under.
    let quiet: Vec<Option<f32>> = levels
        .iter()
        .map(|levels| {
            let mut heard: Vec<f32> = levels.iter().flatten().copied().collect();
            heard.sort_by(f32::total_cmp);
            heard.get(heard.len() / 5).copied()
        })
        .collect();
    let per_segment = SEGMENT / WINDOW;
    let mut chosen: Vec<usize> = Vec::new();
    let mut current = 0;
    for segment in 0..len.div_ceil(SEGMENT) {
        let windows = |t: usize| {
            let all = &levels[t];
            let start = (segment * per_segment).min(all.len());
            &all[start..((segment + 1) * per_segment).min(all.len())]
        };
        let hears = |t: usize| {
            quiet[t].is_some_and(|quiet| {
                windows(t)
                    .iter()
                    .flatten()
                    .filter(|&&db| db >= quiet + SPEECH_OVER_QUIET_DB && db >= SPEECH_MIN_DB)
                    .count()
                    >= SPEECH_WINDOWS
            })
        };
        let sounds = |t: usize| windows(t).iter().any(Option::is_some);
        current = (0..takes.len())
            .find(|&t| hears(t))
            .or_else(|| sounds(current).then_some(current))
            .or_else(|| (0..takes.len()).find(|&t| sounds(t)))
            .unwrap_or(current);
        chosen.push(current);
    }
    let sample = |t: usize, i: usize| takes[t].get(i).copied().unwrap_or(0.0);
    let mut merged = vec![0.0; len];
    for (segment, &t) in chosen.iter().enumerate() {
        let start = segment * SEGMENT;
        let end = (start + SEGMENT).min(len);
        for (i, out) in merged[start..end].iter_mut().enumerate() {
            *out = sample(t, start + i);
        }
        if let Some(&before) = segment.checked_sub(1).and_then(|s| chosen.get(s))
            && before != t
        {
            for k in 0..FADE.min(end - start) {
                let w = k as f32 / FADE as f32;
                merged[start + k] =
                    sample(before, start + k) * (1.0 - w) + sample(t, start + k) * w;
            }
        }
    }
    (merged, chosen)
}

/// Reads a 16 kHz mono WAV (as written by `scrawl-helper audio`) back into a recording.
pub fn recorded_audio_from_wav(wav_bytes: Vec<u8>) -> Result<RecordedAudio> {
    let sample_count = wav_16k_reader(&wav_bytes)?.duration() as usize;
    Ok(RecordedAudio {
        sample_count,
        duration_ms: sample_count as u64 * 1_000 / u64::from(SAMPLE_RATE),
        wav_bytes,
        live: Default::default(),
        switched: None,
        tracks: Vec::new(),
        sound: Sound::Heard,
    })
}

/// Decodes a 16 kHz mono 16-bit WAV (this module's own format) into samples.
pub fn decode_wav_16k(wav_bytes: &[u8]) -> Result<Vec<f32>> {
    wav_16k_reader(wav_bytes)?
        .into_samples::<i16>()
        .map(|sample| Ok(f32::from(sample?) / 32_768.0))
        .collect()
}

/// Decodes a 16 kHz mono 16-bit WAV into its raw samples.
pub fn decode_wav_pcm16(wav_bytes: &[u8]) -> Result<Vec<i16>> {
    Ok(wav_16k_reader(wav_bytes)?
        .into_samples::<i16>()
        .collect::<Result<_, _>>()?)
}

fn wav_16k_reader(wav_bytes: &[u8]) -> Result<hound::WavReader<Cursor<&[u8]>>> {
    let reader = hound::WavReader::new(Cursor::new(wav_bytes))?;
    let spec = reader.spec();
    ensure!(
        spec.sample_rate == SAMPLE_RATE
            && spec.channels == 1
            && spec.bits_per_sample == 16
            && spec.sample_format == hound::SampleFormat::Int,
        "Expected 16 kHz mono 16-bit audio"
    );
    Ok(reader)
}

const ISLAND_WINDOW_MS: u64 = 50;
const ISLAND_MERGE_SILENCE_MS: u64 = 350;

/// Energy-based speech spans in milliseconds, quantized to 50 ms. These are not recognizer
/// timestamps. The speech threshold follows the recording's own noise floor (10th percentile of
/// window energy) so a quiet microphone and a noisy room both find their speech.
pub fn speech_islands(samples_16k: &[f32]) -> Vec<(u64, u64)> {
    let window = (u64::from(SAMPLE_RATE) * ISLAND_WINDOW_MS / 1_000) as usize;
    let rms: Vec<f64> = samples_16k
        .chunks(window)
        .map(|chunk| {
            (chunk
                .iter()
                .map(|&x| {
                    if x.is_finite() {
                        f64::from(x).powi(2)
                    } else {
                        0.0
                    }
                })
                .sum::<f64>()
                / chunk.len() as f64)
                .sqrt()
        })
        .collect();
    if rms.is_empty() {
        return Vec::new();
    }
    let mut sorted = rms.clone();
    sorted.sort_by(f64::total_cmp);
    let floor = sorted[sorted.len() / 10];
    let threshold = (floor * 3.0).clamp(0.005, 0.02);
    let mut islands: Vec<(u64, u64)> = Vec::new();
    for (index, &level) in rms.iter().enumerate() {
        if level <= threshold {
            continue;
        }
        let start = index as u64 * ISLAND_WINDOW_MS;
        let end = start + ISLAND_WINDOW_MS;
        match islands.last_mut() {
            Some(last) if start.saturating_sub(last.1) < ISLAND_MERGE_SILENCE_MS => last.1 = end,
            _ => islands.push((start, end)),
        }
    }
    let duration = samples_16k.len() as u64 * 1_000 / u64::from(SAMPLE_RATE);
    for island in &mut islands {
        island.1 = island.1.min(duration);
    }
    islands.retain(|&(a, b)| b > a);
    islands
}

/// One sample as `audio.wav` stores it.
pub fn pcm16(sample: f32) -> i16 {
    let sample = if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    (sample * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16
}

pub fn encode_wav_16k(samples_16k: &[f32]) -> Result<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::with_capacity(44 + samples_16k.len() * 2));
    {
        let mut writer = hound::WavWriter::new(
            &mut bytes,
            hound::WavSpec {
                channels: 1,
                sample_rate: SAMPLE_RATE,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        let mut i16_writer = writer.get_i16_writer(samples_16k.len() as u32);
        for &sample in samples_16k {
            i16_writer.write_sample(pcm16(sample));
        }
        i16_writer.flush()?;
        writer.finalize()?;
    }
    Ok(bytes.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_tells_a_dead_or_silent_input_from_a_quiet_room() {
        let second = SAMPLE_RATE as usize;
        // A working microphone in a quiet room: hiss around -60 dB, no speech.
        let hiss: Vec<f32> = (0..10 * second)
            .map(|i| if i % 2 == 0 { 0.001 } else { -0.001 })
            .collect();
        assert_eq!(Sound::of(&hiss, false), Sound::Heard);
        assert_eq!(Sound::of(&[], false), Sound::Nothing);
        assert_eq!(Sound::of(&vec![0.0; 10 * second], false), Sound::Nothing);
        assert_eq!(Sound::of(&vec![0.0001; 10 * second], false), Sound::Nothing);

        // Speech, then the input sends zeros: it gave out where the sound ended.
        let mut gave_out = hiss.clone();
        gave_out[4 * second..].fill(0.0);
        assert_eq!(Sound::of(&gave_out, false), Sound::StoppedAt(4_000));
        // A short gap of zeros at the end is a stop, not a dead input.
        let mut short = hiss.clone();
        short[9 * second..].fill(0.0);
        assert_eq!(Sound::of(&short, false), Sound::Heard);
        // An input that errored partway stopped where its samples end.
        assert_eq!(
            Sound::of(&hiss[..5 * second], true),
            Sound::StoppedAt(5_000)
        );

        assert_eq!(Sound::Heard.warning(), None);
        assert_eq!(Sound::Nothing.warning().as_deref(), Some("no sound"));
        assert_eq!(
            Sound::StoppedAt(62_500).warning().as_deref(),
            Some("no sound after 1:02")
        );
    }

    /// `seconds` of an input: quiet hiss at `quiet` (0 for none), with speech (a -20 dB tone)
    /// through the seconds `speaking` names.
    fn input(seconds: usize, quiet: f32, speaking: impl Fn(usize) -> bool) -> Vec<f32> {
        (0..seconds * SAMPLE_RATE as usize)
            .map(|i| {
                let hiss = if i % 2 == 0 { quiet } else { -quiet };
                if speaking(i / SAMPLE_RATE as usize) {
                    0.1 * (i as f32 * 0.2).sin()
                } else {
                    hiss
                }
            })
            .collect()
    }

    #[test]
    fn backups_stand_in_only_where_the_first_input_hears_nothing() {
        let talk = |s: usize| s % 3 != 2;
        let airpods = input(9, 0.0005, talk);
        let mac = input(9, 0.003, talk);
        // The first hears it all: it alone, untouched.
        let (merged, chosen) = merge(&[airpods.clone(), mac.clone()]);
        assert_eq!(chosen, vec![0; 9]);
        assert_eq!(merged, airpods);

        // AirPods go to the iPhone 4 s in: zeros from then (or no samples at all).
        let mut gone = airpods.clone();
        gone[4 * SAMPLE_RATE as usize..].fill(0.0);
        let (merged, chosen) = merge(&[gone.clone(), mac.clone()]);
        assert_eq!(chosen, [0, 0, 0, 0, 1, 1, 1, 1, 1]);
        assert_eq!(merged.len(), mac.len());
        assert_eq!(
            merged[6 * SAMPLE_RATE as usize],
            mac[6 * SAMPLE_RATE as usize]
        );
        let (_, chosen) = merge(&[airpods[..4 * SAMPLE_RATE as usize].to_vec(), mac.clone()]);
        assert_eq!(chosen, [0, 0, 0, 0, 1, 1, 1, 1, 1]);

        // A wrong input that only hisses: the backup, from the first word.
        let (_, chosen) = merge(&[input(9, 0.0005, |_| false), mac.clone()]);
        assert_eq!(chosen, [1; 9]);

        // Back from the backup as soon as the first hears speech again; a quiet second stays.
        let mut dropout = airpods.clone();
        dropout[3 * SAMPLE_RATE as usize..5 * SAMPLE_RATE as usize].fill(0.0);
        let (_, chosen) = merge(&[dropout, mac.clone()]);
        assert_eq!(chosen, [0, 0, 0, 1, 1, 1, 0, 0, 0]);

        // Nobody speaks: the first, all the way.
        let (_, chosen) = merge(&[input(4, 0.0005, |_| false), input(4, 0.003, |_| false)]);
        assert_eq!(chosen, [0; 4]);
    }

    #[test]
    fn a_backup_lines_up_with_the_first_input_by_when_it_began() {
        let mut late = vec![1.0, 2.0];
        align(&mut late, 2);
        assert_eq!(late, [0.0, 0.0, 1.0, 2.0]);
        let mut early = vec![1.0, 2.0, 3.0];
        align(&mut early, -2);
        assert_eq!(early, [3.0]);
        align(&mut early, -5);
        assert!(early.is_empty());
    }

    #[test]
    fn the_mixdown_runs_to_the_stop_and_keeps_every_input() {
        let second = SAMPLE_RATE as usize;
        let talk = |s: usize| s % 3 != 2;
        // AirPods gone 3 s in and never back; the Mac's microphone runs to the stop.
        let airpods = input(3, 0.0005, talk);
        let mac = input(6, 0.003, talk);
        let (merged, switched, tracks) = mixdown(
            vec![("AirPods".into(), airpods), ("MacBook".into(), mac)],
            6 * second + 100,
        );
        assert_eq!(merged.len(), 6 * second + 100);
        assert_eq!(switched.as_deref(), Some("used MacBook from 0:03"));
        assert!(tracks.iter().all(|(_, t)| t.len() == merged.len()));
        // One input alone: itself, to the stop.
        let (merged, switched, tracks) = mixdown(vec![("MacBook".into(), vec![0.1; 10])], 20);
        assert_eq!((merged.len(), switched, tracks.len()), (20, None, 1));
        assert!(mixdown(Vec::new(), 0).0.is_empty());
    }

    #[test]
    fn speech_islands_merge_only_short_silences() {
        let mut samples = vec![0.0; 32_000];
        samples[1_600..4_800].fill(0.2); // 100..300
        samples[8_800..12_800].fill(0.2); // 550..800: merge 250 ms gap
        samples[18_400..20_800].fill(0.2); // 1150..1300: keep 350 ms gap
        assert_eq!(speech_islands(&samples), vec![(100, 800), (1_150, 1_300)]);
        assert!(speech_islands(&[0.001; 800]).is_empty());
        assert!(speech_islands(&[]).is_empty());
    }

    #[test]
    fn speech_islands_adapt_to_a_noisy_floor() {
        let mut samples: Vec<f32> = (0..32_000)
            .map(|i| if i % 2 == 0 { 0.006 } else { -0.006 })
            .collect();
        samples[8_000..16_000]
            .iter_mut()
            .for_each(|s| *s = if *s > 0.0 { 0.15 } else { -0.15 });
        assert_eq!(speech_islands(&samples), vec![(500, 1_000)]);
    }

    #[test]
    fn decoded_wav_round_trips() {
        let wav = encode_wav_16k(&[0.0, 0.5, -0.5]).unwrap();
        assert_eq!(decode_wav_16k(&wav).unwrap(), vec![0.0, 0.5, -0.5]);
        assert!(decode_wav_16k(b"nope").is_err());
    }

    #[test]
    fn wav_is_mono_16k_pcm_and_clips_safely() {
        let bytes = encode_wav_16k(&[-2.0, -0.5, 0.0, 0.5, 2.0, f32::NAN]).unwrap();
        let mut reader = hound::WavReader::new(Cursor::new(bytes)).unwrap();
        assert_eq!(reader.spec().channels, 1);
        assert_eq!(reader.spec().sample_rate, 16_000);
        assert_eq!(reader.spec().bits_per_sample, 16);
        assert_eq!(reader.spec().sample_format, hound::SampleFormat::Int);
        assert_eq!(
            reader
                .samples::<i16>()
                .collect::<std::result::Result<Vec<_>, _>>()
                .unwrap(),
            vec![-32_768, -16_384, 0, 16_384, 32_767, 0]
        );
    }
}
