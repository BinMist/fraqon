// 录屏后处理：抽一帧做预览 + 按矩形裁剪并重编码压缩。
//
// 为什么单独一个助手：Rust 侧没有解码器，AVFoundation 的导出器又只在主线程
// 之外的 runloop 里才能跑完；放在子进程里既不挡 UI，也不会被主队列饿死。
//
// 用法：
//   fraqon-video info  <in>                      → "VIDEO <w>x<h> <秒> <audio 0|1>"
//   fraqon-video frame <in> <out.png> [--max 1400] [--at 0.2]
//   fraqon-video edit  <in> <out> --x X --y Y --w W --h H --quality high|medium|low
// 退出码：0 正常；3 参数错；4 处理失败。

import AVFoundation
import Foundation
import ImageIO
import UniformTypeIdentifiers

func die(_ message: String, _ code: Int32) -> Never {
    FileHandle.standardError.write((message + "\n").data(using: .utf8)!)
    exit(code)
}

func note(_ message: String) {
    FileHandle.standardError.write((message + "\n").data(using: .utf8)!)
}

struct Options {
    var x: Double? = nil
    var y: Double? = nil
    var w: Double? = nil
    var h: Double? = nil
    var quality = "medium"
    var max = 1400
    var at: Double? = nil
}

func parse(_ args: [String], from: Int) -> Options {
    var o = Options()
    var i = from
    while i < args.count {
        let key = args[i]
        let value = i + 1 < args.count ? args[i + 1] : ""
        switch key {
        case "--x": o.x = Double(value); i += 2
        case "--y": o.y = Double(value); i += 2
        case "--w": o.w = Double(value); i += 2
        case "--h": o.h = Double(value); i += 2
        case "--quality": o.quality = value; i += 2
        case "--max": o.max = Int(value) ?? 1400; i += 2
        case "--at": o.at = Double(value); i += 2
        default: die("未知参数 \(key)", 3)
        }
    }
    return o
}

/// 一帧的展示尺寸（带上 preferredTransform），统一按这块算裁剪坐标。
func displaySize(_ track: AVAssetTrack, _ natural: CGSize, _ transform: CGAffineTransform) -> CGSize {
    let box = CGRect(origin: .zero, size: natural).applying(transform)
    let size = CGSize(width: abs(box.width), height: abs(box.height))
    if size.width >= 1, size.height >= 1 { return size }
    return natural
}

func main() async {
    let args = CommandLine.arguments
    guard args.count >= 3 else { die("用法：fraqon-video info <in> | frame <in> <png> | edit <in> <out> …", 3) }
    let command = args[1]
    let input = URL(fileURLWithPath: args[2])
    // 参数起点：info 只有输入（3），frame / edit 都是 in+out 之后的第 4 位。
    let opts = parse(args, from: command == "info" ? 3 : 4)
    let asset = AVURLAsset(url: input)

    let videoTracks: [AVAssetTrack]
    do {
        videoTracks = try await asset.loadTracks(withMediaType: .video)
    } catch {
        die("读视频失败：\(error)", 4)
    }
    guard let track = videoTracks.first else { die("没有视频轨", 4) }
    let natural: CGSize
    let transform: CGAffineTransform
    let duration: CMTime
    do {
        natural = try await track.load(.naturalSize)
        transform = try await track.load(.preferredTransform)
        duration = try await asset.load(.duration)
    } catch {
        die("读视频信息失败：\(error)", 4)
    }
    let display = displaySize(track, natural, transform)

    switch command {
    case "info":
        let audio = (try? await asset.loadTracks(withMediaType: .audio).isEmpty) ?? true
        let seconds = CMTimeGetSeconds(duration)
        print("VIDEO \(Int(display.width))x\(Int(display.height)) \(String(format: "%.2f", seconds)) audio=\(audio ? 0 : 1)")

    case "frame":
        guard args.count >= 4 else { die("缺少输出 png", 3) }
        let out = URL(fileURLWithPath: args[3])
        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: opts.max, height: opts.max)
        generator.requestedTimeToleranceBefore = .zero
        generator.requestedTimeToleranceAfter = CMTime(value: 1, timescale: 10)
        // 默认取 0.2 秒：第一帧经常是刚起的空画面或纯黑。
        let at = opts.at ?? min(0.2, max(0, CMTimeGetSeconds(duration) / 2))
        let time = CMTime(seconds: at, preferredTimescale: 600)
        let image: CGImage
        do {
            image = try await generator.image(at: time).image
        } catch {
            die("抽帧失败：\(error)", 4)
        }
        guard let dest = CGImageDestinationCreateWithURL(out as CFURL, UTType.png.identifier as CFString, 1, nil) else {
            die("建 PNG 写入器失败", 4)
        }
        CGImageDestinationAddImage(dest, image, nil)
        guard CGImageDestinationFinalize(dest) else { die("写 PNG 失败", 4) }
        print("FRAME \(image.width)x\(image.height)")

    case "edit":
        guard args.count >= 4 else { die("缺少输出文件", 3) }
        let out = URL(fileURLWithPath: args[3])
        let list = [opts.x, opts.y, opts.w, opts.h]
        guard list.allSatisfy({ $0 != nil }) else { die("裁剪要 --x/--y/--w/--h 四个一起给", 3) }
        // 裁剪框夹进画面内，至少留 2 px。
        let crop = CGRect(
            x: max(0, opts.x!),
            y: max(0, opts.y!),
            width: max(2, min(Double(display.width) - max(0, opts.x!), opts.w!)),
            height: max(2, min(Double(display.height) - max(0, opts.y!), opts.h!))
        )
        // 固定用最高画质导出（它按源分辨率走），压缩靠 fileLengthLimit：
        // 系统会按这个上限自己挑码率，比自己写 AVAssetWriter 稳，也不掉分辨率。
        guard let session = AVAssetExportSession(asset: asset, presetName: AVAssetExportPresetHighestQuality) else {
            die("这个系统组合不出导出器", 4)
        }
        let fps = min(60, max(5, Int(try! await track.load(.nominalFrameRate))))
        let seconds = max(0.5, CMTimeGetSeconds(duration))
        // 每像素每帧的码率系数：原画 0.12、均衡 0.06、最小 0.03。
        let bpp: Double
        switch opts.quality {
        case "high": bpp = 0.12
        case "low": bpp = 0.02
        default: bpp = 0.06
        }
        if opts.quality != "high" {
            let bitrate = Double(crop.width) * Double(crop.height) * Double(fps) * bpp
            session.fileLengthLimit = max(300_000, Int64(bitrate * seconds / 8))
        }
        let ext = out.pathExtension.lowercased()
        session.outputURL = out
        session.outputFileType = ext == "mov" ? .mov : .mp4
        session.shouldOptimizeForNetworkUse = false

        let composition = AVMutableVideoComposition()
        let instruction = AVMutableVideoCompositionInstruction()
        instruction.timeRange = CMTimeRange(start: .zero, duration: duration)
        let layer = AVMutableVideoCompositionLayerInstruction(assetTrack: track)
        // 先把 preferredTransform 生效，再把裁剪区左上角平移到原点：
        // 导出的画面就只剩这块矩形，尺寸也按它来。
        layer.setTransform(transform.concatenating(CGAffineTransform(translationX: -crop.minX, y: -crop.minY)), at: .zero)
        instruction.layerInstructions = [layer]
        composition.instructions = [instruction]
        composition.renderSize = CGSize(width: crop.width, height: crop.height)
        composition.frameDuration = CMTime(value: 1, timescale: CMTimeScale(fps))
        session.videoComposition = composition

        try? FileManager.default.removeItem(at: out)
        await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
            session.exportAsynchronously {
                cont.resume()
            }
        }
        switch session.status {
        case .completed:
            print("EDIT \(Int(crop.width))x\(Int(crop.height)) \(opts.quality) → \(out.path)")
            exit(0)
        case .cancelled:
            die("导出被取消", 4)
        default:
            die("导出失败：\(String(describing: session.error))", 4)
        }

    default:
        die("未知命令 \(command)", 3)
    }
    exit(0)
}

await main()
