import Accelerate
@preconcurrency import AVFoundation
import CoreML
import Foundation

/// `parakeet FILE --model DIR [--vocabulary FILE]`: transcribes a recording with an NVIDIA
/// Parakeet model converted to Core ML the way FluidAudio lays them out (what VoiceInk downloads
/// into ~/Library/Application Support/FluidAudio/Models). Two layouts are understood:
///
/// - RNN-T (`parakeet-unified-en-0.6b`): `*encoder*.mlmodelc` (not a streaming one),
///   `*decoder*`, `*joint*` and `vocab.json`, with no preprocessor, so the mel spectrogram is
///   computed here exactly as NeMo's `AudioToMelSpectrogramPreprocessor` does.
/// - TDT (`parakeet-tdt-0.6b-v2/v3` and `parakeet-ultra`): `Preprocessor`, `Encoder`, `Decoder`,
///   `JointDecision*` and a `*vocab*.json`; the joint also says how many frames to skip.
///
/// The encoder takes 15 s at a time, so longer audio is cut at the quietest moment in each
/// window's last third. Each window starts the decoder afresh: carrying its state across a cut
/// mid-sentence made both models drop the next window's first words. Decoding is greedy. Words
/// get the time of their tokens' encoder frames (80 ms each), segments break at pauses of 800 ms
/// and at sentence ends past 4 s. Each `--vocabulary` line (a name the user approved) is boosted
/// while decoding: when one of its tokens is among the joint's 64 best guesses close behind the
/// winner, it wins, so a name the model nearly heard comes out spelled the user's way.
/// Output is `transcribe`'s JSON (`engine`, `locale`, `text`, `segments`, `words`) plus `timing`.
enum Parakeet {
  static func transcribe(_ url: URL, model dir: URL, vocabulary: [String]) throws -> [String: Any] {
    let clock = ContinuousClock()
    let began = clock.now
    let model = try ParakeetModel(dir)
    let loaded = clock.now
    let samples = try readMono16k(url)
    let booster = Booster(terms: vocabulary, pieces: model.pieces)
    var words: [ParakeetWord] = []
    for range in cuts(samples, most: model.maxSamples) where range.count >= 1_600 {
      let tokens = try model.decode(samples[range], booster: booster)
      words += model.words(tokens, offsetMs: range.lowerBound / 16)
    }
    let finished = clock.now
    func ms(_ duration: Duration) -> Int { Int(duration.components.seconds * 1000 + duration.components.attoseconds / 1_000_000_000_000_000) }
    let segments = ParakeetWord.segments(words)
    return [
      "engine": model.title,
      "locale": model.locale,
      "text": segments.map(\.text).joined(separator: " "),
      "segments": segments.map { ["t0": $0.t0, "t1": $0.t1, "text": $0.text] },
      "words": words.map { ["t0": $0.t0, "t1": $0.t1, "text": $0.text] },
      "timing": ["load_ms": ms(loaded - began), "decode_ms": ms(finished - loaded), "audio_ms": samples.count / 16],
    ]
  }

  /// Loads the model and runs a second of silence through it, so the first recording doesn't
  /// wait while Core ML compiles the encoder for the Neural Engine (tens of seconds, once).
  static func warm(model dir: URL) throws -> [String: Any] {
    let clock = ContinuousClock()
    let began = clock.now
    let model = try ParakeetModel(dir)
    _ = try model.decode(ArraySlice([Float](repeating: 0, count: 16_000)), booster: Booster(terms: [], pieces: []))
    let took = clock.now - began
    return ["engine": model.title, "warm_ms": Int(took.components.seconds * 1000 + took.components.attoseconds / 1_000_000_000_000_000)]
  }

  /// Ranges of at most `most` samples, each cut at the quietest 100 ms in its last third.
  static func cuts(_ samples: [Float], most: Int) -> [Range<Int>] {
    var ranges: [Range<Int>] = []
    var start = 0
    let block = 160
    while samples.count - start > most {
      let low = start + most * 2 / 3
      let high = start + most - 800
      var best = high
      var quietest = Float.infinity
      samples.withUnsafeBufferPointer { buffer in
        var at = low
        while at + 800 <= high {
          var energy: Float = 0
          vDSP_svesq(buffer.baseAddress! + at - 800, 1, &energy, 1_600)
          if energy < quietest {
            quietest = energy
            best = at
          }
          at += block
        }
      }
      ranges.append(start..<best)
      start = best
    }
    if start < samples.count { ranges.append(start..<samples.count) }
    return ranges
  }

  /// The file's audio as 16 kHz mono floats.
  static func readMono16k(_ url: URL) throws -> [Float] {
    let file = try AVAudioFile(forReading: url, commonFormat: .pcmFormatFloat32, interleaved: false)
    let source = file.processingFormat
    guard let buffer = AVAudioPCMBuffer(pcmFormat: source, frameCapacity: AVAudioFrameCount(file.length)) else {
      throw HelperError("couldn't allocate an audio buffer")
    }
    try file.read(into: buffer)
    if source.sampleRate == 16_000 && source.channelCount == 1 {
      return Array(UnsafeBufferPointer(start: buffer.floatChannelData![0], count: Int(buffer.frameLength)))
    }
    let target = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false)!
    guard let converter = AVAudioConverter(from: source, to: target),
      let out = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: AVAudioFrameCount(Double(buffer.frameLength) * 16_000 / source.sampleRate) + 1_024)
    else { throw HelperError("can't convert \(source) to 16 kHz mono") }
    var given = false
    var error: NSError?
    converter.convert(to: out, error: &error) { _, status in
      if given {
        status.pointee = .endOfStream
        return nil
      }
      given = true
      status.pointee = .haveData
      return buffer
    }
    if let error { throw error }
    return Array(UnsafeBufferPointer(start: out.floatChannelData![0], count: Int(out.frameLength)))
  }
}

struct ParakeetWord {
  var t0: Int
  var t1: Int
  var text: String

  /// Lines of speech: a new one after a pause of 800 ms, or after a sentence's end once a line
  /// runs past 4 s.
  static func segments(_ words: [ParakeetWord]) -> [ParakeetWord] {
    var segments: [ParakeetWord] = []
    var current: [ParakeetWord] = []
    func close() {
      guard let first = current.first, let last = current.last else { return }
      segments.append(ParakeetWord(t0: first.t0, t1: last.t1, text: current.map(\.text).joined(separator: " ")))
      current = []
    }
    for word in words {
      if let last = current.last, let first = current.first {
        let ended = last.text.last.map { ".?!".contains($0) } ?? false
        if word.t0 - last.t1 >= 800 || (ended && last.t1 - first.t0 >= 4_000) { close() }
      }
      current.append(word)
    }
    close()
    return segments
  }
}

/// A token the decoder emitted, at an encoder frame of its window.
struct ParakeetToken {
  let id: Int
  let frame: Int
}

/// What the prediction network remembers: its LSTM state and its output for the last token.
struct ParakeetState {
  var output: MLMultiArray
  var h: MLMultiArray
  var c: MLMultiArray
}

final class ParakeetModel {
  static let frameMs = 80
  static let maxSymbolsPerFrame = 10

  let title: String
  let locale: String
  let pieces: [String]
  let blank: Int
  private let preprocessor: MLModel?
  private let mel: MelSpectrogram?
  private let encoder: MLModel
  private let decoder: MLModel
  private let joint: MLModel
  private let tdt: Bool
  private let melBins: Int
  private let melFrames: Int
  let maxSamples: Int
  private let stateShape: [NSNumber]

  init(_ dir: URL) throws {
    let files = (try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []
    let compiled = files.filter { $0.hasSuffix(".mlmodelc") }.sorted()
    func find(_ test: (String) -> Bool) -> URL? {
      compiled.first { test($0.lowercased()) }.map { dir.appending(path: $0) }
    }
    // The offline encoder; a full-precision one before an int8 one when both are there.
    let encoders = compiled.filter { $0.lowercased().contains("encoder") && !$0.lowercased().contains("streaming") }
    guard let encoderName = encoders.first(where: { !$0.lowercased().contains("int8") }) ?? encoders.first,
      let decoderURL = find({ $0.contains("decoder") && !$0.contains("joint") }),
      let jointURL = find({ $0.contains("joint") })
    else { throw HelperError("\(dir.lastPathComponent) isn't a Parakeet model Scrawl can run (no encoder, decoder and joint)") }
    let vocabNames = ["vocab.json", "parakeet_v3_vocab.json", "parakeet_vocab.json"] + files.filter { $0.contains("vocab") && $0.hasSuffix(".json") }.sorted()
    guard let vocabName = vocabNames.first(where: files.contains),
      let vocab = try JSONSerialization.jsonObject(with: Data(contentsOf: dir.appending(path: vocabName))) as? [String: String]
    else { throw HelperError("\(dir.lastPathComponent) has no vocabulary") }
    var pieces = [String](repeating: "", count: (vocab.keys.compactMap(Int.init).max() ?? -1) + 1)
    for (id, piece) in vocab { if let id = Int(id) { pieces[id] = piece } }
    self.pieces = pieces
    let config = (try? JSONSerialization.jsonObject(with: Data(contentsOf: dir.appending(path: "config.json")))) as? [String: Any]
    blank = (config?["blank_idx"] as? Int) ?? pieces.count
    locale = (config?["language"] as? String) ?? (vocabName.contains("v3") ? "multilingual" : "en")
    title = Self.title(dir.lastPathComponent)

    let small = MLModelConfiguration()
    small.computeUnits = .cpuOnly
    let large = MLModelConfiguration()
    large.computeUnits = Self.encoderUnits()
    encoder = try MLModel(contentsOf: dir.appending(path: encoderName), configuration: large)
    decoder = try MLModel(contentsOf: decoderURL, configuration: small)
    joint = try MLModel(contentsOf: jointURL, configuration: small)
    if let url = find({ $0.contains("preprocessor") }) {
      preprocessor = try MLModel(contentsOf: url, configuration: small)
    } else {
      preprocessor = nil
    }
    tdt = joint.modelDescription.outputDescriptionsByName["duration"] != nil
    guard let melShape = encoder.modelDescription.inputDescriptionsByName["mel"]?.multiArrayConstraint?.shape, melShape.count == 3,
      let state = decoder.modelDescription.inputDescriptionsByName["h_in"]?.multiArrayConstraint?.shape
    else { throw HelperError("\(dir.lastPathComponent)'s encoder or decoder has inputs Scrawl doesn't know") }
    melBins = melShape[1].intValue
    melFrames = melShape[2].intValue
    stateShape = state
    if let audio = preprocessor?.modelDescription.inputDescriptionsByName["audio_signal"]?.multiArrayConstraint?.shape.last?.intValue {
      maxSamples = audio
    } else {
      maxSamples = (melFrames - 1) * MelSpectrogram.hop
    }
    mel = preprocessor == nil ? MelSpectrogram(bins: melBins) : nil
  }

  /// `parakeet-unified-en-0.6b` → `Parakeet Unified EN 0.6B`.
  static func title(_ name: String) -> String {
    name.split(separator: "-").map { part -> String in
      let word = String(part)
      if word.count <= 3 || word.first?.isNumber == true { return word.uppercased() }
      return word.prefix(1).uppercased() + word.dropFirst()
    }.joined(separator: " ")
  }

  /// `SCRAWL_PARAKEET_UNITS` (`cpu`, `gpu`, `ane`, `all`) for measuring; the Neural Engine and
  /// CPU otherwise.
  static func encoderUnits() -> MLComputeUnits {
    switch ProcessInfo.processInfo.environment["SCRAWL_PARAKEET_UNITS"] {
    case "cpu": .cpuOnly
    case "gpu": .cpuAndGPU
    case "all": .all
    default: .cpuAndNeuralEngine
    }
  }

  private func startState() throws -> ParakeetState {
    let h = try zeros(stateShape)
    let c = try zeros(stateShape)
    return try step(blank, ParakeetState(output: h, h: h, c: c))
  }

  /// The prediction network after `token`.
  private func step(_ token: Int, _ state: ParakeetState) throws -> ParakeetState {
    let targets = try MLMultiArray(shape: [1, 1], dataType: .int32)
    targets[0] = NSNumber(value: token)
    let length = try MLMultiArray(shape: [1], dataType: .int32)
    length[0] = 1
    let out = try decoder.prediction(from: MLDictionaryFeatureProvider(dictionary: [
      "targets": targets, "target_length": length, "h_in": state.h, "c_in": state.c,
    ]))
    guard let output = out.featureValue(for: "decoder")?.multiArrayValue,
      let h = out.featureValue(for: "h_out")?.multiArrayValue,
      let c = out.featureValue(for: "c_out")?.multiArrayValue
    else { throw HelperError("the decoder gave no output") }
    return ParakeetState(output: output, h: h, c: c)
  }

  /// Greedy RNN-T (or TDT) decoding of one window, at most `maxSamples` long, spelling the
  /// booster's names where the audio allows (see `Booster`).
  func decode(_ samples: ArraySlice<Float>, booster: Booster) throws -> [ParakeetToken] {
    let (encoded, frames) = try encode(samples)
    var at = Position(frame: 0, symbols: 0, state: try startState(), tokens: 0)
    var tokens: [ParakeetToken] = []
    var spelling: Spelling?
    /// Where a name was given up on, so the model's own choice stands there.
    var declined: (frame: Int, tokens: Int)?
    while at.frame < frames {
      let out = try joint.prediction(from: MLDictionaryFeatureProvider(dictionary: [
        "encoder_step": encoded[at.frame], "decoder_step": at.state.output,
      ]))
      guard var token = out.featureValue(for: "token_id")?.multiArrayValue?[0].intValue else {
        throw HelperError("the joint gave no token")
      }
      if !booster.isEmpty, let ids = out.featureValue(for: "top_k_ids")?.multiArrayValue,
        let logits = out.featureValue(for: "top_k_logits")?.multiArrayValue
      {
        let guesses = Guesses(ids: ids, logits: logits)
        if var name = spelling {
          if let (piece, length) = booster.continuation(name, guesses, chosen: token) {
            token = piece
            name.spelled += length
            name.waited = 0
            spelling = name.spelled == booster.names[name.name].count ? nil : name
          } else if token == blank && name.waited < Booster.patience {
            name.waited += 1
            spelling = name
          } else {
            // The audio doesn't carry on with the name: back to where it started.
            at = name.from
            tokens.removeSubrange(at.tokens...)
            declined = (at.frame, at.tokens)
            spelling = nil
            continue
          }
        } else if token != blank, token < pieces.count, Self.startsWord(pieces[token]),
          declined.map({ $0 != (at.frame, tokens.count) }) ?? true,
          let (name, piece, length) = booster.start(guesses, chosen: token)
        {
          let from = Position(frame: at.frame, symbols: at.symbols, state: at.state, tokens: tokens.count)
          token = piece
          spelling = length < booster.names[name].count ? Spelling(name: name, spelled: length, from: from) : nil
        }
      }
      let duration = tdt ? (out.featureValue(for: "duration")?.multiArrayValue?[0].intValue ?? 1) : 0
      if token != blank {
        tokens.append(ParakeetToken(id: token, frame: at.frame))
        at.state = try step(token, at.state)
        at.symbols += 1
      }
      var advance = 0
      if tdt {
        advance = token == blank && duration == 0 ? 1 : duration
      } else if token == blank {
        advance = 1
      }
      if advance == 0 && at.symbols >= Self.maxSymbolsPerFrame { advance = 1 }
      if advance > 0 {
        at.frame += advance
        at.symbols = 0
      }
    }
    return tokens
  }

  /// Where decoding is, to go back to when a name doesn't work out.
  struct Position {
    var frame: Int
    var symbols: Int
    var state: ParakeetState
    var tokens: Int
  }

  /// A name being spelled: which, how many of its characters are out, how many blanks it has
  /// waited through, and where it began.
  struct Spelling {
    let name: Int
    var spelled: Int
    var waited = 0
    let from: Position
  }

  /// The encoder's output for each frame, as the joint takes it ([1, hidden, 1]).
  private func encode(_ samples: ArraySlice<Float>) throws -> ([MLMultiArray], Int) {
    let mel: MLMultiArray
    let melLength: Int
    if let preprocessor {
      let audio = try zeros([1, NSNumber(value: maxSamples)])
      let pointer = audio.dataPointer.assumingMemoryBound(to: Float.self)
      samples.withUnsafeBufferPointer { pointer.update(from: $0.baseAddress!, count: min($0.count, maxSamples)) }
      let out = try preprocessor.prediction(from: MLDictionaryFeatureProvider(dictionary: [
        "audio_signal": audio, "audio_length": try int32([min(samples.count, maxSamples)]),
      ]))
      guard let value = out.featureValue(for: "mel")?.multiArrayValue, let length = out.featureValue(for: "mel_length")?.multiArrayValue else {
        throw HelperError("the preprocessor gave no mel spectrogram")
      }
      mel = value
      melLength = length[0].intValue
    } else {
      (mel, melLength) = try self.mel!.compute(samples, frames: melFrames)
    }
    let out = try encoder.prediction(from: MLDictionaryFeatureProvider(dictionary: [
      "mel": mel, "mel_length": try int32([melLength]),
    ]))
    guard let encoded = out.featureValue(for: "encoder")?.multiArrayValue,
      let length = out.featureValue(for: "encoder_length")?.multiArrayValue
    else { throw HelperError("the encoder gave no output") }
    let hidden = encoded.shape[1].intValue
    let frames = min(length[0].intValue, encoded.shape[2].intValue)
    let along = encoded.strides[1].intValue
    let across = encoded.strides[2].intValue
    var steps: [MLMultiArray] = []
    steps.reserveCapacity(frames)
    for frame in 0..<frames {
      let step = try MLMultiArray(shape: [1, NSNumber(value: hidden), 1], dataType: .float32)
      let destination = step.dataPointer.assumingMemoryBound(to: Float.self)
      switch encoded.dataType {
      case .float32:
        let source = encoded.dataPointer.assumingMemoryBound(to: Float.self) + frame * across
        for i in 0..<hidden { destination[i] = source[i * along] }
      case .float16:
        let source = encoded.dataPointer.assumingMemoryBound(to: Float16.self) + frame * across
        for i in 0..<hidden { destination[i] = Float(source[i * along]) }
      default:
        for i in 0..<hidden { destination[i] = encoded[[0, NSNumber(value: i), NSNumber(value: frame)]].floatValue }
      }
      steps.append(step)
    }
    return (steps, frames)
  }

  /// Whether a piece begins a word: SentencePiece's `▁`, which some conversions (v3) turned into
  /// a plain space.
  static func startsWord(_ piece: String) -> Bool { piece.hasPrefix("▁") || piece.hasPrefix(" ") }

  /// Tokens to words: a piece starting with `▁` (or a space) starts one; special tokens
  /// (`<unk>`, `<|…|>`) are dropped.
  func words(_ tokens: [ParakeetToken], offsetMs: Int) -> [ParakeetWord] {
    var words: [ParakeetWord] = []
    var startsWord = true
    for token in tokens where token.id < pieces.count {
      var piece = pieces[token.id]
      if piece.hasPrefix("<") && piece.hasSuffix(">") { continue }
      if Self.startsWord(piece) {
        startsWord = true
        piece.removeFirst()
      }
      let t0 = offsetMs + token.frame * Self.frameMs
      let t1 = t0 + Self.frameMs
      if piece.isEmpty { continue }
      if startsWord || words.isEmpty {
        words.append(ParakeetWord(t0: t0, t1: t1, text: piece))
        startsWord = false
      } else {
        words[words.count - 1].text += piece
        words[words.count - 1].t1 = t1
      }
    }
    return words
  }

  private func zeros(_ shape: [NSNumber]) throws -> MLMultiArray {
    let array = try MLMultiArray(shape: shape, dataType: .float32)
    memset(array.dataPointer, 0, array.count * MemoryLayout<Float>.size)
    return array
  }

  private func int32(_ values: [Int]) throws -> MLMultiArray {
    let array = try MLMultiArray(shape: [NSNumber(value: values.count)], dataType: .int32)
    for (i, value) in values.enumerated() { array[i] = NSNumber(value: value) }
    return array
  }
}

/// Spells the user's approved names (`--vocabulary`) the way they spell them. Where the model
/// starts a word, a name whose start is a word piece among the joint's best guesses within
/// `start` of the winner is tried instead. Each next step must then give a piece that carries
/// on the name's spelling, the model's choice or one within `carry` of it (waiting through at
/// most `patience` blanks), or decoding goes back to where the name began and keeps the model's
/// own word. Pieces are matched on characters, so any way of cutting the name into pieces
/// counts. A name only comes out where the audio sounds like all of it, and a blank (silence)
/// is never overruled to start one.
struct Booster {
  /// Each name as the model writes it, `▁` before each word.
  let names: [[Character]]
  /// Each piece as characters, a leading space written `▁`.
  let pieces: [[Character]]
  let start: Float
  let carry: Float
  static let patience = 4

  init(terms: [String], pieces: [String]) {
    let environment = ProcessInfo.processInfo.environment
    start = environment["SCRAWL_BOOST_START"].flatMap(Float.init) ?? 3
    carry = environment["SCRAWL_BOOST_CARRY"].flatMap(Float.init) ?? 6
    self.pieces = pieces.map { piece in
      if piece.hasPrefix("<") && piece.hasSuffix(">") { return [] }
      return Array(piece.hasPrefix(" ") ? "▁" + piece.dropFirst() : piece)
    }
    names = terms.compactMap { term in
      let words = term.split(whereSeparator: \.isWhitespace)
      return words.isEmpty ? nil : Array(words.map { "▁" + $0 }.joined())
    }
  }

  var isEmpty: Bool { names.isEmpty }

  /// The name to try where the model chose `chosen` to start a word, the piece to start it
  /// with and that piece's length: the longest start among the guesses within `start` of the
  /// winner, the model's own choice first.
  func start(_ guesses: Guesses, chosen: Int) -> (name: Int, piece: Int, length: Int)? {
    var best: (name: Int, piece: Int, length: Int, logit: Float)?
    for (id, logit) in guesses.all where id < pieces.count && guesses.top - logit <= start {
      let piece = pieces[id]
      guard piece.first == "▁", piece.count > 1 else { continue }
      for (index, name) in names.enumerated() where name.count >= piece.count && name.starts(with: piece) {
        let better = best.map { id == chosen && $0.piece != chosen || logit > $0.logit || (logit == $0.logit && name.count > names[$0.name].count) } ?? true
        if better { best = (index, id, piece.count, logit) }
      }
    }
    return best.map { ($0.name, $0.piece, $0.length) }
  }

  /// The piece that carries on `spelling`, the model's choice when it does, else the best guess
  /// within `carry` that does, and how many characters it spells.
  func continuation(_ spelling: ParakeetModel.Spelling, _ guesses: Guesses, chosen: Int) -> (Int, Int)? {
    let rest = names[spelling.name][spelling.spelled...]
    var best: (id: Int, length: Int, logit: Float)?
    for (id, logit) in guesses.all where id < pieces.count && guesses.top - logit <= carry {
      let piece = pieces[id]
      guard !piece.isEmpty, piece.count <= rest.count, rest.starts(with: piece) else { continue }
      if id == chosen { return (id, piece.count) }
      if best == nil || logit > best!.logit { best = (id, piece.count, logit) }
    }
    return best.map { ($0.id, $0.length) }
  }
}

/// The joint's 64 best guesses at one step.
struct Guesses {
  let ids: MLMultiArray
  let logits: MLMultiArray
  let top: Float

  init(ids: MLMultiArray, logits: MLMultiArray) {
    self.ids = ids
    self.logits = logits
    var top = -Float.infinity
    for i in 0..<logits.count { top = max(top, logits[i].floatValue) }
    self.top = top
  }

  var all: [(Int, Float)] { (0..<ids.count).map { (ids[$0].intValue, logits[$0].floatValue) } }

  func logit(_ id: Int) -> Float? {
    for i in 0..<ids.count where ids[i].intValue == id { return logits[i].floatValue }
    return nil
  }

  func near(_ id: Int, within margin: Float) -> Bool {
    logit(id).map { top - $0 <= margin } ?? false
  }
}

/// NeMo's `AudioToMelSpectrogramPreprocessor` with Parakeet's settings: pre-emphasis 0.97,
/// a 512-point FFT of 25 ms Hann windows every 10 ms (centred, zero-padded), power, Slaney mel
/// filters up to 8 kHz, log with a 2^-24 guard, and each mel bin normalised over the frames
/// that hold audio. Frames past the audio stay 0.
final class MelSpectrogram {
  static let hop = 160
  static let fftSize = 512
  static let windowSize = 400
  let bins: Int
  private let window: [Float]
  private let filters: [Float]
  private let setup: FFTSetup

  init(bins: Int) {
    self.bins = bins
    var window = [Float](repeating: 0, count: Self.fftSize)
    let offset = (Self.fftSize - Self.windowSize) / 2
    for n in 0..<Self.windowSize {
      window[offset + n] = Float(0.5 - 0.5 * cos(2 * Double.pi * Double(n) / Double(Self.windowSize - 1)))
    }
    self.window = window
    filters = Self.slaney(bins: bins, fftSize: Self.fftSize, rate: 16_000, top: 8_000)
    setup = vDSP_create_fftsetup(9, FFTRadix(kFFTRadix2))!
  }

  deinit { vDSP_destroy_fftsetup(setup) }

  /// librosa's `filters.mel(norm="slaney", htk=False)`, row-major [bins × (fftSize/2 + 1)].
  static func slaney(bins: Int, fftSize: Int, rate: Double, top: Double) -> [Float] {
    let spacing = 200.0 / 3
    let logStart = 1_000.0
    let logMel = logStart / spacing
    let logStep = log(6.4) / 27
    func mel(_ hz: Double) -> Double { hz < logStart ? hz / spacing : logMel + log(hz / logStart) / logStep }
    func hz(_ mel: Double) -> Double { mel < logMel ? mel * spacing : logStart * exp(logStep * (mel - logMel)) }
    let count = fftSize / 2 + 1
    let top = mel(top)
    let edges = (0..<(bins + 2)).map { hz(top * Double($0) / Double(bins + 1)) }
    var weights = [Float](repeating: 0, count: bins * count)
    for b in 0..<bins {
      let norm = 2 / (edges[b + 2] - edges[b])
      for k in 0..<count {
        let f = Double(k) * rate / Double(fftSize)
        let lower = (f - edges[b]) / (edges[b + 1] - edges[b])
        let upper = (edges[b + 2] - f) / (edges[b + 2] - edges[b + 1])
        weights[b * count + k] = Float(max(0, min(lower, upper)) * norm)
      }
    }
    return weights
  }

  /// The normalised log-mel spectrogram as [1, bins, frames] and how many frames hold audio.
  func compute(_ samples: ArraySlice<Float>, frames capacity: Int) throws -> (MLMultiArray, Int) {
    let n = samples.count
    let half = Self.fftSize / 2
    let valid = min(capacity, n / Self.hop + 1)
    var padded = [Float](repeating: 0, count: n + Self.fftSize)
    samples.withUnsafeBufferPointer { s in
      guard n > 0 else { return }
      padded[half] = s[0]
      for i in 1..<n { padded[half + i] = s[i] - 0.97 * s[i - 1] }
    }
    let count = half + 1
    var logMel = [Float](repeating: 0, count: bins * valid)
    var frame = [Float](repeating: 0, count: Self.fftSize)
    var real = [Float](repeating: 0, count: half)
    var imag = [Float](repeating: 0, count: half)
    var power = [Float](repeating: 0, count: count)
    var melFrame = [Float](repeating: 0, count: bins)
    let guardValue = Float(pow(2.0, -24.0))
    padded.withUnsafeBufferPointer { padded in
      real.withUnsafeMutableBufferPointer { real in
        imag.withUnsafeMutableBufferPointer { imag in
          var split = DSPSplitComplex(realp: real.baseAddress!, imagp: imag.baseAddress!)
          for f in 0..<valid {
            vDSP_vmul(padded.baseAddress! + f * Self.hop, 1, window, 1, &frame, 1, vDSP_Length(Self.fftSize))
            frame.withUnsafeBytes { raw in
              vDSP_ctoz(raw.bindMemory(to: DSPComplex.self).baseAddress!, 2, &split, 1, vDSP_Length(half))
            }
            vDSP_fft_zrip(setup, &split, 1, 9, FFTDirection(FFT_FORWARD))
            // vDSP's forward real FFT is twice the DFT, with Nyquist packed into imag[0].
            power[0] = real[0] * real[0] / 4
            power[half] = imag[0] * imag[0] / 4
            for k in 1..<half { power[k] = (real[k] * real[k] + imag[k] * imag[k]) / 4 }
            vDSP_mmul(filters, 1, power, 1, &melFrame, 1, vDSP_Length(bins), 1, vDSP_Length(count))
            for b in 0..<bins { logMel[b * valid + f] = log(melFrame[b] + guardValue) }
          }
        }
      }
    }
    let array = try MLMultiArray(shape: [1, NSNumber(value: bins), NSNumber(value: capacity)], dataType: .float32)
    memset(array.dataPointer, 0, array.count * MemoryLayout<Float>.size)
    let out = array.dataPointer.assumingMemoryBound(to: Float.self)
    let rowStride = array.strides[1].intValue
    for b in 0..<bins {
      let row = Array(logMel[(b * valid)..<((b + 1) * valid)])
      var mean: Float = 0
      vDSP_meanv(row, 1, &mean, vDSP_Length(valid))
      var deviation: Float = 0
      if valid > 1 {
        var sum: Float = 0
        for x in row { sum += (x - mean) * (x - mean) }
        deviation = (sum / Float(valid - 1)).squareRoot()
      }
      let scale = 1 / (deviation + 1e-5)
      for f in 0..<valid { out[b * rowStride + f] = (row[f] - mean) * scale }
    }
    return (array, valid)
  }
}
