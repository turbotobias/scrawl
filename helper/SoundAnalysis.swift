import Accelerate
import Foundation

// What a song is like, for Studio's sound (src/studio/music.rs):
//   scrawl-helper analyze-song FILE                 tempo, beat, key, chords per bar, the progression
//                                                   it comes back to, groove (kick, snare, hat and bass
//                                                   per 16th), swing, energy per bar, tone, as JSON
//   scrawl-helper split-audio FILE --out-dir DIR    drums, harmonic, bass, center and sides WAVs
// Only the song's shape is read, never its melody: the music Scrawl writes from it is new.
// The same reading checks Scrawl's own renders against a reference (Sound.swift, `--analyze`),
// and `pitchTrack` follows a voice's pitch for auto-tune.

enum SongAnalysis {
  static func run(_ url: URL) async throws -> [String: Any] {
    let channels = try await decodeAudio(url, channels: 1)
    guard let x = channels.first, x.count > Int(soundRate * 2) else { throw HelperError("Too short to read a beat") }
    // Six minutes is plenty to know a song.
    return analyze(Array(x.prefix(Int(soundRate * 360))), sampleRate: soundRate)
  }

  /// Halves the rate (low-passed first).
  static func decimate(_ x: [Float], by factor: Int, cutoff: Double, sampleRate: Double) -> [Float] {
    var y = x
    var a = Biquad.lowpass(cutoff, sr: sampleRate), b = Biquad.lowpass(cutoff, sr: sampleRate)
    a.run(&y)
    b.run(&y)
    return stride(from: 0, to: y.count, by: factor).map { y[$0] }
  }

  static let majorProfile: [Float] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88]
  static let minorProfile: [Float] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17]

  static func correlate(_ a: [Float], _ b: [Float]) -> Float {
    let n = Float(a.count)
    let ma = a.reduce(0, +) / n, mb = b.reduce(0, +) / n
    var num: Float = 0, da: Float = 0, db: Float = 0
    for i in 0..<a.count {
      num += (a[i] - ma) * (b[i] - mb)
      da += (a[i] - ma) * (a[i] - ma)
      db += (b[i] - mb) * (b[i] - mb)
    }
    return num / max(sqrtf(da * db), 1e-9)
  }

  static func analyze(_ input: [Float], sampleRate: Double) -> [String: Any] {
    let loud = loudness(Stereo(l: input, r: input)) - 3
    let sr = sampleRate / 2
    let x = decimate(input, by: 2, cutoff: 10_000, sampleRate: sampleRate)
    let stft = STFT(size: 2_048, hop: 512)
    let (re, im) = stft.forward(x)
    let frames = re.count, bins = stft.bins
    let fps = sr / Double(stft.hop)
    let binHz = sr / Double(stft.size)
    guard frames > 32 else { return ["tempo": 0] }
    var mag = [[Float]](repeating: [], count: frames)
    for f in 0..<frames {
      var m = [Float](repeating: 0, count: bins)
      for b in 0..<bins { m[b] = sqrtf(re[f][b] * re[f][b] + im[f][b] * im[f][b]) }
      mag[f] = m
    }
    func band(_ lo: Double, _ hi: Double) -> Range<Int> { max(1, Int(lo / binHz))..<min(bins, Int(hi / binHz) + 1) }

    // Onsets: how much louder each band got, frame to frame.
    func flux(_ ranges: [Range<Int>]) -> [Float] {
      var out = [Float](repeating: 0, count: frames)
      var previous = [Float](repeating: 0, count: bins)
      for f in 0..<frames {
        var sum: Float = 0
        for r in ranges {
          for b in r {
            let v = logf(1 + 100 * mag[f][b])
            sum += max(0, v - previous[b])
          }
        }
        for r in ranges { for b in r { previous[b] = logf(1 + 100 * mag[f][b]) } }
        out[f] = sum
      }
      // Minus its own running mean, so only the rises count.
      let w = Int(fps * 0.5)
      var mean = [Float](repeating: 0, count: frames)
      var acc: Float = 0
      for f in 0..<frames {
        acc += out[f]
        if f >= w { acc -= out[f - w] }
        mean[f] = acc / Float(min(f + 1, w))
      }
      return zip(out, mean).map { max(0, $0 - $1) }
    }
    let onset = flux([band(30, 11_000)])
    let kick = flux([band(35, 120)])
    let snare = flux([band(150, 300), band(1_500, 5_000)])
    let hat = flux([band(6_000, 11_000)])
    let bassBand = flux([band(100, 300)])

    // Tempo: the autocorrelation of the onsets, favouring 80–160 BPM.
    let minLag = Int(fps * 60 / 200), maxLag = Int(fps * 60 / 55)
    var ac = [Float](repeating: 0, count: maxLag * 2 + 2)
    for lag in 0..<ac.count {
      var s: Float = 0
      onset.withUnsafeBufferPointer { p in
        if frames > lag { vDSP_dotpr(p.baseAddress!, 1, p.baseAddress! + lag, 1, &s, vDSP_Length(frames - lag)) }
      }
      ac[lag] = s
    }
    var bestLag = minLag, bestScore: Float = -1
    var scores: [Float] = []
    for lag in minLag...maxLag {
      let bpm = 60 * fps / Double(lag)
      let prior = Float(exp(-0.5 * pow(log2(bpm / 115) / 0.9, 2)))
      let score = (ac[lag] + 0.5 * ac[min(ac.count - 1, lag * 2)] + 0.25 * ac[lag / 2]) * prior
      scores.append(score)
      if score > bestScore { bestScore = score; bestLag = lag }
    }
    // Parabolic refinement between lags.
    var lag = Double(bestLag)
    if bestLag > minLag, bestLag < maxLag {
      let a = ac[bestLag - 1], b = ac[bestLag], c = ac[bestLag + 1]
      let d = a - 2 * b + c
      if abs(d) > 1e-9 { lag += Double(0.5 * (a - c) / d) }
    }
    let tempo = 60 * fps / lag
    let meanScore = scores.reduce(0, +) / Float(max(1, scores.count))
    let confidence = min(1, (bestScore / max(meanScore, 1e-9) - 1) / 3)
    func at(_ env: [Float], _ t: Double) -> Float {
      let i = Int(t.rounded())
      guard i >= 0, i < env.count else { return 0 }
      return max(env[i], i > 0 ? env[i - 1] * 0.5 : 0, i + 1 < env.count ? env[i + 1] * 0.5 : 0)
    }

    // The beat's phase, then which beat starts the bar (the one with the most kick).
    var phase = 0.0, phaseScore: Float = -1
    for p in stride(from: 0.0, to: lag, by: 0.5) {
      var s: Float = 0
      var t = p
      while t < Double(frames) {
        s += at(onset, t)
        t += lag
      }
      if s > phaseScore { phaseScore = s; phase = p }
    }
    var downbeat = 0, downScore: Float = -1
    for b in 0..<4 {
      var s: Float = 0
      var t = phase + Double(b) * lag
      while t < Double(frames) {
        s += at(kick, t) + 0.3 * at(onset, t)
        t += 4 * lag
      }
      if s > downScore { downScore = s; downbeat = b }
    }
    let first = phase + Double(downbeat) * lag
    let barFrames = 4 * lag
    let bars = max(0, Int((Double(frames) - first) / barFrames))

    // Groove: each band at each 16th of the bar, averaged over the bars.
    func groove(_ env: [Float]) -> [Float] {
      var out = [Float](repeating: 0, count: 16)
      guard bars > 0 else { return out }
      for bar in 0..<bars {
        for s in 0..<16 { out[s] += at(env, first + Double(bar) * barFrames + Double(s) * lag / 4) }
      }
      let top = out.max() ?? 0
      return top > 0 ? out.map { $0 / top } : out
    }

    // Swing: how late the off-sixteenths land (0 on time .. 1 a triplet late).
    var swing: Float = 0
    if bars > 0 {
      var bestDelay = 0.0, bestSum: Float = -1
      let env = zip(hat, onset).map { $0 + 0.5 * $1 }
      for k in 0...8 {
        let delay = Double(k) / 8 / 3
        var s: Float = 0
        var beat = first
        while beat < Double(frames) - lag {
          s += at(env, beat + (0.25 + delay * 0.25) * lag) + at(env, beat + (0.75 + delay * 0.25) * lag)
          beat += lag
        }
        if s > bestSum * 1.03 { bestSum = s; bestDelay = delay }
      }
      swing = Float(bestDelay * 3)
    }

    // Chroma: the strength of each pitch class per frame, and of the bass's.
    var pitchClass = [Int](repeating: -1, count: bins)
    for b in 1..<bins {
      let f = Double(b) * binHz
      if f >= 55, f <= 5_000 { pitchClass[b] = ((Int((12 * log2(f / 440) + 69).rounded()) % 12) + 12) % 12 }
    }
    let bassTop = Int(250 / binHz)
    var barChroma = [[Float]](repeating: [Float](repeating: 0, count: 12), count: max(bars, 1))
    var barBass = barChroma
    var total = [Float](repeating: 0, count: 12)
    var barEnergy = [Float](repeating: 0, count: max(bars, 1))
    var centroidSum: Double = 0, centroidWeight: Double = 0
    for f in 0..<frames {
      var c = [Float](repeating: 0, count: 12)
      var bass = [Float](repeating: 0, count: 12)
      var energy: Float = 0
      var weighted: Double = 0
      for b in 1..<bins {
        let m = mag[f][b]
        energy += m * m
        weighted += Double(m) * Double(b) * binHz
        let pc = pitchClass[b]
        guard pc >= 0 else { continue }
        c[pc] += sqrtf(m)
        if b <= bassTop { bass[pc] += sqrtf(m) }
      }
      let sum = mag[f].reduce(0, +)
      if sum > 1e-6 {
        centroidSum += weighted
        centroidWeight += Double(sum)
      }
      for k in 0..<12 { total[k] += c[k] }
      let bar = Int((Double(f) - first) / barFrames)
      if bar >= 0, bar < bars {
        for k in 0..<12 {
          barChroma[bar][k] += c[k]
          barBass[bar][k] += bass[k]
        }
        barEnergy[bar] += energy
      }
    }

    // Key: the Krumhansl profile that fits the whole song best.
    var key = 0, minor = false, keyScore: Float = -2, second: Float = -2
    for root in 0..<12 {
      for (isMinor, profile) in [(false, majorProfile), (true, minorProfile)] {
        let rotated = (0..<12).map { profile[(($0 - root) % 12 + 12) % 12] }
        let r = correlate(total, rotated)
        if r > keyScore {
          second = keyScore
          keyScore = r
          key = root
          minor = isMinor
        } else if r > second {
          second = r
        }
      }
    }
    let scale = minor ? [0, 2, 3, 5, 7, 8, 10] : [0, 2, 4, 5, 7, 9, 11]
    let diatonic = Set(scale.map { ($0 + key) % 12 })

    // A chord per bar: the triad that fits its pitch classes (and its bass) best.
    var chords: [[String: Any]] = []
    var chordIds: [Int] = []
    for bar in 0..<bars {
      let c = barChroma[bar]
      let norm = sqrtf(c.reduce(0) { $0 + $1 * $1 })
      let bassTotal = max(barBass[bar].reduce(0, +), 1e-9)
      var best = 0, bestFit: Float = -9
      for root in 0..<12 {
        for (q, third) in [(0, 4), (1, 3)] {
          let tones = [root, (root + third) % 12, (root + 7) % 12]
          var fit: Float = 0
          for t in tones { fit += c[t] }
          fit = fit / max(norm * sqrtf(3), 1e-9)
          fit += 0.25 * barBass[bar][root] / bassTotal
          if diatonic.contains(root), diatonic.contains(tones[1]) { fit += 0.08 }
          if fit > bestFit { bestFit = fit; best = root * 2 + q }
        }
      }
      chordIds.append(best)
      chords.append(["root": best / 2, "minor": best % 2 == 1])
    }

    // The loop the song comes back to: the length (2, 4 or 8 bars) whose bars repeat most.
    var progression: [[String: Any]] = []
    if bars >= 4 {
      var bestLen = 4, bestMatch: Float = -1
      for len in [4, 8, 2] where bars > len {
        var same = 0
        for i in 0..<(bars - len) where chordIds[i] == chordIds[i + len] { same += 1 }
        let match = Float(same) / Float(bars - len) + (len == 4 ? 0.05 : 0)
        if match > bestMatch { bestMatch = match; bestLen = len }
      }
      var loop: [Int] = []
      for p in 0..<bestLen {
        var counts: [Int: Int] = [:]
        for i in stride(from: p, to: bars, by: bestLen) { counts[chordIds[i], default: 0] += 1 }
        loop.append(counts.max { $0.value < $1.value }?.key ?? 0)
      }
      // Start on the home chord when the loop has it.
      if let home = loop.firstIndex(where: { $0 / 2 == key }) {
        loop = Array(loop[home...] + loop[..<home])
      }
      progression = loop.map { ["root": $0 / 2, "minor": $0 % 2 == 1] }
    }

    let topEnergy = barEnergy.max() ?? 0
    let energy = bars > 0 && topEnergy > 0 ? barEnergy.prefix(bars).map { sqrtf($0 / topEnergy) } : []
    var onsets = 0
    let threshold = (onset.max() ?? 0) * 0.25
    for f in 1..<(frames - 1) where onset[f] > threshold && onset[f] >= onset[f - 1] && onset[f] >= onset[f + 1] { onsets += 1 }
    let beats = Double(frames) / lag

    return [
      "durationMs": Double(input.count) / sampleRate * 1000,
      "tempo": tempo,
      "tempoConfidence": Double(confidence),
      "firstBeatMs": first / fps * 1000,
      "key": key,
      "minor": minor,
      "keyConfidence": Double(keyScore - second),
      "chords": chords,
      "progression": progression,
      "kick": groove(kick),
      "snare": groove(snare),
      "hat": groove(hat),
      "bass": groove(bassBand),
      "swing": Double(swing),
      "energy": energy,
      "brightness": centroidWeight > 0 ? centroidSum / centroidWeight : 0,
      "loudness": Double(loud),
      "density": beats > 0 ? Double(onsets) / beats : 0,
    ]
  }

  /// The pitch of a voice every `hopMs` (YIN), as a MIDI note, or none where it isn't voiced.
  static func pitchTrack(_ input: [Float], sampleRate: Double, hopMs: Double) -> [Float?] {
    let factor = 3
    let sr = sampleRate / Double(factor)
    let x = decimate(input, by: factor, cutoff: 6_000, sampleRate: sampleRate)
    let hop = Int(sr * hopMs / 1000)
    let window = 512
    let minTau = Int(sr / 600), maxTau = Int(sr / 65)
    var out: [Float?] = []
    guard x.count > window + maxTau else { return Array(repeating: nil, count: input.count / (hop * factor) + 1) }
    var d = [Float](repeating: 0, count: maxTau + 1)
    var start = 0
    let frames = input.count / (hop * factor) + 1
    x.withUnsafeBufferPointer { p in
      for _ in 0..<frames {
        guard start + window + maxTau < x.count else {
          out.append(nil)
          start += hop
          continue
        }
        var energy: Float = 0
        vDSP_svesq(p.baseAddress! + start, 1, &energy, vDSP_Length(window))
        if energy / Float(window) < 1e-5 {
          out.append(nil)
          start += hop
          continue
        }
        // d(τ) = Σ x² + Σ x(τ)² − 2 Σ x·x(τ)
        var shifted: Float = energy
        d[0] = 0
        for tau in 1...maxTau {
          let a = p[start + tau - 1], b = p[start + window + tau - 1]
          shifted += b * b - a * a
          var r: Float = 0
          vDSP_dotpr(p.baseAddress! + start, 1, p.baseAddress! + start + tau, 1, &r, vDSP_Length(window))
          d[tau] = energy + shifted - 2 * r
        }
        // Cumulative-mean-normalized, then the first dip under the threshold.
        var running: Float = 0
        var found: Int?
        var cmnd = [Float](repeating: 1, count: maxTau + 1)
        for tau in 1...maxTau {
          running += d[tau]
          cmnd[tau] = d[tau] * Float(tau) / max(running, 1e-9)
        }
        var tau = minTau
        while tau < maxTau {
          if cmnd[tau] < 0.15 {
            while tau + 1 < maxTau, cmnd[tau + 1] < cmnd[tau] { tau += 1 }
            found = tau
            break
          }
          tau += 1
        }
        if let t = found, t > 1, t < maxTau {
          let a = cmnd[t - 1], b = cmnd[t], c = cmnd[t + 1]
          let den = a - 2 * b + c
          let refined = Float(t) + (abs(den) > 1e-9 ? 0.5 * (a - c) / den : 0)
          let hz = Float(sr) / refined
          out.append(69 + 12 * log2f(hz / 440))
        } else {
          out.append(nil)
        }
        start += hop
      }
    }
    return out
  }

  // MARK: Splitting

  /// The song as five WAVs: drums (percussive), harmonic, bass (harmonic under 200 Hz), center
  /// (what's the same in both ears: mostly the voice) and sides.
  static func split(_ url: URL, outDir: URL) async throws -> [String: Any] {
    let channels = try await decodeAudio(url, channels: 2)
    let n = min(channels[0].count, Int(soundRate * 360))
    guard n > Int(soundRate) else { throw HelperError("Too short to split") }
    let left = Array(channels[0].prefix(n)), right = Array(channels[1].prefix(n))
    let stft = STFT(size: 4_096, hop: 1_024)
    let (lre, lim) = stft.forward(left)
    let (rre, rim) = stft.forward(right)
    let frames = lre.count, bins = stft.bins
    let binHz = soundRate / Double(stft.size)
    var mag = [[Float]](repeating: [Float](repeating: 0, count: bins), count: frames)
    for f in 0..<frames {
      for b in 0..<bins {
        mag[f][b] = 0.5 * (sqrtf(lre[f][b] * lre[f][b] + lim[f][b] * lim[f][b]) + sqrtf(rre[f][b] * rre[f][b] + rim[f][b] * rim[f][b]))
      }
    }
    func median(_ v: inout [Float]) -> Float {
      v.sort()
      return v[v.count / 2]
    }
    let span = 8
    var harmonicMask = [[Float]](repeating: [Float](repeating: 0, count: bins), count: frames)
    var window = [Float](repeating: 0, count: span * 2 + 1)
    for f in 0..<frames {
      for b in 0..<bins {
        for k in 0..<window.count { window[k] = mag[min(frames - 1, max(0, f + k - span))][b] }
        let h = median(&window)
        for k in 0..<window.count { window[k] = mag[f][min(bins - 1, max(0, b + k - span))] }
        let p = median(&window)
        harmonicMask[f][b] = h * h / max(h * h + p * p, 1e-12)
      }
    }
    func render(_ gain: (Int, Int) -> (Float, Float)) -> Stereo {
      var a = (lre, lim), c = (rre, rim)
      for f in 0..<frames {
        for b in 0..<bins {
          let (gl, gr) = gain(f, b)
          a.0[f][b] *= gl; a.1[f][b] *= gl
          c.0[f][b] *= gr; c.1[f][b] *= gr
        }
      }
      return Stereo(l: stft.inverse(re: a.0, im: a.1, count: n), r: stft.inverse(re: c.0, im: c.1, count: n))
    }
    let bassTop = 200 / binHz
    let outputs: [(String, (Int, Int) -> (Float, Float))] = [
      ("drums", { f, b in let g = 1 - harmonicMask[f][b]; return (g, g) }),
      ("harmonic", { f, b in let g = harmonicMask[f][b]; return (g, g) }),
      ("bass", { f, b in
        let taper = Float(max(0, min(1, (bassTop * 1.25 - Double(b)) / (bassTop * 0.5))))
        let g = harmonicMask[f][b] * taper
        return (g, g)
      }),
      ("center", { f, b in
        let l2 = lre[f][b] * lre[f][b] + lim[f][b] * lim[f][b]
        let r2 = rre[f][b] * rre[f][b] + rim[f][b] * rim[f][b]
        let cross = lre[f][b] * rre[f][b] + lim[f][b] * rim[f][b]
        let same = max(0, 2 * cross / max(l2 + r2, 1e-12))
        let g = same * same
        return (g, g)
      }),
      ("sides", { f, b in
        let l2 = lre[f][b] * lre[f][b] + lim[f][b] * lim[f][b]
        let r2 = rre[f][b] * rre[f][b] + rim[f][b] * rim[f][b]
        let cross = lre[f][b] * rre[f][b] + lim[f][b] * rim[f][b]
        let same = max(0, 2 * cross / max(l2 + r2, 1e-12))
        let g = 1 - same * same
        return (g, g)
      }),
    ]
    try FileManager.default.createDirectory(at: outDir, withIntermediateDirectories: true)
    let stem = url.deletingPathExtension().lastPathComponent
    var files: [String] = []
    for (name, gain) in outputs {
      let part = render(gain)
      let file = outDir.appending(path: "\(stem) \(name).wav")
      try writeWav(part, to: file, before: 0, total: part.count)
      files.append(file.path)
    }
    return ["files": files]
  }
}
