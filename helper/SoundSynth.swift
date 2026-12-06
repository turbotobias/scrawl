import AVFoundation
import AudioToolbox
import Foundation

// Studio's instruments: synthesizer patches made here, the Mac's General MIDI instruments
// (gs_instruments.dls, played offline through AVAudioUnitSampler), drum kits and sound effects.
// Each renders notes or hits into a stereo stem the length of the music.

// MARK: - Synthesizer

enum Wave { case saw, pulse, pulse25, tri, sine, noise }

struct Osc {
  var wave: Wave
  var level: Float
  var octave: Float = 0
  var detune: Float = 0
  var unison: Int = 1
  var spread: Float = 0
}

struct FM {
  var ratio: Float
  var index: Float
  var decay: Float
  var sustain: Float
}

struct Patch {
  var oscs: [Osc] = []
  var fm: FM?
  /// Hz; 0: no filter.
  var cutoff: Float = 0
  var keytrack: Float = 0
  var resonance: Float = 0
  /// Octaves the filter envelope opens.
  var envOct: Float = 0
  var fenv = ADSR(a: 0.001, d: 0.2, s: 0, r: 0.1)
  var amp = ADSR(a: 0.005, d: 0.2, s: 0.8, r: 0.1)
  var drive: Float = 0
  var vibRate: Float = 0
  var vibCents: Float = 0
  var vibDelay: Float = 0
  var velToCutoff: Float = 0.6
  var quantize = false
}

func patch(_ name: String) -> Patch {
  switch name {
  case "sub":
    return Patch(oscs: [Osc(wave: .sine, level: 1), Osc(wave: .tri, level: 0.12, octave: 1)],
                 amp: ADSR(a: 0.004, d: 0.3, s: 0.85, r: 0.08), drive: 0.3)
  case "reese":
    return Patch(oscs: [Osc(wave: .saw, level: 0.5, detune: -14), Osc(wave: .saw, level: 0.5, detune: 14), Osc(wave: .sine, level: 0.5)],
                 cutoff: 700, keytrack: 0.3, resonance: 0.25, envOct: 0.6, fenv: ADSR(a: 0.05, d: 0.6, s: 0.4, r: 0.2),
                 amp: ADSR(a: 0.01, d: 0.2, s: 1, r: 0.12), drive: 0.5)
  case "pluckBass":
    return Patch(oscs: [Osc(wave: .saw, level: 0.6), Osc(wave: .pulse, level: 0.4)],
                 cutoff: 220, keytrack: 0.5, resonance: 0.3, envOct: 3.2, fenv: ADSR(a: 0.001, d: 0.18, s: 0, r: 0.1),
                 amp: ADSR(a: 0.002, d: 0.45, s: 0.35, r: 0.08), drive: 0.2)
  case "acid":
    return Patch(oscs: [Osc(wave: .saw, level: 1)],
                 cutoff: 180, keytrack: 0.3, resonance: 0.88, envOct: 3.6, fenv: ADSR(a: 0.001, d: 0.22, s: 0.05, r: 0.1),
                 amp: ADSR(a: 0.002, d: 0.3, s: 0.6, r: 0.05), drive: 0.7, velToCutoff: 1.2)
  case "fmBass":
    return Patch(fm: FM(ratio: 1, index: 2.4, decay: 0.15, sustain: 0.4), amp: ADSR(a: 0.002, d: 0.35, s: 0.6, r: 0.08), drive: 0.15)
  case "moog":
    return Patch(oscs: [Osc(wave: .saw, level: 0.5), Osc(wave: .saw, level: 0.4, detune: 6), Osc(wave: .pulse, level: 0.35, octave: -1)],
                 cutoff: 450, keytrack: 0.4, resonance: 0.35, envOct: 2.2, fenv: ADSR(a: 0.002, d: 0.25, s: 0.2, r: 0.15),
                 amp: ADSR(a: 0.003, d: 0.35, s: 0.75, r: 0.1), drive: 0.35)
  case "chipBass":
    return Patch(oscs: [Osc(wave: .tri, level: 1)], amp: ADSR(a: 0.001, d: 0.05, s: 1, r: 0.02), quantize: true)
  case "warmPad":
    return Patch(oscs: [Osc(wave: .saw, level: 0.45, unison: 3, spread: 24), Osc(wave: .pulse, level: 0.25, unison: 2, spread: 16)],
                 cutoff: 1500, keytrack: 0.3, resonance: 0.15, envOct: 0.6, fenv: ADSR(a: 0.8, d: 1.5, s: 0.4, r: 1.2),
                 amp: ADSR(a: 0.7, d: 1.0, s: 0.85, r: 1.4), vibRate: 0.3, vibCents: 6)
  case "glassPad":
    return Patch(oscs: [Osc(wave: .sine, level: 0.2, octave: 1)], fm: FM(ratio: 2, index: 1.1, decay: 1.5, sustain: 0.25),
                 amp: ADSR(a: 0.35, d: 2.0, s: 0.6, r: 1.5), vibRate: 4, vibCents: 4, vibDelay: 0.5)
  case "airPad":
    return Patch(oscs: [Osc(wave: .sine, level: 0.6), Osc(wave: .tri, level: 0.15, octave: 1), Osc(wave: .noise, level: 0.12)],
                 cutoff: 2500, keytrack: 0.5, resonance: 0.4, envOct: 0.4, fenv: ADSR(a: 1, d: 2, s: 0.5, r: 1.5),
                 amp: ADSR(a: 1.0, d: 1.5, s: 0.75, r: 2.0))
  case "darkPad":
    return Patch(oscs: [Osc(wave: .saw, level: 0.5, unison: 2, spread: 14), Osc(wave: .saw, level: 0.25, octave: -1)],
                 cutoff: 600, keytrack: 0.2, resonance: 0.2, envOct: 0.4, fenv: ADSR(a: 1, d: 2, s: 0.5, r: 1.5),
                 amp: ADSR(a: 0.9, d: 1.0, s: 0.85, r: 1.5))
  case "pluck":
    return Patch(oscs: [Osc(wave: .saw, level: 0.55), Osc(wave: .pulse, level: 0.35, detune: 7)],
                 cutoff: 500, keytrack: 0.6, resonance: 0.25, envOct: 3.0, fenv: ADSR(a: 0.001, d: 0.16, s: 0, r: 0.12),
                 amp: ADSR(a: 0.002, d: 0.35, s: 0, r: 0.18))
  case "bell":
    return Patch(oscs: [Osc(wave: .sine, level: 0.3)], fm: FM(ratio: 3.5, index: 2.6, decay: 0.9, sustain: 0.1),
                 amp: ADSR(a: 0.002, d: 1.6, s: 0, r: 0.8))
  case "sawArp":
    return Patch(oscs: [Osc(wave: .saw, level: 0.7, unison: 3, spread: 14)],
                 cutoff: 1800, keytrack: 0.5, resonance: 0.2, envOct: 1.6, fenv: ADSR(a: 0.001, d: 0.12, s: 0.1, r: 0.1),
                 amp: ADSR(a: 0.002, d: 0.22, s: 0.25, r: 0.12))
  case "chipSquare":
    return Patch(oscs: [Osc(wave: .pulse25, level: 1)], amp: ADSR(a: 0.001, d: 0.08, s: 0.7, r: 0.03), quantize: true)
  case "stab":
    return Patch(oscs: [Osc(wave: .saw, level: 0.6, unison: 3, spread: 20), Osc(wave: .pulse, level: 0.3)],
                 cutoff: 1200, keytrack: 0.4, resonance: 0.2, envOct: 2.0, fenv: ADSR(a: 0.001, d: 0.12, s: 0.1, r: 0.1),
                 amp: ADSR(a: 0.002, d: 0.2, s: 0.2, r: 0.15))
  case "keys":
    return Patch(oscs: [Osc(wave: .sine, level: 0.08, octave: 1)], fm: FM(ratio: 1, index: 1.5, decay: 0.5, sustain: 0.15),
                 amp: ADSR(a: 0.002, d: 1.4, s: 0.25, r: 0.35))
  case "sawLead":
    return Patch(oscs: [Osc(wave: .saw, level: 0.5), Osc(wave: .saw, level: 0.5, detune: 8)],
                 cutoff: 2800, keytrack: 0.4, resonance: 0.2, envOct: 0.8, fenv: ADSR(a: 0.005, d: 0.25, s: 0.5, r: 0.2),
                 amp: ADSR(a: 0.008, d: 0.2, s: 0.8, r: 0.18), vibRate: 5.5, vibCents: 14, vibDelay: 0.25)
  case "squareLead":
    return Patch(oscs: [Osc(wave: .pulse, level: 0.6), Osc(wave: .saw, level: 0.2, octave: -1)],
                 cutoff: 2600, keytrack: 0.4, resonance: 0.15, envOct: 0.6, fenv: ADSR(a: 0.005, d: 0.25, s: 0.5, r: 0.2),
                 amp: ADSR(a: 0.005, d: 0.2, s: 0.8, r: 0.15), vibRate: 5.5, vibCents: 12, vibDelay: 0.25)
  default: // softLead
    return Patch(oscs: [Osc(wave: .sine, level: 0.8), Osc(wave: .tri, level: 0.25), Osc(wave: .noise, level: 0.02)],
                 cutoff: 3500, keytrack: 0.3, envOct: 0.3, fenv: ADSR(a: 0.03, d: 0.3, s: 0.6, r: 0.25),
                 amp: ADSR(a: 0.03, d: 0.3, s: 0.75, r: 0.25), vibRate: 5, vibCents: 16, vibDelay: 0.3)
  }
}

/// `notes` (`[t ms, length ms, pitch, velocity]`, on the video clock) played on `patch` into a
/// stem that starts at `originMs` and is `count` samples long.
func synthesize(_ notes: [[Double]], patch p: Patch, originMs: Double, count: Int, seed: UInt32) -> Stereo {
  var out = Stereo(count: count)
  let sr = Float(soundRate)
  var noise = Noise(seed)
  out.l.withUnsafeMutableBufferPointer { L in
    out.r.withUnsafeMutableBufferPointer { R in
      for (index, note) in notes.enumerated() where note.count >= 4 {
        let start = Int(((note[0] - originMs) / 1000 * soundRate).rounded())
        let held = Float(note[1] / 1000)
        let length = Int((held + p.amp.tail) * sr)
        guard start + length > 0, start < count else { continue }
        let f0 = Float(midiToHz(note[2]))
        let velocity = Float(note[3])
        let vgain = powf(velocity, 1.4)
        // Every oscillator's voices: frequency ratio, phase, and left/right gains.
        var voices: [(osc: Int, ratio: Float, phase: Float, gl: Float, gr: Float)] = []
        for (k, o) in p.oscs.enumerated() {
          for u in 0..<max(1, o.unison) {
            let offset: Float = o.unison > 1 ? (Float(u) / Float(o.unison - 1) - 0.5) * 2 * o.spread : 0
            let cents = o.detune + offset
            let pan: Float = o.unison > 1 ? (Float(u) / Float(o.unison - 1) * 2 - 1) * 0.6 : 0
            let level = o.level / sqrtf(Float(max(1, o.unison)))
            voices.append((k, powf(2, o.octave + cents / 1200), noise.next() * 0.5 + 0.5,
                           level * sqrtf(0.5 * (1 - pan)) * 1.414, level * sqrtf(0.5 * (1 + pan)) * 1.414))
          }
        }
        var fmCarrier: Float = 0, fmMod: Float = 0
        var svfL = SVF(), svfR = SVF()
        let k = 2 - 1.9 * min(max(p.resonance, 0), 0.98)
        let keyed = p.cutoff * powf(f0 / 261.6, p.keytrack) * powf(2, p.velToCutoff * (velocity - 0.6))
        var g: Float = SVF.g(keyed)
        var nState = Noise(seed &+ UInt32(index) &* 7919)
        for i in 0..<length {
          let at = start + i
          if at < 0 { continue }
          if at >= count { break }
          let t = Float(i) / sr
          let env = p.amp.level(t, off: held)
          var mult: Float = 1
          if p.vibCents > 0 {
            let fade = min(1, max(0, (t - p.vibDelay) / 0.3))
            mult = powf(2, p.vibCents * fade * sinf(2 * Float.pi * p.vibRate * t) / 1200)
          }
          let f = f0 * mult
          var sl: Float = 0, sr2: Float = 0
          for v in 0..<voices.count {
            let o = p.oscs[voices[v].osc]
            let dt = f * voices[v].ratio / sr
            var ph = voices[v].phase + dt
            if ph >= 1 { ph -= 1 }
            voices[v].phase = ph
            let x: Float
            switch o.wave {
            case .saw: x = sawOsc(ph, dt)
            case .pulse: x = pulseOsc(ph, dt)
            case .pulse25: x = pulseOsc(ph, dt, width: 0.25)
            case .tri: x = triOsc(ph)
            case .sine: x = sineOsc(ph)
            case .noise: x = nState.next()
            }
            sl += x * voices[v].gl
            sr2 += x * voices[v].gr
          }
          if let fm = p.fm {
            fmMod += f * fm.ratio / sr
            if fmMod >= 1 { fmMod -= 1 }
            fmCarrier += f / sr
            if fmCarrier >= 1 { fmCarrier -= 1 }
            let index = fm.index * expf(-t / max(fm.decay, 0.01)) + fm.sustain
            let x = sinf(2 * Float.pi * fmCarrier + index * sinf(2 * Float.pi * fmMod))
            sl += x
            sr2 += x
          }
          if p.cutoff > 0 {
            if i & 15 == 0 {
              let fe = p.fenv.level(t, off: held)
              g = SVF.g(min(keyed * powf(2, p.envOct * fe), 18_000))
            }
            sl = svfL.tick(sl, g: g, k: k).lp
            sr2 = svfR.tick(sr2, g: g, k: k).lp
          }
          if p.drive > 0 {
            let d = 1 + p.drive * 3
            sl = tanhf(sl * d) / sqrtf(d)
            sr2 = tanhf(sr2 * d) / sqrtf(d)
          }
          if p.quantize {
            sl = (sl * 7).rounded() / 7
            sr2 = (sr2 * 7).rounded() / 7
          }
          let a = env * vgain
          L[at] += sl * a
          R[at] += sr2 * a
        }
      }
    }
  }
  return out
}

// MARK: - General MIDI

let gmBank = URL(filePath: "/System/Library/Components/CoreAudio.component/Contents/Resources/gs_instruments.dls")

/// `notes` played offline on General MIDI `program` (or the drum kit) from the Mac's own
/// instruments. Nothing is played aloud: the engine renders into buffers.
func sample(_ notes: [[Double]], program: UInt8, drums: Bool = false, originMs: Double, count: Int) throws -> Stereo {
  let engine = AVAudioEngine()
  let sampler = AVAudioUnitSampler()
  engine.attach(sampler)
  let format = AVAudioFormat(standardFormatWithSampleRate: soundRate, channels: 2)!
  engine.connect(sampler, to: engine.mainMixerNode, format: format)
  let chunk: AVAudioFrameCount = 128
  try engine.enableManualRenderingMode(.offline, format: format, maximumFrameCount: 4096)
  try sampler.loadSoundBankInstrument(
    at: gmBank, program: program,
    bankMSB: UInt8(drums ? kAUSampler_DefaultPercussionBankMSB : kAUSampler_DefaultMelodicBankMSB),
    bankLSB: UInt8(kAUSampler_DefaultBankLSB))
  try engine.start()
  defer { engine.stop() }
  // Note-ons and note-offs by sample; at the same sample, offs first.
  var events: [(at: Int, on: Bool, note: UInt8, velocity: UInt8)] = []
  for n in notes where n.count >= 4 {
    let at = Int(((n[0] - originMs) / 1000 * soundRate).rounded())
    let off = at + max(1, Int(n[1] / 1000 * soundRate))
    let note = UInt8(max(0, min(127, n[2].rounded())))
    let velocity = UInt8(max(1, min(127, 20 + 107 * n[3])))
    events.append((at, true, note, velocity))
    events.append((off, false, note, 0))
  }
  events.sort { $0.at != $1.at ? $0.at < $1.at : (!$0.on && $1.on) }
  var out = Stereo(count: count)
  guard let buffer = AVAudioPCMBuffer(pcmFormat: engine.manualRenderingFormat, frameCapacity: chunk) else { return out }
  var held = [Int](repeating: 0, count: 128)
  var e = 0
  var frame = 0
  // A little past the end, for tails.
  let last = count
  while frame < last {
    while e < events.count, events[e].at < frame + Int(chunk) {
      let ev = events[e]
      if ev.on {
        held[Int(ev.note)] += 1
        sampler.startNote(ev.note, withVelocity: ev.velocity, onChannel: drums ? 9 : 0)
      } else {
        held[Int(ev.note)] = max(0, held[Int(ev.note)] - 1)
        if held[Int(ev.note)] == 0 { sampler.stopNote(ev.note, onChannel: drums ? 9 : 0) }
      }
      e += 1
    }
    let n = min(chunk, AVAudioFrameCount(last - frame))
    let status = try engine.renderOffline(n, to: buffer)
    guard status == .success, let data = buffer.floatChannelData else { break }
    let got = Int(buffer.frameLength)
    for i in 0..<got {
      out.l[frame + i] = data[0][i]
      out.r[frame + i] = data[1][i]
    }
    frame += max(got, 1)
  }
  return out
}

// MARK: - Drums

/// One drum sound, at full velocity.
func drumSound(_ voice: String, kit: String, perc: String, velocity: Float = 1, seed: UInt32 = 1) -> [Float] {
  let sr = Float(soundRate)
  var noise = Noise(seed &+ 17)
  func make(_ seconds: Float, _ body: (Float, inout Noise) -> Float) -> [Float] {
    let n = Int(seconds * sr)
    var out = [Float](repeating: 0, count: n)
    for i in 0..<n { out[i] = body(Float(i) / sr, &noise) }
    // No click at the end.
    let fade = min(n, Int(0.004 * sr))
    for i in 0..<fade { out[n - 1 - i] *= Float(i) / Float(fade) }
    return out
  }
  /// A sine falling from `f0 + sweep` to `f0`.
  func thump(_ f0: Float, sweep: Float, sweepTime: Float, decay: Float, drive: Float, length: Float, click: Float) -> [Float] {
    var phase: Float = 0
    var hp = Biquad.highpass(3_000)
    return make(length) { t, n in
      let f = f0 + sweep * expf(-t / sweepTime)
      phase += f / sr
      let body = sinf(2 * Float.pi * phase) * expf(-t / decay)
      let c = t < 0.004 ? hp.process(n.next()) * click * (1 - t / 0.004) : 0
      return tanhf((body + c) * (1 + drive)) / tanhf(1 + drive)
    }
  }
  func hiss(_ length: Float, decay: Float, hpHz: Double, lpHz: Double, metal: Float) -> [Float] {
    var hp = Biquad.highpass(hpHz, q: 0.8)
    var lp = Biquad.lowpass(lpHz)
    let ratios: [Float] = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0]
    var phases = [Float](repeating: 0, count: 6)
    return make(length) { t, n in
      var m: Float = 0
      if metal > 0 {
        for k in 0..<6 {
          phases[k] += ratios[k] * 1.7 / sr
          if phases[k] >= 1 { phases[k] -= 1 }
          m += phases[k] < 0.5 ? 1 : -1
        }
        m /= 6
      }
      let x = n.next() * (1 - metal) + m * metal
      return lp.process(hp.process(x)) * expf(-t / decay)
    }
  }
  switch (voice, kit) {
  case ("kick", "boom"): return thump(45, sweep: 90, sweepTime: 0.04, decay: 1.1, drive: 1.2, length: 1.6, click: 0.3)
  case ("kick", "electro"): return thump(55, sweep: 100, sweepTime: 0.03, decay: 0.25, drive: 0.6, length: 0.45, click: 0.5)
  case ("kick", "epic"): return thump(42, sweep: 80, sweepTime: 0.06, decay: 0.8, drive: 0.8, length: 1.5, click: 0.4)
  case ("kick", "chip"):
    var phase: Float = 0
    return make(0.22) { t, _ in
      phase += (50 + 150 * expf(-t / 0.03)) / sr
      if phase >= 1 { phase -= 1 }
      return (phase < 0.5 ? 0.8 : -0.8) * expf(-t / 0.1)
    }
  case ("kick", _): return thump(50, sweep: 130, sweepTime: 0.035, decay: 0.33, drive: 0.6, length: 0.6, click: 0.5)
  case ("snare", "chip"):
    var held: Float = 0
    return make(0.25) { t, n in
      if Int(t * 8_000) != Int((t - 1 / sr) * 8_000) { held = n.next() }
      return held * 0.7 * expf(-t / 0.09)
    }
  case ("snare", _):
    let (tone, decay, noiseDecay): (Float, Float, Float) = switch kit {
    case "boom": (200, 0.05, 0.12)
    case "electro": (190, 0.07, 0.25)
    case "epic": (160, 0.09, 0.4)
    default: (185, 0.08, 0.16)
    }
    var phase1: Float = 0, phase2: Float = 0
    var hp = Biquad.highpass(1_500, q: 0.7)
    var lp = Biquad.lowpass(9_000)
    return make(max(noiseDecay * 4, 0.3)) { t, n in
      phase1 += tone / sr
      phase2 += tone * 1.78 / sr
      let body = (sinf(2 * Float.pi * phase1) * 0.6 + sinf(2 * Float.pi * phase2) * 0.3) * expf(-t / decay)
      let snap = lp.process(hp.process(n.next())) * expf(-t / noiseDecay) * 0.9
      return tanhf((body + snap) * 1.4)
    }
  case ("clap", _):
    var bp = Biquad.bandpass(1_200, q: 1.2)
    return make(0.5) { t, n in
      let bursts: Float = [0, 0.011, 0.022].reduce(0) { a, s in a + (t >= s && t < s + 0.009 ? expf(-(t - s) / 0.004) : 0) }
      let tail = t >= 0.022 ? expf(-(t - 0.022) / 0.14) * 0.6 : 0
      return bp.process(n.next()) * (bursts + tail) * 2.2
    }
  case ("hat", "chip"): return hiss(0.06, decay: 0.02, hpHz: 7_000, lpHz: 16_000, metal: 0)
  case ("hat", _): return hiss(0.14, decay: 0.04, hpHz: 7_000, lpHz: 15_000, metal: 0.55)
  case ("open", _): return hiss(0.7, decay: 0.3, hpHz: 6_500, lpHz: 14_000, metal: 0.55)
  case ("crash", _): return hiss(2.8, decay: 1.1, hpHz: 4_000, lpHz: 15_000, metal: 0.35)
  case ("ride", _):
    let ping = hiss(1.2, decay: 0.7, hpHz: 5_000, lpHz: 12_000, metal: 0.7)
    var phase: Float = 0
    return ping.enumerated().map { i, x in
      phase += 3_100 / sr
      return x * 0.8 + sinf(2 * Float.pi * phase) * 0.12 * expf(-Float(i) / sr / 0.6)
    }
  case ("tom", _):
    let f = 180 - 110 * min(max(velocity - 0.5, 0), 0.5) * 2
    return thump(f, sweep: f * 0.6, sweepTime: 0.05, decay: 0.28, drive: 0.4, length: 0.7, click: 0.3)
  case ("perc", _):
    switch perc {
    case "taiko":
      return thump(70, sweep: 60, sweepTime: 0.06, decay: 0.5, drive: 0.7, length: 1.2, click: 0.6)
    case "tambourine":
      var hp = Biquad.highpass(5_000)
      return make(0.3) { t, n in
        let jingle = t < 0.08 ? 1 + 0.5 * sinf(t * 2 * Float.pi * 60) : 1
        return hp.process(n.next()) * expf(-t / 0.07) * jingle
      }
    case "ride":
      return drumSound("ride", kit: kit, perc: perc)
    default: // shaker
      var bp = Biquad.bandpass(6_500, q: 1.3)
      return make(0.12) { t, n in
        let env = t < 0.012 ? t / 0.012 : expf(-(t - 0.012) / 0.035)
        return bp.process(n.next()) * env * 1.6
      }
    }
  default:
    return []
  }
}

/// Where each drum sits left to right, and how loud against the kick.
func drumPlace(_ voice: String) -> (pan: Float, gain: Float) {
  switch voice {
  case "kick": return (0, 1)
  case "snare": return (0.02, 0.8)
  case "clap": return (-0.04, 0.6)
  case "hat": return (0.28, 0.32)
  case "open": return (0.28, 0.3)
  case "perc": return (-0.32, 0.35)
  case "tom": return (-0.15, 0.7)
  case "crash": return (-0.22, 0.32)
  case "ride": return (0.3, 0.3)
  default: return (0, 0.5)
  }
}

func panGains(_ pan: Float) -> (Float, Float) {
  let p = (min(max(pan, -1), 1) + 1) * Float.pi / 4
  return (cosf(p) * 1.414, sinf(p) * 1.414)
}

/// General MIDI drum notes.
func gmDrum(_ voice: String, perc: String, velocity: Float) -> UInt8 {
  switch voice {
  case "kick": return 36
  case "snare": return 38
  case "clap": return 39
  case "hat": return 42
  case "open": return 46
  case "crash": return 49
  case "ride": return 51
  case "tom": return velocity > 0.75 ? 45 : velocity > 0.65 ? 47 : 50
  default:
    switch perc {
    case "tambourine": return 54
    case "taiko": return 41
    case "ride": return 51
    default: return 70
    }
  }
}

// MARK: - Sound effects

/// One sound effect, starting where it should be laid (`lead`: how many samples before its
/// moment it begins).
func effect(_ kind: String, lengthMs: Double, seed: UInt32) -> (Stereo, lead: Int) {
  let sr = Float(soundRate)
  let n = max(1, Int(lengthMs / 1000 * soundRate))
  var noiseL = Noise(seed &+ 1), noiseR = Noise(seed &+ 2)
  switch kind {
  case "riser":
    var out = Stereo(count: n)
    var svfL = SVF(), svfR = SVF()
    var phase: Float = 0
    for i in 0..<n {
      let x = Float(i) / Float(n)
      let f = 300 * powf(30, x)
      let g = SVF.g(f)
      let amp = x * x
      phase += (200 * powf(8, x)) / sr
      if phase >= 1 { phase -= 1 }
      let tone = sawOsc(phase, 200 * powf(8, x) / sr) * 0.12
      out.l[i] = (svfL.tick(noiseL.next(), g: g, k: 0.6).bp + tone) * amp
      out.r[i] = (svfR.tick(noiseR.next(), g: g, k: 0.6).bp + tone) * amp
    }
    let fade = min(n, 240)
    for i in 0..<fade {
      out.l[n - 1 - i] *= Float(i) / Float(fade)
      out.r[n - 1 - i] *= Float(i) / Float(fade)
    }
    return (out, n)
  case "fall":
    var out = Stereo(count: n)
    var svfL = SVF(), svfR = SVF()
    for i in 0..<n {
      let x = Float(i) / Float(n)
      let g = SVF.g(6_000 * powf(0.05, x))
      let amp = (1 - x) * (1 - x) * min(1, Float(i) / 200)
      out.l[i] = svfL.tick(noiseL.next(), g: g, k: 0.7).bp * amp
      out.r[i] = svfR.tick(noiseR.next(), g: g, k: 0.7).bp * amp
    }
    return (out, 0)
  case "impact":
    let len = Int(2.5 * sr)
    var out = Stereo(count: len)
    var phase: Float = 0
    var lp = Biquad.lowpass(2_000)
    for i in 0..<len {
      let t = Float(i) / sr
      phase += (30 + 25 * expf(-t / 0.25)) / sr
      let boom = sinf(2 * Float.pi * phase) * expf(-t / 0.8) * 0.9
      let crack = lp.process(noiseL.next()) * expf(-t / 0.25) * 0.5
      let x = tanhf((boom + crack) * 1.3)
      out.l[i] = x
      out.r[i] = x
    }
    return (out, 0)
  case "whoosh", "whooshOut":
    var out = Stereo(count: n)
    var svfL = SVF(), svfR = SVF()
    let rising = kind == "whoosh"
    for i in 0..<n {
      let x = Float(i) / Float(n)
      let bell = powf(sinf(Float.pi * min(1, x / 0.9)), 2) * (x < 0.6 ? x / 0.6 : 1)
      let f: Float = rising ? 500 * powf(8, sinf(Float.pi * x * 0.8)) : 4_000 * powf(0.15, x)
      let g = SVF.g(f)
      let pan = rising ? x * 2 - 1 : 1 - x * 2
      let (gl, gr) = panGains(pan * 0.7)
      let s = svfL.tick(noiseL.next(), g: g, k: 0.9).bp
      _ = svfR.tick(noiseR.next(), g: g, k: 0.9)
      out.l[i] = s * bell * gl * 0.8
      out.r[i] = s * bell * gr * 0.8
    }
    // Loudest a little after the zoom starts.
    return (out, Int(Float(n) * 0.35))
  case "tick":
    let len = Int(0.03 * sr)
    var out = Stereo(count: len)
    var phase: Float = 0
    var hp = Biquad.highpass(2_000)
    for i in 0..<len {
      let t = Float(i) / sr
      phase += 2_600 / sr
      let x = sinf(2 * Float.pi * phase) * expf(-t / 0.004) * 0.6 + hp.process(noiseL.next()) * expf(-t / 0.002) * 0.4
      out.l[i] = x
      out.r[i] = x
    }
    return (out, 0)
  case "key":
    let len = Int(0.025 * sr)
    var out = Stereo(count: len)
    var bp = Biquad.bandpass(Double(2_000 + noiseR.next() * 800 + 800), q: 1.5)
    for i in 0..<len {
      let t = Float(i) / sr
      let x = bp.process(noiseL.next()) * expf(-t / 0.005)
      out.l[i] = x
      out.r[i] = x
    }
    return (out, 0)
  case "scribble":
    var out = Stereo(count: n)
    var bp = Biquad.bandpass(3_200, q: 0.9)
    var wobble: Float = 0
    for i in 0..<n {
      if i % 240 == 0 { wobble = max(0, noiseR.next() * 0.5 + 0.5) }
      let edge = min(1, min(Float(i), Float(n - i)) / 480)
      let x = bp.process(noiseL.next()) * wobble * edge
      out.l[i] = x
      out.r[i] = x
    }
    return (out, 0)
  default:
    return (Stereo(count: 0), 0)
  }
}
