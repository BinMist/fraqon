// 截图 OCR / 翻译的取字工具：读一张图，把识别出的文本逐行打到 stdout。
// 用 Vision 而不是自己训模型：系统级识别，中英混排够用，也不用带模型进包。
import Foundation
import Vision
import AppKit

let args = CommandLine.arguments
guard args.count >= 2 else { FileHandle.standardError.write(Data("usage: fraqon-ocr <image>\n".utf8)); exit(2) }
guard let img = NSImage(contentsOfFile: args[1]),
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
for obs in (req.results ?? []) {
    if let c = obs.topCandidates(1).first { print(c.string) }
}
