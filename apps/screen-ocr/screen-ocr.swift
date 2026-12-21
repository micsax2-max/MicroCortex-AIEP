import Foundation
import Vision
import AppKit

struct OcrOutput: Codable {
    let ok: Bool
    let text: String
    let lines: [String]
    let line_count: Int
    let error: String?
}

func emit(_ out: OcrOutput) -> Never {
    let enc = JSONEncoder()
    if let data = try? enc.encode(out), let s = String(data: data, encoding: .utf8) {
        print(s)
    } else {
        print("{\"ok\":false,\"text\":\"\",\"lines\":[],\"line_count\":0,\"error\":\"json encode failed\"}")
    }
    exit(out.ok ? 0 : 1)
}

guard CommandLine.arguments.count >= 2 else {
    emit(OcrOutput(ok: false, text: "", lines: [], line_count: 0, error: "usage: aiep-screen-ocr <image-path>"))
}

let path = CommandLine.arguments[1]
let url = URL(fileURLWithPath: path)
guard let image = NSImage(contentsOf: url),
      let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
    emit(OcrOutput(ok: false, text: "", lines: [], line_count: 0, error: "failed to load image at \(path)"))
}

var recognizedLines: [String] = []
var requestError: String? = nil

let request = VNRecognizeTextRequest { req, err in
    if let err = err {
        requestError = err.localizedDescription
        return
    }
    guard let observations = req.results as? [VNRecognizedTextObservation] else { return }
    for obs in observations {
        if let top = obs.topCandidates(1).first {
            let trimmed = top.string.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                recognizedLines.append(trimmed)
            }
        }
    }
}
request.recognitionLevel = .accurate
request.usesLanguageCorrection = true

let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
do {
    try handler.perform([request])
} catch {
    // Fallback to CPU-only mode (useful in headless or sandboxed environments where ANE/Metal is restricted)
    recognizedLines.removeAll()
    requestError = nil
    request.usesCPUOnly = true
    do {
        try handler.perform([request])
    } catch {
        emit(OcrOutput(ok: false, text: "", lines: [], line_count: 0, error: error.localizedDescription))
    }
}

if let err = requestError {
    emit(OcrOutput(ok: false, text: "", lines: [], line_count: 0, error: err))
}

let fullText = recognizedLines.joined(separator: "\n")
emit(OcrOutput(ok: true, text: fullText, lines: recognizedLines, line_count: recognizedLines.count, error: nil))
