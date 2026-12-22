// 截图 OCR：读一张图，按阅读顺序输出文字；可同时识别二维码 / 条形码。
// 用 Vision 而不是自己训模型：系统级识别，中英混排够用，也不用带模型进包。
//
// 用法：fraqon-ocr [--qr] <image>
import Foundation
import Vision
import AppKit

let args = CommandLine.arguments
let wantQR = args.contains("--qr")
guard let path = args.last, !path.hasPrefix("--") else {
    FileHandle.standardError.write(Data("usage: fraqon-ocr [--qr] <image>\n".utf8))
    exit(2)
}
guard let img = NSImage(contentsOfFile: path),
      let cg = img.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
    FileHandle.standardError.write(Data("读不到图片\n".utf8)); exit(3)
}

let req = VNRecognizeTextRequest()
req.recognitionLevel = .accurate
req.recognitionLanguages = ["zh-Hans", "en-US"]
req.usesLanguageCorrection = true
let handler = VNImageRequestHandler(cgImage: cg, options: [:])
do { try handler.perform([req]) } catch {
    FileHandle.standardError.write(Data("识别失败：\(error)\n".utf8)); exit(4)
}

// Vision 不做阅读顺序保证：按上到下、左到右排一遍。
struct Line {
    let text: String
    let box: CGRect
}
let lines: [Line] = (req.results ?? []).compactMap { obs in
    guard let candidate = obs.topCandidates(1).first else { return nil }
    return Line(text: candidate.string, box: obs.boundingBox)
}.sorted { lhs, rhs in
    // 行中心差超过半个行高才算换行，避免同一行的轻微抖动被拆开。
    if abs(lhs.box.midY - rhs.box.midY) > max(lhs.box.height, rhs.box.height) * 0.45 {
        return lhs.box.midY > rhs.box.midY
    }
    return lhs.box.minX < rhs.box.minX
}
for line in lines { print(line.text) }

if wantQR {
    let qr = VNDetectBarcodesRequest()
    qr.symbologies = [.qr]
    do { try handler.perform([qr]) } catch {
        FileHandle.standardError.write(Data("二维码识别失败：\(error)\n".utf8)); exit(7)
    }
    for obs in (qr.results ?? []) {
        if let payload = obs.payloadStringValue, !payload.isEmpty {
            print("QRCODE\t\(payload)")
        }
    }
}
