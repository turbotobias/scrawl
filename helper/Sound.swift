import AVFoundation
import Accelerate
import Foundation

// `scrawl-helper sound PLAN.json --out MIX.wav [--analyze]`: Studio's sound for one video, as
// Scrawl composed it (src/studio/music.rs). Every part is rendered into its own stem (synth
// patches and General MIDI instruments from SoundSynth.swift), levelled, filtered, pumped by the
// kick and sent to a reverb and an echo; the music bus is filtered through builds and breakdowns,
// glued, toned and widened, then ducked under the voice. The voice is cleaned (denoised, tuned,
// EQ'd and compressed), sound effects land on the video's moments and sounds laid on the
// timeline are cut, stretched and faded. The whole mix is brought to its loudness and limited,
// and written as a WAV as long as the video (silent outside the part kept), so it lines up with
// the video at 0. Nothing is ever played aloud. Prints `{"ok": true, ...}` with the music's
// analysis (SoundAnalysis.swift) when asked, to compare with a reference song.

struct SoundPlanFile: Decodable {
  struct Track: Decodable {
    let name: String
    let kind: String
    let patch: String
    let program: Int
    let gain: Double
    let pan: Double
    let width: Double
    let reverb: Double
    let delay: Double
    let pump: Double
    let lowCut: Double
    let highCut: Double
    let notes: [[Double]]
  }

  struct Hit: Decodable {
    let t: Double
    let voice: String
    let velocity: Double

    init(from decoder: Decoder) throws {
      var c = try decoder.unkeyedContainer()
      t = try c.decode(Double.self)
      voice = try c.decode(String.self)
      velocity = try c.decode(Double.self)
    }
  }

  struct Drums: Decodable {
    let kit: String
    let gain: Double
    let reverb: Double
    let hits: [Hit]
  }

  struct Fx: Decodable {
    let t: Double
    let kind: String
    let length: Double
    let gain: Double
    let pan: Double
  }

  struct Clip: Decodable {
    let path: String
    let atMs: Double
    let fromMs: Double
    let lengthMs: Double
    let gainDb: Double
    let pitch: Double
    let rate: Double
    let reverse: Bool
    let looped: Bool
    let fadeInMs: Double
    let fadeOutMs: Double
    let lowCut: Double
    let highCut: Double
    let reverb: Double
  }

  struct Voice: Decodable {
    let path: String
    let startMs: Double
    let lengthMs: Double
    let chain: String
    let denoise: Double
    let tune: Double
    let tuneSpeed: Double
    let pitch: Double
    let gain: Double
    let scale: [Int]
    /// A story's cut: `[from, to, at]`, each piece of the voice played in real time and where it
    /// goes (story time).
    let cut: [[Double]]?
  }

  struct Mix: Decodable {
    let music: Double
    let voice: Double
    let ducking: Double
    let reverb: Double
    let reverbDecay: Double
    let delay: Double
    let delayMs: Double
    let delayFeedback: Double
    let width: Double
    let brightness: Double
    let warmth: Double
    let punch: Double
    let loudness: Double
  }

  let lengthMs: Double
  let startMs: Double
  let endMs: Double
  let style: String
  let tempo: Double
  let key: Int
  let tracks: [Track]
  let drums: Drums?
  let fx: [Fx]
  let clips: [Clip]
  let voice: Voice?
  let filter: [[Double]]
  let gain: [[Double]]
  let speech: [[Double]]
  let mix: Mix
}

enum SoundRenderer {
  static func run(plan url: URL, out: URL, analyze: Bool) async throws -> [String: Any] {
    let started = Date()
    let plan = try JSONDecoder().decode(SoundPlanFile.self, from: Data(contentsOf: url))
    let origin = plan.startMs
    let count = max(1, Int((plan.endMs - plan.startMs) / 1000 * soundRate))
    let sample = { (ms: Double) -> Int in Int(((ms - origin) / 1000 * soundRate).rounded()) }
    let mix = plan.mix

    // The music.
    var music = Stereo(count: count)
    var reverbSend = Stereo(count: count)
    var echoSend = Stereo(count: count)
    let kicks = (plan.drums?.hits ?? []).filter { $0.voice == "kick" }.map { sample($0.t) }
    let beat = 60 / max(plan.tempo, 40) * soundRate
    for (index, track) in plan.tracks.enumerated() where !track.notes.isEmpty && track.gain > 0 {
      var stem: Stereo
      if track.kind == "gm" {
        stem = try sampleTrack(track, origin: origin, count: count)
      } else {
        stem = synthesize(track.notes, patch: patch(track.patch), originMs: origin, count: count, seed: UInt32(index + 1) &* 2_654_435_761)
      }
      level(&stem, to: target(track.name))
      var filters: [Biquad] = []
      if track.lowCut > 0 { filters.append(.highpass(track.lowCut)) }
      if track.highCut > 0 { filters.append(.lowpass(track.highCut)) }
      filter(&stem, filters)
      if track.pump > 0.01, !kicks.isEmpty {
        stem.multiply(pump(kicks, count: count, depth: Float(track.pump), beat: beat))
      }
      widen(&stem, Float(0.3 + track.width))
      if abs(track.pan) > 0.01 {
        let (gl, gr) = panGains(Float(track.pan))
        vDSP.multiply(gl, stem.l, result: &stem.l)
        vDSP.multiply(gr, stem.r, result: &stem.r)
      }
      let g = partGain(track.gain)
      music.add(stem, gain: g)
      reverbSend.add(stem, gain: g * Float(track.reverb))
      echoSend.add(stem, gain: g * Float(track.delay))
    }
    if let drums = plan.drums, !drums.hits.isEmpty, drums.gain > 0 {
      var stem = try renderDrums(drums, style: plan.style, origin: origin, count: count)
      level(&stem, to: -17)
      let g = partGain(drums.gain)
      music.add(stem, gain: g)
      reverbSend.add(stem, gain: g * Float(drums.reverb))
    }
    if music.peak > 0 {
      let room = reverb(reverbSend, decay: Float(mix.reverbDecay), size: Float(0.4 + mix.reverb * 0.6),
                        damping: Float(5_000 + mix.brightness * 3_000))
      music.add(room, gain: Float(mix.reverb) * 1.6)
      if mix.delay > 0.01 {
        let echoes = echo(echoSend, delayMs: mix.delayMs, feedback: Float(mix.delayFeedback))
        music.add(echoes, gain: Float(mix.delay) * 1.3)
      }
      sweep(&music, plan.filter, origin: origin)
      let punch = Float(mix.punch)
      compress(&music, thresholdDb: -16 - punch * 8, ratio: 1.5 + punch * 2.5, attackMs: 15, releaseMs: 160, makeupDb: punch * 2)
      let bright = mix.brightness, warm = Float(mix.warmth)
      filter(&music, [.lowShelf(220, db: -bright * 2.5), .highShelf(3_800, db: bright * 5), .highShelf(9_000, db: -Double(warm) * 2.5)])
      saturate(&music, amount: warm * 0.5)
      widen(&music, Float(0.4 + mix.width))
    }
    let musicAlone = analyze && music.peak > 0 ? music.mono : nil

    // The voice.
    var voice: [Float]? = nil
    if let v = plan.voice, v.gain > 0 {
      voice = try await processVoice(v, windowStartMs: origin, count: count)
    }

    // The music's level against the voice, its fades, and ducking under speech.
    let hasVoice = voice.map { activeRms($0) > -55 } ?? false
    let duck = ducking(voice: voice, speech: plan.speech, origin: origin, count: count, amount: Float(mix.ducking))
    if music.peak > 0 {
      level(&music, to: -18 + gainToDb(Float(max(mix.music, 0.001))) * 1.0 - (hasVoice ? 9 : 0))
      var gains = automation(plan.gain, origin: origin, count: count)
      vDSP.multiply(gains, duck, result: &gains)
      music.multiply(gains)
    }

    var total = music
    if var v = voice {
      if activeRms(v) > -70 {
        let current = activeRms(v)
        vDSP.multiply(dbToGain(-20 - current), v, result: &v)
      }
      vDSP.multiply(Float(plan.voice?.gain ?? 1), v, result: &v)
      total.add(l: v, r: v, at: 0, gain: 1)
    }

    // Sound effects.
    if !plan.fx.isEmpty {
      // Risers, impacts and whooshes belong to the music: they follow its level and dip under
      // the voice (half as far as the music, so a drop still lands). Ticks and taps stay small.
      var big = Stereo(count: count)
      var fx = Stereo(count: count)
      var fxSend = Stereo(count: count)
      for (i, f) in plan.fx.enumerated() {
        var (sound, lead) = effect(f.kind, lengthMs: f.length, seed: UInt32(i + 1) &* 40_503)
        let base: Float = switch f.kind {
        case "riser": 0.3
        case "impact": 0.55
        case "fall": 0.25
        case "whoosh": 0.3
        case "whooshOut": 0.22
        case "tick": 0.16
        case "key": 0.1
        case "scribble": 0.12
        default: 0.2
        }
        if abs(f.pan) > 0.01 {
          let (gl, gr) = panGains(Float(f.pan))
          vDSP.multiply(gl, sound.l, result: &sound.l)
          vDSP.multiply(gr, sound.r, result: &sound.r)
        }
        let at = sample(f.t) - lead
        let g = base * Float(f.gain)
        if ["riser", "impact", "whoosh", "whooshOut", "fall"].contains(f.kind) {
          big.add(sound, at: at, gain: g)
          if f.kind != "whooshOut" { fxSend.add(sound, at: at, gain: g * 0.35) }
        } else {
          fx.add(sound, at: at, gain: g)
        }
      }
      if fxSend.peak > 0 { big.add(reverb(fxSend, decay: 2.2, size: 0.8)) }
      if big.peak > 0 {
        var gains = [Float](repeating: dbToGain(gainToDb(Float(max(mix.music, 0.05)) / 0.6) * 0.7 - (hasVoice ? 7 : 0)), count: count)
        var half = duck
        var n = Int32(count)
        vvsqrtf(&half, duck, &n)
        vDSP.multiply(gains, half, result: &gains)
        big.multiply(gains)
        fx.add(big)
      }
      total.add(fx, gain: music.peak > 0 || voice != nil ? 1 : 2)
    }

    // Sounds laid on the timeline.
    if !plan.clips.isEmpty {
      var clips = Stereo(count: count)
      var send = Stereo(count: count)
      var cache: [String: [[Float]]] = [:]
      for c in plan.clips {
        if cache[c.path] == nil { cache[c.path] = try await decodeAudio(URL(filePath: c.path), channels: 2) }
        guard let file = cache[c.path], file[0].count > 0 else { continue }
        let sound = try clip(c, file: file)
        let at = sample(c.atMs)
        clips.add(sound, at: at)
        if c.reverb > 0 { send.add(sound, at: at, gain: Float(c.reverb)) }
      }
      if send.peak > 0 { clips.add(reverb(send, decay: 2.5, size: 0.8)) }
      total.add(clips)
    }

    // Loudness, then a limiter for the peaks, at -2 dBFS: AAC adds up to a decibel between samples.
    let measured = loudness(total)
    if measured > -69 {
      total.scale(dbToGain(min(24, max(-30, Float(mix.loudness) - measured))))
    }
    limit(&total, ceiling: dbToGain(-2))
    let before = max(0, Int(origin / 1000 * soundRate))
    let length = Int(plan.lengthMs / 1000 * soundRate)
    try writeWav(total, to: out, before: before, total: length)

    var result: [String: Any] = [
      "ok": true,
      "path": out.path,
      "lufs": Double(loudness(total)),
      "peakDb": Double(gainToDb(total.peak)),
      "seconds": Date().timeIntervalSince(started),
    ]
    if let alone = musicAlone {
      result["analysis"] = SongAnalysis.analyze(alone, sampleRate: soundRate)
    }
    return result
  }

  /// How loud each part sits before its own level (dB of its active RMS).
  static func target(_ part: String) -> Float {
    switch part {
    case "bass": -18
    case "chords": -22
    case "pad": -26
    case "arp": -25
    case "lead": -21
    default: -22
    }
  }

  /// A part's level, 0..1, as gain.
  static func partGain(_ level: Double) -> Float {
    dbToGain(gainToDb(Float(max(level, 0.001))) * 0.7)
  }

  static func sampleTrack(_ track: SoundPlanFile.Track, origin: Double, count: Int) throws -> Stereo {
    try sample(track.notes, program: UInt8(max(0, min(127, track.program))), originMs: origin, count: count)
  }

  /// The loud part's RMS in dB (blocks of 50 ms above -60 dB, the louder half).
  static func activeRms(_ x: [Float]) -> Float {
    let block = Int(0.05 * soundRate)
    guard x.count >= block else { return -100 }
    var powers: [Float] = []
    var i = 0
    while i + block <= x.count {
      var ms: Float = 0
      x.withUnsafeBufferPointer { vDSP_measqv($0.baseAddress! + i, 1, &ms, vDSP_Length(block)) }
      if ms > 1e-6 { powers.append(ms) }
      i += block
    }
    guard !powers.isEmpty else { return -100 }
    powers.sort(by: >)
    let top = powers.prefix(max(1, powers.count / 2))
    return 10 * log10f(top.reduce(0, +) / Float(top.count))
  }

  static func level(_ s: inout Stereo, to db: Float) {
    let current = activeRms(s.mono)
    guard current > -90 else { return }
    s.scale(dbToGain(min(30, max(-30, db - current))))
  }

  /// The kick pushing a part down and letting it swell back over a fraction of a beat.
  static func pump(_ kicks: [Int], count: Int, depth: Float, beat: Double) -> [Float] {
    var gains = [Float](repeating: 1, count: count)
    let tau = Float(beat * 0.22)
    let attack = Float(0.003 * soundRate)
    let span = Int(beat)
    for (k, at) in kicks.enumerated() {
      let next = k + 1 < kicks.count ? kicks[k + 1] : at + span
      for i in max(0, at)..<min(count, max(at, min(next, at + span))) {
        let dt = Float(i - at)
        let shape = dt < attack ? dt / attack : expf(-(dt - attack) / tau)
        gains[i] = min(gains[i], 1 - depth * 0.85 * shape)
      }
    }
    return gains
  }

  /// Gains from `[t ms, gain]` points, straight lines between them.
  static func automation(_ points: [[Double]], origin: Double, count: Int) -> [Float] {
    var out = [Float](repeating: 1, count: count)
    let pts = points.filter { $0.count >= 2 }.map { (Int(($0[0] - origin) / 1000 * soundRate), Float($0[1])) }
    guard let first = pts.first else { return out }
    var p = 0
    for i in 0..<count {
      while p + 1 < pts.count, pts[p + 1].0 <= i { p += 1 }
      if i < first.0 {
        out[i] = first.1
      } else if p + 1 < pts.count {
        let (a, ga) = pts[p], (b, gb) = pts[p + 1]
        out[i] = b > a ? ga + (gb - ga) * Float(i - a) / Float(b - a) : gb
      } else {
        out[i] = pts[p].1
      }
    }
    return out
  }

  /// The music bus's low-pass moving through `points` (`[t ms, Hz]`, glided in octaves).
  static func sweep(_ s: inout Stereo, _ points: [[Double]], origin: Double) {
    guard points.contains(where: { $0.count >= 2 && $0[1] < 18_000 }) else { return }
    let octaves = automation(points.map { [$0[0], log2(max($0[1], 20))] }, origin: origin, count: s.count)
    var a = SVF(), b = SVF()
    var g: Float = 1
    for i in 0..<s.count {
      if i & 31 == 0 { g = SVF.g(min(powf(2, octaves[i]), 20_000)) }
      if octaves[i] > 14.2 {
        // Open: let it through (the filter keeps running so it closes smoothly).
        _ = a.tick(s.l[i], g: g, k: 1.2)
        _ = b.tick(s.r[i], g: g, k: 1.2)
        continue
      }
      s.l[i] = a.tick(s.l[i], g: g, k: 1.2).lp
      s.r[i] = b.tick(s.r[i], g: g, k: 1.2).lp
    }
  }

  /// How far the music dips: by the voice's own level when there is one, else where the words
  /// were heard.
  static func ducking(voice: [Float]?, speech: [[Double]], origin: Double, count: Int, amount: Float) -> [Float] {
    var out = [Float](repeating: 1, count: count)
    guard amount > 0.01 else { return out }
    let depth = amount * 12
    if let v = voice, activeRms(v) > -60 {
      let atk = expf(-1 / Float(0.02 * soundRate)), rel = expf(-1 / Float(0.45 * soundRate))
      var env: Float = 0
      let loud = activeRms(v)
      for i in 0..<min(count, v.count) {
        let x = abs(v[i])
        env = x > env ? atk * env + (1 - atk) * x : rel * env + (1 - rel) * x
        let db = gainToDb(env) - loud
        let k = min(1, max(0, (db + 24) / 14))
        out[i] = dbToGain(-depth * k)
      }
      return out
    }
    for s in speech where s.count >= 2 {
      let a = Int((s[0] - origin) / 1000 * soundRate), b = Int((s[1] - origin) / 1000 * soundRate)
      let ramp = Int(0.15 * soundRate)
      for i in max(0, a - ramp)..<min(count, b + ramp * 2) where i >= 0 {
        let k: Float = i < a ? Float(i - (a - ramp)) / Float(ramp) : i > b ? 1 - Float(i - b) / Float(ramp * 2) : 1
        out[i] = min(out[i], dbToGain(-depth * max(0, k)))
      }
    }
    return out
  }

  // MARK: Drums

  static func renderDrums(_ drums: SoundPlanFile.Drums, style: String, origin: Double, count: Int) throws -> Stereo {
    let perc: String = switch style {
    case "upbeat": "tambourine"
    case "cinematic": "taiko"
    case "dnb": "ride"
    default: "shaker"
    }
    var out = Stereo(count: count)
    if drums.kit == "studio" || drums.kit == "dusty" {
      let notes = drums.hits.map { h -> [Double] in
        [h.t, 120, Double(gmDrum(h.voice, perc: perc, velocity: Float(h.velocity))), h.velocity * Double(drumPlace(h.voice).gain) * 1.1]
      }
      out = try sample(notes, program: 0, drums: true, originMs: origin, count: count)
      if drums.kit == "dusty" {
        filter(&out, [.lowpass(7_500), .highpass(40), .lowShelf(120, db: 2)])
        saturate(&out, amount: 0.35)
        // Vinyl: a little hiss and crackle under it.
        var noise = Noise(99)
        var hp = Biquad.highpass(3_000)
        let first = drums.hits.first.map { Int(($0.t - origin) / 1000 * soundRate) } ?? 0
        for i in max(0, first)..<count {
          var x = hp.process(noise.next()) * 0.004
          if noise.next() > 0.9994 { x += noise.next() * 0.12 }
          out.l[i] += x
          out.r[i] += x
        }
      }
      return out
    }
    var sounds: [String: [Float]] = [:]
    for (i, h) in drums.hits.enumerated() {
      let key = h.voice == "tom" ? "tom\(Int(h.velocity * 10))" : h.voice
      if sounds[key] == nil {
        sounds[key] = drumSound(h.voice, kit: drums.kit, perc: perc, velocity: Float(h.velocity), seed: UInt32(i + 1))
      }
      guard let one = sounds[key], !one.isEmpty else { continue }
      let (pan, gain) = drumPlace(h.voice)
      let (gl, gr) = panGains(pan)
      let g = powf(Float(h.velocity), 1.5) * gain
      out.add(mono: one, at: Int(((h.t - origin) / 1000 * soundRate).rounded()), left: g * gl, right: g * gr)
    }
    return out
  }

  // MARK: Voice

  static func processVoice(_ v: SoundPlanFile.Voice, windowStartMs: Double, count: Int) async throws -> [Float] {
    let file = try await decodeAudio(URL(filePath: v.path), channels: 1)[0]
    var x = [Float](repeating: 0, count: count)
    if let cut = v.cut {
      // A story: each piece at its place, faded over 5 ms at its edges so a cut never clicks.
      let last = min(file.count, Int((v.startMs + v.lengthMs) / 1000 * soundRate))
      let edge = Int(0.005 * soundRate)
      for row in cut where row.count == 3 {
        let src = Int((v.startMs + row[0]) / 1000 * soundRate)
        let dst = Int((row[2] - windowStartMs) / 1000 * soundRate)
        let n = Int((row[1] - row[0]) / 1000 * soundRate)
        for i in 0..<max(0, n) {
          let (j, k) = (src + i, dst + i)
          guard j >= 0, j < last, k >= 0, k < count else { continue }
          let fade = Float(min(1, Double(min(i, n - 1 - i)) / Double(max(1, edge))))
          x[k] = file[j] * fade
        }
      }
    } else {
      let from = Int((v.startMs + windowStartMs) / 1000 * soundRate)
      let usable = Int(v.lengthMs / 1000 * soundRate) - Int(windowStartMs / 1000 * soundRate)
      for i in 0..<min(count, max(0, usable)) {
        let j = from + i
        if j >= 0, j < file.count { x[i] = file[j] }
      }
    }
    // Off: no cleaning or tone, though a pitch or tuning asked for still happens.
    let off = v.chain == "off"
    if !off {
      var hp = Biquad.highpass(80)
      hp.run(&x)
      if v.denoise > 0.02 { x = denoise(x, amount: Float(v.denoise)) }
    }
    let robot = v.chain == "robot"
    if abs(v.pitch) > 0.01 || v.tune > 0.01 || robot {
      x = try retune(x, scale: v.scale.map { UInt8($0 % 12) }, amount: robot ? 1 : Float(v.tune), speed: robot ? 1 : Float(v.tuneSpeed), shift: Float(v.pitch), monotone: robot)
    }
    if off { return x }
    var s = Stereo(l: x, r: x)
    switch v.chain {
    case "broadcast":
      filter(&s, [.lowShelf(110, db: 3), .peak(300, db: -3, q: 1), .peak(3_000, db: 3, q: 0.9), .highShelf(10_000, db: 3)])
      deEss(&s)
      compress(&s, thresholdDb: -26, ratio: 4, attackMs: 4, releaseMs: 90, makeupDb: 4)
    case "warm":
      filter(&s, [.lowShelf(160, db: 2.5), .peak(3_000, db: 0.5, q: 1), .highShelf(8_000, db: -3)])
      compress(&s, thresholdDb: -22, ratio: 2.5, attackMs: 8, releaseMs: 120, makeupDb: 2)
      saturate(&s, amount: 0.3)
    case "radio":
      filter(&s, [.highpass(450), .highpass(450), .lowpass(4_000), .lowpass(4_000), .peak(2_000, db: 5, q: 1)])
      compress(&s, thresholdDb: -24, ratio: 5, attackMs: 3, releaseMs: 80, makeupDb: 5)
      saturate(&s, amount: 0.6)
    case "telephone":
      filter(&s, [.highpass(320), .highpass(320), .lowpass(3_200), .lowpass(3_200), .peak(1_500, db: 4, q: 1)])
      compress(&s, thresholdDb: -24, ratio: 4, attackMs: 3, releaseMs: 80, makeupDb: 4)
      saturate(&s, amount: 0.4)
    case "robot":
      filter(&s, [.peak(250, db: -2, q: 1), .peak(3_000, db: 2, q: 1)])
      var phase: Float = 0
      let comb = Int(0.006 * soundRate)
      var line = [Float](repeating: 0, count: comb)
      var head = 0
      for i in 0..<s.count {
        phase += 55 / Float(soundRate)
        if phase >= 1 { phase -= 1 }
        let ring = s.l[i] * sinf(2 * Float.pi * phase)
        let y = s.l[i] * 0.6 + ring * 0.4 + line[head] * 0.45
        line[head] = y
        head = (head + 1) % comb
        s.l[i] = y
        s.r[i] = y
      }
      compress(&s, thresholdDb: -24, ratio: 3, attackMs: 5, releaseMs: 100, makeupDb: 3)
    default: // clean
      filter(&s, [.lowShelf(120, db: -1.5), .peak(250, db: -2, q: 1), .peak(3_500, db: 2, q: 1), .highShelf(10_000, db: 2)])
      deEss(&s)
      compress(&s, thresholdDb: -22, ratio: 3, attackMs: 5, releaseMs: 90, makeupDb: 2)
    }
    return s.l
  }

  /// Sibilance (5–10 kHz) pulled down where it stands out from the rest of the voice.
  static func deEss(_ s: inout Stereo) {
    var hp = Biquad.highpass(5_500, q: 0.7)
    let atk = expf(-1 / Float(0.001 * soundRate)), rel = expf(-1 / Float(0.06 * soundRate))
    var envHi: Float = 0, envAll: Float = 0
    for i in 0..<s.count {
      let x = s.l[i]
      let hi = hp.process(x)
      envHi = abs(hi) > envHi ? atk * envHi + (1 - atk) * abs(hi) : rel * envHi + (1 - rel) * abs(hi)
      envAll = abs(x) > envAll ? atk * envAll + (1 - atk) * abs(x) : rel * envAll + (1 - rel) * abs(x)
      var g: Float = 1
      if envHi > 0.003, envHi > envAll * 0.45 {
        g = max(0.4, envAll * 0.45 / envHi)
      }
      let y = x - hi * (1 - g)
      s.l[i] = y
      s.r[i] = y
    }
  }

  /// Steady background noise taken out: its spectrum learned from the quietest moments and
  /// subtracted, smoothed so no "musical noise" is left.
  static func denoise(_ x: [Float], amount: Float) -> [Float] {
    let stft = STFT(size: 1_024, hop: 256)
    var (re, im) = stft.forward(x)
    let frames = re.count, bins = stft.bins
    guard frames > 8 else { return x }
    var power = [[Float]](repeating: [Float](repeating: 0, count: bins), count: frames)
    var energy = [Float](repeating: 0, count: frames)
    for f in 0..<frames {
      for b in 0..<bins {
        let p = re[f][b] * re[f][b] + im[f][b] * im[f][b]
        power[f][b] = p
        energy[f] += p
      }
    }
    let quiet = energy.enumerated().sorted { $0.element < $1.element }.prefix(max(4, frames / 7)).map(\.offset)
    var noise = [Float](repeating: 0, count: bins)
    for f in quiet { for b in 0..<bins { noise[b] += power[f][b] } }
    for b in 0..<bins { noise[b] /= Float(quiet.count) }
    let alpha = 1 + 2.5 * amount
    let floor = dbToGain(-(6 + 18 * amount))
    var previous = [Float](repeating: 1, count: bins)
    for f in 0..<frames {
      var gains = [Float](repeating: 1, count: bins)
      for b in 0..<bins {
        let g = max(floor, 1 - alpha * noise[b] / (power[f][b] + 1e-12))
        gains[b] = g
      }
      // Across neighbouring bins, then over time (fast to open, slower to close).
      var smooth = gains
      for b in 1..<(bins - 1) { smooth[b] = (gains[b - 1] + 2 * gains[b] + gains[b + 1]) / 4 }
      for b in 0..<bins {
        let g = smooth[b] > previous[b] ? smooth[b] : 0.6 * previous[b] + 0.4 * smooth[b]
        previous[b] = g
        re[f][b] *= g
        im[f][b] *= g
      }
    }
    return stft.inverse(re: re, im: im, count: x.count)
  }

  /// The voice's pitch: each sung or spoken note pulled toward the nearest note of `scale` by
  /// `amount` at `speed` (or onto one note, `monotone`), and everything shifted `shift` semitones.
  static func retune(_ x: [Float], scale: [UInt8], amount: Float, speed: Float, shift: Float, monotone: Bool) throws -> [Float] {
    let raw = SongAnalysis.pitchTrack(x, sampleRate: soundRate, hopMs: 10)
    let notes = scale.isEmpty ? [0, 2, 4, 5, 7, 9, 11] : scale
    func nearest(_ midi: Float) -> Float {
      var best = midi.rounded(), distance: Float = 99
      for n in Int(midi) - 7...Int(midi) + 7 where notes.contains(UInt8(((n % 12) + 12) % 12)) {
        let d = abs(Float(n) - midi)
        if d < distance { distance = d; best = Float(n) }
      }
      return best
    }
    // A three-frame median irons out the tracker's octave slips.
    var track = raw
    for i in 1..<max(1, raw.count - 1) {
      guard let a = raw[i - 1], let b = raw[i], let c = raw[i + 1] else { continue }
      track[i] = max(min(a, b), min(max(a, b), c))
    }
    let voiced = track.compactMap { $0 }
    let center: Float = voiced.isEmpty ? 57 : nearest(voiced.sorted()[voiced.count / 2])
    let tau = 0.005 + (1 - min(max(speed, 0), 1)) * 0.15
    let k = expf(-0.01 / tau)
    var correction: Float = 0
    var cents = [Float](repeating: shift * 100, count: track.count)
    for (i, midi) in track.enumerated() {
      var want: Float = 0
      if let midi {
        let goal = monotone ? center : nearest(midi)
        want = (goal - midi) * amount
      }
      correction = k * correction + (1 - k) * want
      cents[i] = (correction + shift) * 100
    }
    return psola(x, track: track, cents: cents)
  }

  /// The pitch tracker's frames: every 10 ms, each read from a window ~32 ms long.
  static let trackHop = Int(soundRate / 100)
  static let trackCenter = Int(soundRate * 0.016)

  /// Pitch moved period by period (TD-PSOLA): each voiced stretch is cut into grains two periods
  /// long, centred on its pitch pulses, and laid back down at the new period. The formants stay
  /// where they were, so the voice keeps its own character; unvoiced sounds pass untouched.
  static func psola(_ x: [Float], track: [Float?], cents: [Float]) -> [Float] {
    let n = x.count
    guard n > 0, !track.isEmpty else { return x }
    func frame(_ s: Int) -> Int { min(track.count - 1, max(0, (s - trackCenter) / trackHop)) }
    func period(_ s: Int) -> Int? {
      track[frame(s)].map { midi in Int((soundRate / (440 * pow(2, (Double(midi) - 69) / 12))).rounded()) }
    }
    // Pulses are found on a low-passed copy, where the fundamental dominates.
    var low = [Float](repeating: 0, count: n)
    var a: Float = 0, b: Float = 0
    let c = expf(-2 * .pi * 900 / Float(soundRate))
    for i in 0..<n {
      a = c * a + (1 - c) * x[i]
      b = c * b + (1 - c) * a
      low[i] = b
    }
    var out = x
    var s = 0
    while s < n {
      guard period(s) != nil else { s += trackHop; continue }
      // One voiced stretch: [start, end).
      let start = s
      while s < n, period(s) != nil { s += trackHop }
      let end = min(n, s)
      guard end - start > 3 * trackHop else { continue }
      // Analysis marks, one per pitch pulse.
      var marks: [Int] = []
      var p0 = period(start) ?? 200
      var at = low[start..<min(end, start + p0)].indices.max { low[$0] < low[$1] } ?? start
      at = min(at, end - 1)
      while at < end {
        marks.append(at)
        let p = period(at) ?? p0
        p0 = p
        let lo = at + p - p / 4, hi = min(end, at + p + p / 4)
        guard lo < hi else { break }
        at = (lo..<hi).max { low[$0] < low[$1] } ?? (at + p)
      }
      guard marks.count > 2 else { continue }
      // Synthesis: a grain from the nearest mark at every new period.
      var acc = [Float](repeating: 0, count: end - start)
      var weight = [Float](repeating: 0, count: end - start)
      var t = Double(marks[0])
      var m = 0
      while Int(t) < end {
        let ti = Int(t)
        while m + 1 < marks.count, abs(marks[m + 1] - ti) < abs(marks[m] - ti) { m += 1 }
        let mark = marks[m]
        let pa = m + 1 < marks.count ? marks[m + 1] - mark : mark - marks[m - 1]
        let ratio = pow(2, Double(cents[frame(ti)]) / 1200)
        for d in -pa..<pa {
          let src = mark + d, dst = ti + d
          guard src >= 0, src < n, dst >= start, dst < end else { continue }
          let w = 0.5 - 0.5 * cosf(Float.pi * Float(d + pa) / Float(pa))
          acc[dst - start] += x[src] * w
          weight[dst - start] += w
        }
        t += max(16, Double(pa) / ratio)
      }
      // Laid in, with 5 ms crossfades to the untouched sound at each end.
      let fade = Int(soundRate * 0.005)
      for i in 0..<(end - start) {
        guard weight[i] > 0.05 else { continue }
        let shifted = acc[i] / max(weight[i], 0.5)
        let edge = Float(min(i, end - start - 1 - i)) / Float(fade)
        let g = min(1, max(0, edge))
        out[start + i] = g * shifted + (1 - g) * x[start + i]
      }
    }
    return out
  }

  // MARK: Clips

  static func clip(_ c: SoundPlanFile.Clip, file: [[Float]]) throws -> Stereo {
    let rate = max(0.25, min(4, c.rate))
    let from = Int(c.fromMs / 1000 * soundRate)
    let length = Int(c.lengthMs / 1000 * soundRate)
    let source = Int(Double(length) * rate) + 1
    var channels = file.map { ch -> [Float] in
      let end = c.looped ? ch.count : min(ch.count, from + source)
      return from < end ? Array(ch[from..<end]) : []
    }
    if channels.count == 1 { channels.append(channels[0]) }
    if c.reverse { channels = channels.map { $0.reversed() } }
    if abs(rate - 1) > 0.001 || abs(c.pitch) > 0.01 {
      channels = try timePitch(channels, rate: Float(rate)) { _ in Float(c.pitch * 100) }
    }
    var out = Stereo(count: length)
    let n = channels[0].count
    guard n > 0 else { return out }
    for i in 0..<length {
      let j = c.looped ? i % n : i
      guard j < n else { break }
      out.l[i] = channels[0][j]
      out.r[i] = channels[1][j]
    }
    let fadeIn = Int(c.fadeInMs / 1000 * soundRate), fadeOut = Int(c.fadeOutMs / 1000 * soundRate)
    for i in 0..<min(fadeIn, length) {
      let g = sinf(Float.pi / 2 * Float(i) / Float(max(1, fadeIn)))
      out.l[i] *= g
      out.r[i] *= g
    }
    for i in 0..<min(fadeOut, length) {
      let g = sinf(Float.pi / 2 * Float(i) / Float(max(1, fadeOut)))
      out.l[length - 1 - i] *= g
      out.r[length - 1 - i] *= g
    }
    var filters: [Biquad] = []
    if c.lowCut > 0 { filters.append(.highpass(c.lowCut)) }
    if c.highCut > 0 { filters.append(.lowpass(c.highCut)) }
    filter(&out, filters)
    out.scale(dbToGain(Float(c.gainDb)))
    return out
  }

  // MARK: Time and pitch

  /// How many samples AVAudioUnitTimePitch delays its output, measured once.
  nonisolated(unsafe) static var latency: Int?

  /// `channels` stretched by `rate` (2: twice as fast) and shifted by `cents(output sample)`,
  /// through Apple's time-pitch unit, offline.
  static func timePitch(_ channels: [[Float]], rate: Float, cents: (Int) -> Float) throws -> [[Float]] {
    if latency == nil {
      var click = [Float](repeating: 0, count: Int(soundRate / 2))
      for i in stride(from: 2_000, to: click.count - 4_000, by: 4_000) { click[i] = 1 }
      let out = try timePitchRaw([click], rate: 1, extra: 8_192) { _ in 0 }[0]
      // The offset at which the output lines up best with the clicks.
      var best = 0, bestScore: Float = -1
      for lag in 0..<8_192 {
        var score: Float = 0
        for i in stride(from: 2_000, to: click.count - 4_000, by: 4_000) where i + lag < out.count { score += abs(out[i + lag]) }
        if score > bestScore { bestScore = score; best = lag }
      }
      latency = best
    }
    let lag = latency ?? 0
    // What comes out at `frame` went in `lag` samples earlier: its correction is that sample's.
    let raw = try timePitchRaw(channels, rate: rate, extra: lag + 1_024) { frame in
      cents(Int(Float(max(0, frame - lag)) * rate))
    }
    let wanted = Int(Float(channels[0].count) / rate)
    return raw.map { ch in
      let start = min(lag, ch.count)
      let end = min(ch.count, start + wanted)
      var out = Array(ch[start..<end])
      if out.count < wanted { out += [Float](repeating: 0, count: wanted - out.count) }
      return out
    }
  }

  private static func timePitchRaw(_ channels: [[Float]], rate: Float, extra: Int, cents: (Int) -> Float) throws -> [[Float]] {
    let n = channels[0].count
    let count = channels.count
    guard n > 0 else { return channels }
    let format = AVAudioFormat(standardFormatWithSampleRate: soundRate, channels: AVAudioChannelCount(count))!
    let engine = AVAudioEngine()
    let player = AVAudioPlayerNode()
    let unit = AVAudioUnitTimePitch()
    unit.rate = rate
    unit.overlap = 16
    engine.attach(player)
    engine.attach(unit)
    engine.connect(player, to: unit, format: format)
    engine.connect(unit, to: engine.mainMixerNode, format: format)
    let chunk: AVAudioFrameCount = 256
    try engine.enableManualRenderingMode(.offline, format: format, maximumFrameCount: 4_096)
    guard let input = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(n)) else { return channels }
    input.frameLength = AVAudioFrameCount(n)
    for c in 0..<count {
      channels[c].withUnsafeBufferPointer { src in
        input.floatChannelData![c].update(from: src.baseAddress!, count: n)
      }
    }
    try engine.start()
    defer { engine.stop() }
    player.scheduleBuffer(input, at: nil)
    player.play()
    let total = Int(Float(n) / rate) + extra
    var out = [[Float]](repeating: [Float](repeating: 0, count: total), count: count)
    guard let buffer = AVAudioPCMBuffer(pcmFormat: engine.manualRenderingFormat, frameCapacity: chunk) else { return channels }
    var frame = 0
    while frame < total {
      unit.pitch = max(-2_400, min(2_400, cents(frame)))
      let want = min(chunk, AVAudioFrameCount(total - frame))
      let status = try engine.renderOffline(want, to: buffer)
      guard status == .success, let data = buffer.floatChannelData else { break }
      let got = Int(buffer.frameLength)
      let mixCount = Int(engine.manualRenderingFormat.channelCount)
      for c in 0..<count {
        let src = data[min(c, mixCount - 1)]
        for i in 0..<got where frame + i < total { out[c][frame + i] = src[i] }
      }
      frame += max(got, 1)
    }
    return out
  }
}
