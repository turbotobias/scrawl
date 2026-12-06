import AVFoundation
import Accelerate
import Foundation

// The building blocks of Studio's sound (Sound.swift): filters, envelopes, a reverb, an echo,
// dynamics, loudness, and reading and writing audio files. Everything works offline on whole
// buffers of 32-bit float samples, one array per channel.

let soundRate: Double = 48_000

/// A stereo signal: one array of samples per channel.
struct Stereo {
  var l: [Float]
  var r: [Float]

  init(count: Int) {
    l = [Float](repeating: 0, count: max(0, count))
    r = l
  }

  init(l: [Float], r: [Float]) {
    self.l = l
    self.r = r
  }

  var count: Int { l.count }

  /// Adds `other` (times `gain`) starting at `offset` here; what falls outside is dropped.
  mutating func add(_ other: Stereo, at offset: Int = 0, gain: Float = 1) {
    add(l: other.l, r: other.r, at: offset, gain: gain)
  }

  mutating func add(l ol: [Float], r or: [Float], at offset: Int, gain: Float) {
    let start = max(0, offset)
    let skip = start - offset
    let n = min(count - start, ol.count - skip)
    guard n > 0 else { return }
    var g = gain
    ol.withUnsafeBufferPointer { src in
      l.withUnsafeMutableBufferPointer { dst in
        vDSP_vsma(src.baseAddress! + skip, 1, &g, dst.baseAddress! + start, 1, dst.baseAddress! + start, 1, vDSP_Length(n))
      }
    }
    or.withUnsafeBufferPointer { src in
      r.withUnsafeMutableBufferPointer { dst in
        vDSP_vsma(src.baseAddress! + skip, 1, &g, dst.baseAddress! + start, 1, dst.baseAddress! + start, 1, vDSP_Length(n))
      }
    }
  }

  /// A mono sound added at `offset`, with a gain per side.
  mutating func add(mono x: [Float], at offset: Int, left: Float, right: Float) {
    let start = max(0, offset)
    let skip = start - offset
    let n = min(count - start, x.count - skip)
    guard n > 0 else { return }
    var gl = left, gr = right
    x.withUnsafeBufferPointer { src in
      l.withUnsafeMutableBufferPointer { dst in
        vDSP_vsma(src.baseAddress! + skip, 1, &gl, dst.baseAddress! + start, 1, dst.baseAddress! + start, 1, vDSP_Length(n))
      }
      r.withUnsafeMutableBufferPointer { dst in
        vDSP_vsma(src.baseAddress! + skip, 1, &gr, dst.baseAddress! + start, 1, dst.baseAddress! + start, 1, vDSP_Length(n))
      }
    }
  }

  mutating func scale(_ gain: Float) {
    var g = gain
    vDSP_vsmul(l, 1, &g, &l, 1, vDSP_Length(count))
    vDSP_vsmul(r, 1, &g, &r, 1, vDSP_Length(count))
  }

  /// Multiplies by a gain per sample.
  mutating func multiply(_ gains: [Float]) {
    let n = min(count, gains.count)
    vDSP_vmul(l, 1, gains, 1, &l, 1, vDSP_Length(n))
    vDSP_vmul(r, 1, gains, 1, &r, 1, vDSP_Length(n))
  }

  var peak: Float {
    var a: Float = 0, b: Float = 0
    vDSP_maxmgv(l, 1, &a, vDSP_Length(count))
    vDSP_maxmgv(r, 1, &b, vDSP_Length(count))
    return max(a, b)
  }

  var mono: [Float] {
    var out = [Float](repeating: 0, count: count)
    var half: Float = 0.5
    vDSP_vasm(l, 1, r, 1, &half, &out, 1, vDSP_Length(count))
    return out
  }
}

@inline(__always) func dbToGain(_ db: Float) -> Float { powf(10, db / 20) }
@inline(__always) func gainToDb(_ g: Float) -> Float { 20 * log10f(max(g, 1e-9)) }
@inline(__always) func midiToHz(_ note: Double) -> Double { 440 * pow(2, (note - 69) / 12) }

// MARK: - Filters

/// A second-order filter (Robert Bristow-Johnson's cookbook), transposed direct form II.
struct Biquad {
  var b0: Float = 1, b1: Float = 0, b2: Float = 0, a1: Float = 0, a2: Float = 0
  var z1: Float = 0, z2: Float = 0

  private static func make(_ b0: Double, _ b1: Double, _ b2: Double, _ a0: Double, _ a1: Double, _ a2: Double) -> Biquad {
    Biquad(b0: Float(b0 / a0), b1: Float(b1 / a0), b2: Float(b2 / a0), a1: Float(a1 / a0), a2: Float(a2 / a0))
  }

  private static func w(_ f: Double, _ sr: Double) -> (Double, Double, Double) {
    let w0 = 2 * Double.pi * min(max(f, 5), sr * 0.49) / sr
    return (w0, cos(w0), sin(w0))
  }

  static func lowpass(_ f: Double, q: Double = 0.7071, sr: Double = soundRate) -> Biquad {
    let (_, c, s) = w(f, sr), alpha = s / (2 * q)
    return make((1 - c) / 2, 1 - c, (1 - c) / 2, 1 + alpha, -2 * c, 1 - alpha)
  }

  static func highpass(_ f: Double, q: Double = 0.7071, sr: Double = soundRate) -> Biquad {
    let (_, c, s) = w(f, sr), alpha = s / (2 * q)
    return make((1 + c) / 2, -(1 + c), (1 + c) / 2, 1 + alpha, -2 * c, 1 - alpha)
  }

  static func bandpass(_ f: Double, q: Double = 1, sr: Double = soundRate) -> Biquad {
    let (_, c, s) = w(f, sr), alpha = s / (2 * q)
    return make(alpha, 0, -alpha, 1 + alpha, -2 * c, 1 - alpha)
  }

  static func peak(_ f: Double, db: Double, q: Double = 1, sr: Double = soundRate) -> Biquad {
    let (_, c, s) = w(f, sr), alpha = s / (2 * q), a = pow(10, db / 40)
    return make(1 + alpha * a, -2 * c, 1 - alpha * a, 1 + alpha / a, -2 * c, 1 - alpha / a)
  }

  static func lowShelf(_ f: Double, db: Double, sr: Double = soundRate) -> Biquad {
    let (_, c, s) = w(f, sr), a = pow(10, db / 40), alpha = s / 2 * sqrt(2), sa = 2 * sqrt(a) * alpha
    return make(a * ((a + 1) - (a - 1) * c + sa), 2 * a * ((a - 1) - (a + 1) * c), a * ((a + 1) - (a - 1) * c - sa),
                (a + 1) + (a - 1) * c + sa, -2 * ((a - 1) + (a + 1) * c), (a + 1) + (a - 1) * c - sa)
  }

  static func highShelf(_ f: Double, db: Double, sr: Double = soundRate) -> Biquad {
    let (_, c, s) = w(f, sr), a = pow(10, db / 40), alpha = s / 2 * sqrt(2), sa = 2 * sqrt(a) * alpha
    return make(a * ((a + 1) + (a - 1) * c + sa), -2 * a * ((a - 1) + (a + 1) * c), a * ((a + 1) + (a - 1) * c - sa),
                (a + 1) - (a - 1) * c + sa, 2 * ((a - 1) - (a + 1) * c), (a + 1) - (a - 1) * c - sa)
  }

  @inline(__always) mutating func process(_ x: Float) -> Float {
    let y = b0 * x + z1
    z1 = b1 * x - a1 * y + z2
    z2 = b2 * x - a2 * y
    return y
  }

  mutating func run(_ buffer: inout [Float]) {
    buffer.withUnsafeMutableBufferPointer { p in
      for i in 0..<p.count { p[i] = process(p[i]) }
    }
  }
}

/// Runs `filters` (fresh state per channel) over both channels.
func filter(_ s: inout Stereo, _ filters: [Biquad]) {
  for f in filters {
    var a = f, b = f
    a.run(&s.l)
    b.run(&s.r)
  }
}

/// A state-variable filter whose cutoff can move every sample (Zavalishin's topology-preserving
/// form): stable under fast sweeps and resonance.
struct SVF {
  var ic1: Float = 0, ic2: Float = 0

  /// `g = tan(pi * f / sr)`, `k = 1 / q`.
  @inline(__always) mutating func tick(_ x: Float, g: Float, k: Float) -> (lp: Float, bp: Float, hp: Float) {
    let a1 = 1 / (1 + g * (g + k))
    let a2 = g * a1
    let a3 = g * a2
    let v3 = x - ic2
    let v1 = a1 * ic1 + a2 * v3
    let v2 = ic2 + a2 * ic1 + a3 * v3
    ic1 = 2 * v1 - ic1
    ic2 = 2 * v2 - ic2
    return (v2, v1, x - k * v1 - v2)
  }

  @inline(__always) static func g(_ f: Float, sr: Float = Float(soundRate)) -> Float {
    tanf(Float.pi * min(max(f, 10), sr * 0.45) / sr)
  }
}

/// Attack, decay (to sustain) and release, in seconds; the level at a time since the note began.
struct ADSR {
  var a: Float
  var d: Float
  var s: Float
  var r: Float

  @inline(__always) func held(_ t: Float) -> Float {
    if t < a { return t / max(a, 1e-4) }
    let k = t - a
    return s + (1 - s) * expf(-k * 4 / max(d, 1e-3))
  }

  /// `t` since the start, `off` when the key was let go.
  @inline(__always) func level(_ t: Float, off: Float) -> Float {
    if t < off { return held(t) }
    return held(off) * expf(-(t - off) * 5 / max(r, 1e-3))
  }

  /// How long after the key is let go there is still something to hear.
  var tail: Float { r * 1.4 + 0.005 }
}

// MARK: - Oscillators

@inline(__always) func polyBlep(_ t: Float, _ dt: Float) -> Float {
  if t < dt {
    let x = t / dt
    return x + x - x * x - 1
  } else if t > 1 - dt {
    let x = (t - 1) / dt
    return x * x + x + x + 1
  }
  return 0
}

@inline(__always) func sawOsc(_ t: Float, _ dt: Float) -> Float { 2 * t - 1 - polyBlep(t, dt) }

@inline(__always) func pulseOsc(_ t: Float, _ dt: Float, width: Float = 0.5) -> Float {
  var t2 = t + (1 - width)
  if t2 >= 1 { t2 -= 1 }
  return (t < width ? 1 : -1) + polyBlep(t, dt) - polyBlep(t2, dt)
}

@inline(__always) func triOsc(_ t: Float) -> Float { 4 * abs(t - 0.5) - 1 }
@inline(__always) func sineOsc(_ t: Float) -> Float { sinf(2 * Float.pi * t) }

/// White noise from a seed: the same seed, the same noise.
struct Noise {
  var state: UInt32
  init(_ seed: UInt32) { state = seed == 0 ? 0x9E37_79B9 : seed }
  @inline(__always) mutating func next() -> Float {
    state ^= state << 13
    state ^= state >> 17
    state ^= state << 5
    return Float(Int32(bitPattern: state)) / Float(Int32.max)
  }
}

// MARK: - Reverb

/// An eight-line feedback delay network: diffused input, damped lines mixed by a Householder
/// matrix, decaying in `decay` seconds (to -60 dB).
func reverb(_ input: Stereo, decay: Float, size: Float = 1, damping: Float = 6_000, predelayMs: Float = 18) -> Stereo {
  let n = input.count
  let sr = Float(soundRate)
  let tail = Int(min(decay, 8) * sr)
  var out = Stereo(count: n + tail)
  let base: [Float] = [1557, 1617, 1491, 1422, 1277, 1356, 1188, 1116]
  let scale = (0.75 + 0.6 * min(max(size, 0), 1)) * sr / 44_100
  let lengths = base.map { max(64, Int($0 * scale)) }
  var offsets = [Int](repeating: 0, count: 9)
  for k in 0..<8 { offsets[k + 1] = offsets[k] + lengths[k] }
  var lines = [Float](repeating: 0, count: offsets[8])
  var heads = [Int](repeating: 0, count: 8)
  let gains = lengths.map { powf(10, -3 * Float($0) / (max(decay, 0.1) * sr)) }
  let dampCoef = expf(-2 * Float.pi * damping / sr)
  var lp = [Float](repeating: 0, count: 8)
  // Input diffusion: four allpasses per channel (the right's a little longer).
  let apLengths = [142, 107, 379, 277].map { Int(Float($0) * sr / 44_100) } + [142, 107, 379, 277].map { Int(Float($0 + 23) * sr / 44_100) }
  var apOffsets = [Int](repeating: 0, count: 9)
  for k in 0..<8 { apOffsets[k + 1] = apOffsets[k] + apLengths[k] }
  var aps = [Float](repeating: 0, count: apOffsets[8])
  var apHeads = [Int](repeating: 0, count: 8)
  let pre = Int(predelayMs / 1000 * sr)
  var y = [Float](repeating: 0, count: 8)
  input.l.withUnsafeBufferPointer { inL in
    input.r.withUnsafeBufferPointer { inR in
      out.l.withUnsafeMutableBufferPointer { oL in
        out.r.withUnsafeMutableBufferPointer { oR in
          lines.withUnsafeMutableBufferPointer { line in
            aps.withUnsafeMutableBufferPointer { ap in
              for i in 0..<(n + tail) {
                let j = i - pre
                var xl: Float = j >= 0 && j < n ? inL[j] : 0
                var xr: Float = j >= 0 && j < n ? inR[j] : 0
                for k in 0..<4 {
                  let pl = apOffsets[k] + apHeads[k]
                  let dl = ap[pl]
                  let vl = xl + 0.6 * dl
                  ap[pl] = vl
                  xl = dl - 0.6 * vl
                  apHeads[k] += 1
                  if apHeads[k] == apLengths[k] { apHeads[k] = 0 }
                  let pr = apOffsets[k + 4] + apHeads[k + 4]
                  let dr = ap[pr]
                  let vr = xr + 0.6 * dr
                  ap[pr] = vr
                  xr = dr - 0.6 * vr
                  apHeads[k + 4] += 1
                  if apHeads[k + 4] == apLengths[k + 4] { apHeads[k + 4] = 0 }
                }
                var sum: Float = 0
                for k in 0..<8 {
                  let v = line[offsets[k] + heads[k]]
                  lp[k] = v * (1 - dampCoef) + lp[k] * dampCoef
                  y[k] = lp[k] * gains[k]
                  sum += y[k]
                }
                let h = sum * 0.25
                for k in 0..<8 {
                  line[offsets[k] + heads[k]] = y[k] - h + (k % 2 == 0 ? xl : xr) * 0.5
                  heads[k] += 1
                  if heads[k] == lengths[k] { heads[k] = 0 }
                }
                oL[i] = (y[0] - y[2] + y[4] - y[6]) * 0.5
                oR[i] = (y[1] - y[3] + y[5] - y[7]) * 0.5
              }
            }
          }
        }
      }
    }
  }
  // Keep the low end out of the tail.
  filter(&out, [Biquad.highpass(160)])
  return out
}

/// A ping-pong echo, darker with each repeat.
func echo(_ input: Stereo, delayMs: Double, feedback: Float) -> Stereo {
  let n = input.count
  let d = max(1, Int(delayMs / 1000 * soundRate))
  let repeats = Int(ceil(log(0.001) / log(Double(max(feedback, 0.05)))))
  let tail = min(d * repeats, Int(soundRate * 6))
  var out = Stereo(count: n + tail)
  var lineL = [Float](repeating: 0, count: d)
  var lineR = [Float](repeating: 0, count: d)
  var head = 0
  var lpL: Float = 0, lpR: Float = 0
  let damp: Float = 0.35
  for i in 0..<(n + tail) {
    let xl = i < n ? input.l[i] : 0
    let xr = i < n ? input.r[i] : 0
    let dl = lineL[head], dr = lineR[head]
    lpL += (dl - lpL) * (1 - damp)
    lpR += (dr - lpR) * (1 - damp)
    // Left feeds right and right feeds left.
    lineL[head] = (xl + xr) * 0.5 + lpR * feedback
    lineR[head] = lpL * feedback
    head = (head + 1) % d
    out.l[i] = dl
    out.r[i] = dr
  }
  filter(&out, [Biquad.highpass(250)])
  return out
}

// MARK: - Dynamics

/// A feed-forward compressor, both channels by the louder; returns the gain reduction applied.
func compress(_ s: inout Stereo, thresholdDb: Float, ratio: Float, attackMs: Float, releaseMs: Float, kneeDb: Float = 6, makeupDb: Float = 0) {
  let sr = Float(soundRate)
  let att = expf(-1 / (attackMs / 1000 * sr))
  let rel = expf(-1 / (releaseMs / 1000 * sr))
  var env: Float = 0
  let makeup = dbToGain(makeupDb)
  let n = s.count
  s.l.withUnsafeMutableBufferPointer { l in
    s.r.withUnsafeMutableBufferPointer { r in
      for i in 0..<n {
        let level = gainToDb(max(abs(l[i]), abs(r[i])))
        let over = level - thresholdDb
        var reduction: Float = 0
        if over > kneeDb / 2 {
          reduction = over * (1 - 1 / ratio)
        } else if over > -kneeDb / 2 {
          let x = over + kneeDb / 2
          reduction = (1 - 1 / ratio) * x * x / (2 * kneeDb)
        }
        env = reduction > env ? att * env + (1 - att) * reduction : rel * env + (1 - rel) * reduction
        let g = dbToGain(-env) * makeup
        l[i] *= g
        r[i] *= g
      }
    }
  }
}

/// A brick-wall limiter that looks ahead `lookaheadMs`, so peaks never pass `ceiling`.
func limit(_ s: inout Stereo, ceiling: Float, lookaheadMs: Float = 5, releaseMs: Float = 80) {
  let n = s.count
  guard n > 0 else { return }
  let la = max(1, Int(lookaheadMs / 1000 * Float(soundRate)))
  var need = [Float](repeating: 1, count: n + la)
  for i in 0..<n {
    let p = max(abs(s.l[i]), abs(s.r[i]))
    if p > ceiling { need[i] = ceiling / p }
  }
  // The smallest gain needed over the next `la` samples (van Herk / Gil-Werman), then averaged
  // over `la`: the gain reaches what each peak needs exactly when it arrives, smoothly.
  let total = n + la
  let block = la + 1
  var pre = need, suf = need
  for i in 1..<total where i % block != 0 { pre[i] = min(pre[i - 1], need[i]) }
  for i in stride(from: total - 2, through: 0, by: -1) where i % block != block - 1 { suf[i] = min(suf[i + 1], need[i]) }
  var ahead = [Float](repeating: 1, count: total)
  for i in 0..<total { ahead[i] = min(suf[i], pre[min(i + la, total - 1)]) }
  var smooth = [Float](repeating: 1, count: n)
  var sum: Float = Float(la)
  var window = [Float](repeating: 1, count: la)
  var w = 0
  let rel = expf(-1 / (releaseMs / 1000 * Float(soundRate)))
  var g: Float = 1
  for i in 0..<n {
    let v = ahead[i]
    sum += v - window[w]
    window[w] = v
    w = (w + 1) % la
    let target = min(sum / Float(la), v)
    g = target < g ? target : rel * g + (1 - rel) * target
    smooth[i] = min(g, need[i])
  }
  s.multiply(smooth)
}

/// Gentle saturation, `amount` 0..1, the level kept.
func saturate(_ s: inout Stereo, amount: Float) {
  guard amount > 0.01 else { return }
  let drive = 1 + amount * 4
  let wet = min(1, amount * 1.2)
  let scale = (1 + 0.5 * amount) / drive
  for i in 0..<s.count {
    s.l[i] = s.l[i] * (1 - wet) + tanhf(s.l[i] * drive) * scale * wet
    s.r[i] = s.r[i] * (1 - wet) + tanhf(s.r[i] * drive) * scale * wet
  }
}

/// Stereo width: 0 mono, 1 as it is, up to 1.5 wider.
func widen(_ s: inout Stereo, _ width: Float) {
  for i in 0..<s.count {
    let m = (s.l[i] + s.r[i]) * 0.5
    let d = (s.l[i] - s.r[i]) * 0.5 * width
    s.l[i] = m + d
    s.r[i] = m - d
  }
}

// MARK: - Loudness

/// Integrated loudness (ITU-R BS.1770 at 48 kHz, gated), LUFS; -70 for silence.
func loudness(_ s: Stereo) -> Float {
  var l = s.l, r = s.r
  let k1 = Biquad(b0: 1.53512485958697, b1: -2.69169618940638, b2: 1.19839281085285, a1: -1.69065929318241, a2: 0.73248077421585)
  let k2 = Biquad(b0: 1, b1: -2, b2: 1, a1: -1.99004745483398, a2: 0.99007225036621)
  for f in [k1, k2] {
    var a = f, b = f
    a.run(&l)
    b.run(&r)
  }
  let block = Int(0.4 * soundRate), step = Int(0.1 * soundRate)
  var blocks: [Float] = []
  var i = 0
  while i + block <= l.count {
    var ml: Float = 0, mr: Float = 0
    l.withUnsafeBufferPointer { vDSP_measqv($0.baseAddress! + i, 1, &ml, vDSP_Length(block)) }
    r.withUnsafeBufferPointer { vDSP_measqv($0.baseAddress! + i, 1, &mr, vDSP_Length(block)) }
    blocks.append(ml + mr)
    i += step
  }
  func lufs(_ ms: Float) -> Float { -0.691 + 10 * log10f(max(ms, 1e-12)) }
  let gated = blocks.filter { lufs($0) > -70 }
  guard !gated.isEmpty else { return -70 }
  let relative = lufs(gated.reduce(0, +) / Float(gated.count)) - 10
  let kept = gated.filter { lufs($0) > relative }
  guard !kept.isEmpty else { return -70 }
  return lufs(kept.reduce(0, +) / Float(kept.count))
}

// MARK: - Files

/// Every audio track of `url` (any file AVFoundation reads: WAV, MP3, AAC, a movie) as float
/// channels at 48 kHz.
func decodeAudio(_ url: URL, channels: Int = 2) async throws -> [[Float]] {
  let asset = AVURLAsset(url: url)
  let tracks = try await asset.loadTracks(withMediaType: .audio)
  guard !tracks.isEmpty else { throw HelperError("\(url.lastPathComponent) has no audio") }
  let reader = try AVAssetReader(asset: asset)
  let output = AVAssetReaderAudioMixOutput(audioTracks: tracks, audioSettings: [
    AVFormatIDKey: kAudioFormatLinearPCM,
    AVSampleRateKey: soundRate,
    AVNumberOfChannelsKey: channels,
    AVLinearPCMBitDepthKey: 32,
    AVLinearPCMIsFloatKey: true,
    AVLinearPCMIsBigEndianKey: false,
    AVLinearPCMIsNonInterleaved: false,
  ])
  reader.add(output)
  guard reader.startReading() else { throw HelperError(reader.error?.localizedDescription ?? "Could not read \(url.lastPathComponent)") }
  var out = [[Float]](repeating: [], count: channels)
  var first = true
  while let buffer = output.copyNextSampleBuffer() {
    if first {
      first = false
      let start = CMSampleBufferGetPresentationTimeStamp(buffer).seconds
      if start.isFinite, start > 0 {
        for c in 0..<channels { out[c].append(contentsOf: [Float](repeating: 0, count: Int(start * soundRate))) }
      }
    }
    guard let block = CMSampleBufferGetDataBuffer(buffer) else { continue }
    let length = CMBlockBufferGetDataLength(block)
    let frames = length / (4 * channels)
    var chunk = [Float](repeating: 0, count: frames * channels)
    chunk.withUnsafeMutableBytes { _ = CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: frames * channels * 4, destination: $0.baseAddress!) }
    for c in 0..<channels {
      out[c].reserveCapacity(out[c].count + frames)
      for f in 0..<frames { out[c].append(chunk[f * channels + c]) }
    }
  }
  if reader.status == .failed { throw HelperError(reader.error?.localizedDescription ?? "Could not read \(url.lastPathComponent)") }
  return out
}

/// A 16-bit stereo WAV at 48 kHz: `before` samples of silence, `s`, then silence to `total`.
func writeWav(_ s: Stereo, to url: URL, before: Int, total: Int) throws {
  let frames = max(total, before + s.count)
  var header = Data()
  func u32(_ v: UInt32) { withUnsafeBytes(of: v.littleEndian) { header.append(contentsOf: $0) } }
  func u16(_ v: UInt16) { withUnsafeBytes(of: v.littleEndian) { header.append(contentsOf: $0) } }
  let bytes = UInt32(frames * 4)
  header.append(contentsOf: Array("RIFF".utf8)); u32(36 + bytes)
  header.append(contentsOf: Array("WAVE".utf8))
  header.append(contentsOf: Array("fmt ".utf8)); u32(16); u16(1); u16(2); u32(UInt32(soundRate)); u32(UInt32(soundRate) * 4); u16(4); u16(16)
  header.append(contentsOf: Array("data".utf8)); u32(bytes)
  FileManager.default.createFile(atPath: url.path, contents: nil)
  guard let handle = try? FileHandle(forWritingTo: url) else { throw HelperError("Could not write \(url.path)") }
  defer { try? handle.close() }
  try handle.write(contentsOf: header)
  let chunk = Int(soundRate)
  var noise = Noise(0x1234_5678)
  var at = 0
  while at < frames {
    let n = min(chunk, frames - at)
    var data = [Int16](repeating: 0, count: n * 2)
    for f in 0..<n {
      let i = at + f - before
      guard i >= 0, i < s.count else { continue }
      // Triangular dither below the last bit.
      let d = (noise.next() + noise.next()) * 0.5 / 32_768
      data[f * 2] = Int16(max(-32_768, min(32_767, ((s.l[i] + d) * 32_767).rounded())))
      data[f * 2 + 1] = Int16(max(-32_768, min(32_767, ((s.r[i] + d) * 32_767).rounded())))
    }
    try handle.write(contentsOf: data.withUnsafeBytes { Data($0) })
    at += n
  }
}

// MARK: - Spectra

/// A short-time Fourier transform: magnitudes and phases per frame, and back.
struct STFT {
  let size: Int
  let hop: Int
  let window: [Float]
  private let setup: vDSP.FFT<DSPSplitComplex>

  init(size: Int, hop: Int) {
    self.size = size
    self.hop = hop
    window = vDSP.window(ofType: Float.self, usingSequence: .hanningDenormalized, count: size, isHalfWindow: false)
    setup = vDSP.FFT(log2n: vDSP_Length(log2(Double(size))), radix: .radix2, ofType: DSPSplitComplex.self)!
  }

  var bins: Int { size / 2 }

  /// Each frame's real and imaginary parts (bins 0..<size/2; the Nyquist bin dropped).
  func forward(_ x: [Float]) -> (re: [[Float]], im: [[Float]]) {
    let frames = max(1, (x.count - size) / hop + 1)
    var re = [[Float]](), im = [[Float]]()
    re.reserveCapacity(frames)
    im.reserveCapacity(frames)
    var frame = [Float](repeating: 0, count: size)
    var real = [Float](repeating: 0, count: size / 2)
    var imag = [Float](repeating: 0, count: size / 2)
    for f in 0..<frames {
      let start = f * hop
      for i in 0..<size {
        let j = start + i
        frame[i] = j < x.count ? x[j] * window[i] : 0
      }
      real.withUnsafeMutableBufferPointer { rp in
        imag.withUnsafeMutableBufferPointer { ip in
          var split = DSPSplitComplex(realp: rp.baseAddress!, imagp: ip.baseAddress!)
          frame.withUnsafeBytes { raw in
            vDSP_ctoz(raw.bindMemory(to: DSPComplex.self).baseAddress!, 2, &split, 1, vDSP_Length(size / 2))
          }
          setup.forward(input: split, output: &split)
        }
      }
      // vDSP packs the Nyquist bin into imag[0]; drop it.
      var r = real, i = imag
      i[0] = 0
      vDSP.multiply(0.5, r, result: &r)
      vDSP.multiply(0.5, i, result: &i)
      re.append(r)
      im.append(i)
    }
    return (re, im)
  }

  /// Overlap-added frames back into `count` samples.
  func inverse(re: [[Float]], im: [[Float]], count: Int) -> [Float] {
    var out = [Float](repeating: 0, count: count + size)
    var norm = [Float](repeating: 0, count: count + size)
    var frame = [Float](repeating: 0, count: size)
    for f in 0..<re.count {
      var real = re[f], imag = im[f]
      real.withUnsafeMutableBufferPointer { rp in
        imag.withUnsafeMutableBufferPointer { ip in
          var split = DSPSplitComplex(realp: rp.baseAddress!, imagp: ip.baseAddress!)
          setup.inverse(input: split, output: &split)
          frame.withUnsafeMutableBytes { raw in
            vDSP_ztoc(&split, 1, raw.bindMemory(to: DSPComplex.self).baseAddress!, 2, vDSP_Length(size / 2))
          }
        }
      }
      let start = f * hop
      let scale = 1 / Float(size)
      for i in 0..<size where start + i < out.count {
        out[start + i] += frame[i] * scale * window[i]
        norm[start + i] += window[i] * window[i]
      }
    }
    for i in 0..<count { out[i] = norm[i] > 1e-3 ? out[i] / norm[i] : 0 }
    return Array(out.prefix(count))
  }
}
