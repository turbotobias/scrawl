// How much a recording's picture changes, about five times a second: what Studio's Create story
// (src/studio/story.rs) reads to tell a screen switching (a moment) from scrolling (sped through)
// from nothing at all (left out).

import AVFoundation

enum ScreenMotion {
  /// `motion VIDEO`: `{"samples": [[ms, change]]}`, change the mean luma difference (0–1) from
  /// the sample before, over a 64 × 64 grid of cells.
  static func run(video url: URL) async throws -> [String: Any] {
    let asset = AVURLAsset(url: url)
    guard let track = try await asset.loadTracks(withMediaType: .video).first else {
      throw HelperError("The recording has no video")
    }
    let reader = try AVAssetReader(asset: asset)
    let output = AVAssetReaderTrackOutput(track: track, outputSettings: [
      kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
    ])
    output.alwaysCopiesSampleData = false
    reader.add(output)
    guard reader.startReading() else {
      throw HelperError(reader.error?.localizedDescription ?? "Could not read the recording")
    }
    let every = 200.0
    var next = 0.0
    var previous: [Float]?
    var samples: [[Double]] = []
    while let sample = output.copyNextSampleBuffer() {
      let t = CMSampleBufferGetPresentationTimeStamp(sample).seconds * 1000
      guard t.isFinite, t + 0.5 >= next, let buffer = CMSampleBufferGetImageBuffer(sample) else { continue }
      while next <= t { next += every }
      let cells = grid(buffer)
      var change = 0.0
      if let previous, previous.count == cells.count, !cells.isEmpty {
        var sum: Float = 0
        for i in 0..<cells.count { sum += abs(cells[i] - previous[i]) }
        change = Double(sum / Float(cells.count) / 255)
      }
      samples.append([t.rounded(), (change * 10_000).rounded() / 10_000])
      previous = cells
    }
    if reader.status == .failed {
      throw HelperError(reader.error?.localizedDescription ?? "Reading the recording failed")
    }
    return ["samples": samples]
  }

  /// The mean brightness of each of 64 × 64 cells (every fourth pixel of each).
  static func grid(_ buffer: CVPixelBuffer) -> [Float] {
    CVPixelBufferLockBaseAddress(buffer, .readOnly)
    defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
    guard let base = CVPixelBufferGetBaseAddressOfPlane(buffer, 0) else { return [] }
    let (w, h) = (CVPixelBufferGetWidthOfPlane(buffer, 0), CVPixelBufferGetHeightOfPlane(buffer, 0))
    let row = CVPixelBufferGetBytesPerRowOfPlane(buffer, 0)
    let luma = base.assumingMemoryBound(to: UInt8.self)
    let n = 64
    var cells = [Float](repeating: 0, count: n * n)
    for cy in 0..<n {
      let (y0, y1) = (cy * h / n, max(cy * h / n + 1, (cy + 1) * h / n))
      for cx in 0..<n {
        let (x0, x1) = (cx * w / n, max(cx * w / n + 1, (cx + 1) * w / n))
        var sum = 0, count = 0
        var y = y0
        while y < y1 {
          var x = x0
          while x < x1 {
            sum += Int(luma[y * row + x])
            count += 1
            x += 4
          }
          y += 4
        }
        cells[cy * n + cx] = Float(sum) / Float(max(1, count))
      }
    }
    return cells
  }
}
