// 把录好的 mov / mp4 转成动图：GIF / APNG / 动图 WebP。
//
// 用法：fraqon-anim <in.mov|in.mp4> <out.gif|out.apng|out.webp>
//                 [--fps 12] [--width 900] [--quality 80]
//
// GIF 与 APNG 走 ImageIO 直接出（系统自带，无第三方依赖）；动图 WebP 系统没有
// 编码器，交给 `img2webp`（Homebrew 的 webp 包里有）。找不到工具就报一句
// 「brew install webp」，不静默产出坏文件。

import AVFoundation
import Foundation
import ImageIO
import UniformTypeIdentifiers

func die(_ message: String) -> Never {
    FileHandle.standardError.write((message + "\n").data(using: .utf8)!)
    exit(3)
}

let args = CommandLine.arguments
guard args.count >= 3 else { die("用法：fraqon-anim <in> <out> [--fps N] [--width W] [--quality Q]") }
let input = args[1]
let output = args[2]
let ext = (output as NSString).pathExtension.lowercased()
guard ["gif", "apng", "webp"].contains(ext) else { die("不支持的输出格式：\(ext)") }

var fps = 12
var maxWidth = 900
var quality = 80
var i = 3
while i < args.count {
    switch args[i] {
    case "--fps": fps = max(2, min(60, Int(args[i + 1]) ?? 12)); i += 2
    case "--width": maxWidth = max(120, Int(args[i + 1]) ?? 900); i += 2
    case "--quality": quality = max(1, min(100, Int(args[i + 1]) ?? 80)); i += 2
    default: die("未知参数 \(args[i])")
    }
}

let asset = AVURLAsset(url: URL(fileURLWithPath: input))
guard let track = try await asset.loadTracks(withMediaType: .video).first else {
    die("没有视频轨")
}
let duration = try await asset.load(.duration)
let natural = try await track.load(.naturalSize)
let transform = try await track.load(.preferredTransform)
let shown = natural.applying(transform)
let srcW = abs(shown.width)
let srcH = abs(shown.height)
let scale = min(1.0, CGFloat(maxWidth) / max(srcW, 1))
let w = max(2, Int(srcW * scale) / 2 * 2)
let h = max(2, Int(srcH * scale) / 2 * 2)

let gen = AVAssetImageGenerator(asset: asset)
gen.appliesPreferredTrackTransform = true
gen.requestedTimeToleranceBefore = .zero
gen.requestedTimeToleranceAfter = .zero
gen.maximumSize = CGSize(width: w, height: h)

let seconds = CMTimeGetSeconds(duration)
let step = 1.0 / Double(fps)

/// 逐个抽帧，交给回调；回调返回 false 就停。
func eachFrame(_ body: (CGImage) -> Bool) async {
    var t = 0.0
    while t < seconds {
        let time = CMTime(seconds: t, preferredTimescale: 600)
        if let image = try? await gen.image(at: time).image {
            if !body(image) { return }
        }
        t += step
    }
}

try? FileManager.default.removeItem(atPath: output)

switch ext {
case "gif", "apng":
    let type: CFString = (ext == "gif")
        ? (UTType.gif.identifier as CFString)
        : (UTType.png.identifier as CFString)
    guard let dest = CGImageDestinationCreateWithURL(
        URL(fileURLWithPath: output) as CFURL, type, 0, nil
    ) else { die("建 \(ext.uppercased()) 写入器失败") }
    let loop: [String: Any] = (ext == "gif")
        ? [kCGImagePropertyGIFDictionary as String: [kCGImagePropertyGIFLoopCount as String: 0]]
        : [kCGImagePropertyPNGDictionary as String: [kCGImagePropertyAPNGLoopCount as String: 0]]
    CGImageDestinationSetProperties(dest, loop as CFDictionary)

    // GIF 的延迟单位是 1/100 s；APNG 用浮点秒，两边都写一遍「未截断」的值，
    // 免得播放器各自取整。
    let delay = 1.0 / Double(fps)
    var frames = 0
    await eachFrame { image in
        let props: [String: Any] = (ext == "gif")
            ? [kCGImagePropertyGIFDictionary as String: [
                kCGImagePropertyGIFDelayTime as String: delay,
                kCGImagePropertyGIFUnclampedDelayTime as String: delay,
            ]]
            : [kCGImagePropertyPNGDictionary as String: [
                kCGImagePropertyAPNGDelayTime as String: delay,
                kCGImagePropertyAPNGUnclampedDelayTime as String: delay,
            ]]
        CGImageDestinationAddImage(dest, image, props as CFDictionary)
        frames += 1
        return true
    }
    guard frames > 0 else { die("一帧都没抽到") }
    guard CGImageDestinationFinalize(dest) else { die("\(ext.uppercased()) 收尾失败") }
    print("\(ext.uppercased()) \(w)x\(h) \(frames) 帧")

case "webp":
    // 系统 ImageIO 没有 WebP 编码器：先把帧落成 PNG，再交给 img2webp。
    let candidates = [
        "/opt/homebrew/bin/img2webp",
        "/usr/local/bin/img2webp",
        "/opt/homebrew/bin/img2webp",
    ]
    let tool = candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
    guard let tool else {
        die("动图 WebP 需要 img2webp：brew install webp（帧已抽好，其它格式不受影响）")
    }
    let work = FileManager.default.temporaryDirectory
        .appendingPathComponent("fraqon-webp-\(UUID().uuidString)")
    try? FileManager.default.createDirectory(at: work, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: work) }

    var frames = 0
    await eachFrame { image in
        let url = work.appendingPathComponent(String(format: "f%05d.png", frames))
        guard let dest = CGImageDestinationCreateWithURL(
            url as CFURL, UTType.png.identifier as CFString, 1, nil
        ) else { return false }
        CGImageDestinationAddImage(dest, image, nil)
        guard CGImageDestinationFinalize(dest) else { return false }
        frames += 1
        return true
    }
    guard frames > 0 else { die("一帧都没抽到") }

    let delayMs = max(10, Int((1000.0 / Double(fps)).rounded()))
    let proc = Process()
    proc.executableURL = URL(fileURLWithPath: tool)
    proc.arguments = [
        "-lossy", "-q", "\(quality)",
        "-d", "\(delayMs)",
        "-loop", "0",
        "-o", output,
    ] + (0..<frames).map { work.appendingPathComponent(String(format: "f%05d.png", $0)).path }
    let err = Pipe()
    proc.standardError = err
    proc.standardOutput = Pipe()
    try? proc.run()
    proc.waitUntilExit()
    if proc.terminationStatus != 0 {
        let text = String(data: err.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8)?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        die("img2webp 失败（\(proc.terminationStatus)）：\(text)")
    }
    print("WebP \(w)x\(h) \(frames) 帧")

default:
    die("不支持的输出格式：\(ext)")
}
