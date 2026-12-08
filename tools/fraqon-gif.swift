// 把录好的 mov / mp4 转成 GIF（ImageIO 直接出，机器上没有 ffmpeg）。
//
// 用法：fraqon-gif <in.mov|in.mp4> <out.gif> [--fps 12] [--width 900]
// GIF 只有 256 色、帧延迟以 1/100 秒计，所以默认压到 12 fps、最长边 900 px。

import AVFoundation
import Foundation
import ImageIO
import UniformTypeIdentifiers

func die(_ message: String) -> Never {
    FileHandle.standardError.write((message + "\n").data(using: .utf8)!)
    exit(3)
}

let args = CommandLine.arguments
guard args.count >= 3 else { die("用法：fraqon-gif <in> <out> [--fps N] [--width W]") }
let input = args[1]
let output = args[2]
var fps = 12
var maxWidth = 900
var i = 3
while i < args.count {
    switch args[i] {
    case "--fps": fps = max(2, min(30, Int(args[i + 1]) ?? 12)); i += 2
    case "--width": maxWidth = max(120, Int(args[i + 1]) ?? 900); i += 2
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

try? FileManager.default.removeItem(atPath: output)
guard let dest = CGImageDestinationCreateWithURL(
    URL(fileURLWithPath: output) as CFURL, UTType.gif.identifier as CFString, 0, nil
) else { die("建 GIF 写入器失败") }
let gifProps: [String: Any] = [
    kCGImagePropertyGIFDictionary as String: [kCGImagePropertyGIFLoopCount as String: 0],
]
CGImageDestinationSetProperties(dest, gifProps as CFDictionary)

let gen = AVAssetImageGenerator(asset: asset)
gen.appliesPreferredTrackTransform = true
gen.requestedTimeToleranceBefore = .zero
gen.requestedTimeToleranceAfter = .zero
gen.maximumSize = CGSize(width: w, height: h)

let seconds = CMTimeGetSeconds(duration)
let step = 1.0 / Double(fps)
// GIF 的 delay 单位是 1/100 s，按帧率换算后写进每一帧。
let delay = 1.0 / Double(fps)
var frames = 0
var t = 0.0
while t < seconds {
    let time = CMTime(seconds: t, preferredTimescale: 600)
    if let image = try? await gen.image(at: time).image {
        let frameProps: [String: Any] = [
            kCGImagePropertyGIFDictionary as String: [
                kCGImagePropertyGIFDelayTime as String: delay,
                kCGImagePropertyGIFUnclampedDelayTime as String: delay,
            ],
        ]
        CGImageDestinationAddImage(dest, image, frameProps as CFDictionary)
        frames += 1
    }
    t += step
}
guard frames > 0 else { die("一帧都没抽到") }
guard CGImageDestinationFinalize(dest) else { die("GIF 收尾失败") }
print("GIF \(w)x\(h) \(frames) 帧")
