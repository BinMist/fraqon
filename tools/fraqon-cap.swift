// 录屏：ScreenCaptureKit 抓画面 + 系统内录 / 麦克风，AVAssetWriter 直出 mov / mp4。
//
// 为什么不用 screencapture：它没有系统音频 loopback，`-g` 只有麦克风；要「把应用
// 正在放的声音也录进去」只能走 SCK 的音频流。视频也顺手一起在这里出，省掉一道转码。
//
// 用法：
//   fraqon-cap --out /tmp/a.mp4 [--x 100 --y 100 --w 400 --h 300]
//              [--fps 30] [--system-audio 1] [--mic 0] [--codec h264|hevc]
// 停止：kill -INT <pid>（会收尾成完整文件）。
// 退出码：0 正常；2 没有录屏权限；3 参数错；4 写入失败。

import AVFoundation
import CoreMedia
import Foundation
import ScreenCaptureKit


struct Options {
    var out = ""
    var x: Double? = nil
    var y: Double? = nil
    var w: Double? = nil
    var h: Double? = nil
    var fps: Int32 = 30
    var systemAudio = false
    var mic = false
    var codec = "hevc"
    var scale = 100
}

func die(_ message: String, _ code: Int32) -> Never {
    FileHandle.standardError.write((message + "\n").data(using: .utf8)!)
    exit(code)
}

func parse(_ args: [String]) -> Options {
    var o = Options()
    var i = 1
    while i < args.count {
        let key = args[i]
        let value = i + 1 < args.count ? args[i + 1] : ""
        switch key {
        case "--out": o.out = value; i += 2
        case "--x": o.x = Double(value); i += 2
        case "--y": o.y = Double(value); i += 2
        case "--w": o.w = Double(value); i += 2
        case "--h": o.h = Double(value); i += 2
        case "--fps": o.fps = Int32(value) ?? 30; i += 2
        case "--system-audio": o.systemAudio = (value == "1" || value == "true"); i += 2
        case "--mic": o.mic = (value == "1" || value == "true"); i += 2
        case "--codec": o.codec = value; i += 2
        case "--scale": o.scale = Int(value) ?? 100; i += 2
        default: die("未知参数 \(key)", 3)
        }
    }
    if o.out.isEmpty { die("缺少 --out", 3) }
    if o.fps < 5 || o.fps > 60 { die("--fps 只支持 5–60", 3) }
    if o.scale < 25 || o.scale > 100 { die("--scale 只支持 25–100", 3) }
    return o
}

func intersectionArea(_ a: CGRect, _ b: CGRect) -> CGFloat {
    let r = a.intersection(b)
    return r.isNull ? 0 : r.width * r.height
}

final class Recorder: NSObject, SCStreamOutput, SCStreamDelegate {
    let writer: AVAssetWriter
    let videoInput: AVAssetWriterInput
    let adaptor: AVAssetWriterInputPixelBufferAdaptor
    let audioInput: AVAssetWriterInput?
    var started = false
    var sessionStart = CMTime.zero
    var firstVideo = false
    var firstAudio = false
    /// 已接受帧的最后原始时间戳；暂停时从这里开始裁掉。
    var lastRawPts = CMTime.zero
    /// 已经裁掉的总暂停时长。
    var pausedOffset = CMTime.zero
    /// 暂停起点（原始时间戳）。
    var pauseAt = CMTime.zero
    var paused = false
    /// 暂停后第一帧到达时，把这段空洞补进 offset。
    var resumePending = false
    /// 成品时间轴上的最后一帧。
    var lastOutPts = CMTime.zero
    let lock = NSLock()
    var finished = false

    init(writer: AVAssetWriter, video: AVAssetWriterInput, audio: AVAssetWriterInput?, adaptor: AVAssetWriterInputPixelBufferAdaptor) {
        self.writer = writer
        self.videoInput = video
        self.audioInput = audio
        self.adaptor = adaptor
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard CMSampleBufferDataIsReady(buffer) else { return }
        lock.lock(); defer { lock.unlock() }
        guard !finished, !paused else { return }
        let rawPts = CMSampleBufferGetPresentationTimeStamp(buffer)
        if resumePending {
            // 暂停结束后的第一帧：把暂停区间从时间轴里剪掉，而不是留一段静止。
            pausedOffset = pausedOffset + (rawPts - pauseAt)
            resumePending = false
        }
        let pts = rawPts - pausedOffset
        if !started {
            // 会话从第一条视频的时间戳起算；音频比它早的丢掉，免得时间轴为负。
            guard type == .screen else { return }
            writer.startSession(atSourceTime: pts)
            started = true
            sessionStart = pts
            lastRawPts = rawPts
            lastOutPts = pts
        }
        if type == .screen {
            if firstVideo == false {
                firstVideo = true
                var bw = 0, bh = 0
                if let px = CMSampleBufferGetImageBuffer(buffer) {
                    bw = CVPixelBufferGetWidth(px); bh = CVPixelBufferGetHeight(px)
                }
                FileHandle.standardError.write("第一帧视频 \(bw)x\(bh)\n".data(using: .utf8)!)
            }
            guard videoInput.isReadyForMoreMediaData else {
                return
            }
            // 走 adaptor：SCK 的 sample 上偶尔带附件 / 非标准时序，直接 append 会被拒
            // （实测同一分辨率换个选区就 -16122），转成纯 CVPixelBuffer 最稳。
            if let px = CMSampleBufferGetImageBuffer(buffer) {
                if !adaptor.append(px, withPresentationTime: pts) {
                    FileHandle.standardError.write("视频写入失败\n".data(using: .utf8)!)
                }
            } else {
                FileHandle.standardError.write("视频帧没有像素缓冲\n".data(using: .utf8)!)
            }
            lastRawPts = CMTimeMaximum(lastRawPts, rawPts)
            lastOutPts = CMTimeMaximum(lastOutPts, pts)
        } else if type == .audio, let input = audioInput {
            if !firstAudio {
                firstAudio = true
                FileHandle.standardError.write("第一帧音频\n".data(using: .utf8)!)
            }
            guard pts >= sessionStart else { return }
            guard input.isReadyForMoreMediaData else { return }
            if !input.append(buffer) {
                FileHandle.standardError.write("音频写入失败\n".data(using: .utf8)!)
            }
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        FileHandle.standardError.write("stream 停止：\(error)\n".data(using: .utf8)!)
    }

    func setPaused(_ value: Bool) {
        lock.lock(); defer { lock.unlock() }
        guard !finished, value != paused else { return }
        paused = value
        if value {
            pauseAt = lastRawPts
            FileHandle.standardError.write("PAUSE\n".data(using: .utf8)!)
        } else {
            resumePending = true
            FileHandle.standardError.write("RESUME\n".data(using: .utf8)!)
        }
    }

    func finish(_ stream: SCStream) {
        lock.lock()
        if finished { lock.unlock(); return }
        finished = true
        lock.unlock()
        stream.stopCapture { _ in
            self.videoInput.markAsFinished()
            self.audioInput?.markAsFinished()
            self.writer.endSession(atSourceTime: self.lastOutPts)
            self.writer.finishWriting {
                if self.writer.status != .completed {
                    FileHandle.standardError.write(
                        "收尾失败：\(String(describing: self.writer.error))\n".data(using: .utf8)!
                    )
                    exit(4)
                }
                exit(0)
            }
        }
    }
}

func record(_ opts: Options) async -> (Recorder, SCStream) {
    // 选区：屏幕逻辑点（左上原点）。四个都不给就是整屏。
    let region: CGRect
    if let x = opts.x, let y = opts.y, let w = opts.w, let h = opts.h {
        region = CGRect(x: x, y: y, width: max(1, w), height: max(1, h))
    } else if opts.x == nil && opts.y == nil && opts.w == nil && opts.h == nil {
        region = CGDisplayBounds(CGMainDisplayID())
    } else {
        fatalError("选区参数要四个一起给")
    }

    let content: SCShareableContent
    do {
        content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: false)
    } catch {
        let text = String(describing: error)
        if text.contains("declined") || text.contains("denied") || text.contains("-3801") {
            die("NEED_PERMISSION", 2)
        }
        die("拿不到可录内容：\(error)", 4)
    }

    // 选中与选区交集最大的那块屏，再把全局逻辑点换成该屏的局部点。
    guard let display = content.displays.max(by: {
        intersectionArea($0.frame, region) < intersectionArea($1.frame, region)
    }) else {
        die("没有可录的显示器", 4)
    }

    let start: CGRect
    if opts.x == nil {
        start = display.frame
    } else {
        start = region.intersection(display.frame)
    }
    let local = CGRect(
        x: start.minX - display.frame.minX,
        y: start.minY - display.frame.minY,
        width: max(1, start.width),
        height: max(1, start.height)
    )
    // 物理像素 / 逻辑点：`SCDisplay.width` 是逻辑点，真实像素要问 CGDisplay，
    // 不然 Retina 屏会按 1× 录，画面糊一半。
    // `SCDisplay.width` / `CGDisplayPixelsWide` 在「缩放分辨率」模式下给的都是逻辑点，
    // 真实背板像素要读 CGDisplayMode 的 pixelWidth，否则 Retina 会按 1× 录。
    let mode = CGDisplayCopyDisplayMode(display.displayID)
    let pixelWide = CGFloat(mode?.pixelWidth ?? Int(display.frame.width))
    let pixelScale = pixelWide / max(1, display.frame.width)
    // 输出尺寸 = 选区物理像素 × 百分比；SCK 会按 width/height 采样缩放，
    // 所以画面只缩不裁，比例保持不变。宽高各取偶数，H.264 的偶数宏块约束。
    let rawW = Int(local.width * pixelScale) * opts.scale / 100
    let rawH = Int(local.height * pixelScale) * opts.scale / 100
    let pixelW = max(2, rawW / 2 * 2)
    let pixelH = max(2, rawH / 2 * 2)

    let config = SCStreamConfiguration()
    config.width = pixelW
    config.height = pixelH
    config.sourceRect = local
    config.minimumFrameInterval = CMTime(value: 1, timescale: opts.fps)
    config.showsCursor = true
    config.capturesAudio = opts.systemAudio
    config.sampleRate = 48000
    config.channelCount = 2
    config.excludesCurrentProcessAudio = true
    if opts.mic {
        if #available(macOS 15.0, *) {
            config.captureMicrophone = true
        } else {
            die("麦克风录制需要 macOS 15 以上", 4)
        }
    }

    // 不录自己的窗口：录屏时贴图、托盘面板留在屏幕上会糊进画面。
    let ownPid = ProcessInfo.processInfo.processIdentifier
    let ownWindows = content.windows.filter { $0.owningApplication?.processID == ownPid }
    let filter = SCContentFilter(display: display, excludingWindows: ownWindows)

    let url = URL(fileURLWithPath: opts.out)
    try? FileManager.default.removeItem(at: url)
    let fileType: AVFileType = url.pathExtension.lowercased() == "mov" ? .mov : .mp4
    let writer: AVAssetWriter
    do {
        writer = try AVAssetWriter(outputURL: url, fileType: fileType)
    } catch {
        die("建写入器失败：\(error)", 4)
    }

    let codec: AVVideoCodecType = opts.codec == "hevc" ? .hevc : .h264
    // 码率按像素面积给，≈ 0.2 bit/pixel/frame；上限 200 Mbps。
    // 录屏里大量文字和细线，HEVC 在同样码率下比 H.264 更干净。
    let bitrate = min(200_000_000, max(6_000_000, pixelW * pixelH * Int(opts.fps) * 20 / 100))
    var compression: [String: Any] = [
        AVVideoAverageBitRateKey: bitrate,
        AVVideoMaxKeyFrameIntervalKey: Int(opts.fps) * 2,
    ]
    if codec == .h264 {
        compression[AVVideoProfileLevelKey] = AVVideoProfileLevelH264HighAutoLevel
    }
    let videoSettings: [String: Any] = [
        AVVideoCodecKey: codec,
        AVVideoWidthKey: pixelW,
        AVVideoHeightKey: pixelH,
        AVVideoCompressionPropertiesKey: compression,
    ]
    let videoInput = AVAssetWriterInput(mediaType: .video, outputSettings: videoSettings)
    videoInput.expectsMediaDataInRealTime = true
    guard writer.canAdd(videoInput) else { die("写入器不接受视频轨", 4) }
    writer.add(videoInput)

    // adaptor 必须在 startWriting 之前建，写起来之后再建会抛异常。
    let adaptor = AVAssetWriterInputPixelBufferAdaptor(
        assetWriterInput: videoInput,
        sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: pixelW,
            kCVPixelBufferHeightKey as String: pixelH,
        ]
    )

    var audioInput: AVAssetWriterInput? = nil
    if opts.systemAudio || opts.mic {
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatMPEG4AAC,
            AVSampleRateKey: 48000,
            AVNumberOfChannelsKey: 2,
            AVEncoderBitRateKey: 160_000,
        ]
        let input = AVAssetWriterInput(mediaType: .audio, outputSettings: settings)
        input.expectsMediaDataInRealTime = true
        guard writer.canAdd(input) else { die("写入器不接受音频轨", 4) }
        writer.add(input)
        audioInput = input
    }

    guard writer.startWriting() else {
        die("startWriting 失败：\(String(describing: writer.error))", 4)
    }

    let recorder = Recorder(writer: writer, video: videoInput, audio: audioInput, adaptor: adaptor)
    let stream = SCStream(filter: filter, configuration: config, delegate: recorder)
    do {
        try stream.addStreamOutput(recorder, type: .screen,
                                   sampleHandlerQueue: DispatchQueue(label: "fraqon.cap.video"))
        if opts.systemAudio || opts.mic {
            try stream.addStreamOutput(recorder, type: .audio,
                                       sampleHandlerQueue: DispatchQueue(label: "fraqon.cap.audio"))
        }
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
            stream.startCapture { error in
                if let error { cont.resume(throwing: error) } else { cont.resume() }
            }
        }
    } catch {
        die("开始录制失败：\(error)", 4)
    }

    FileHandle.standardError.write(
        "RECORDING \(url.path) \(pixelW)x\(pixelH) scale=\(pixelScale) src=\(local.width)x\(local.height)\n"
            .data(using: .utf8)!
    )
    return (recorder, stream)
}

let opts = parse(CommandLine.arguments)
let (recorder, stream) = await record(opts)
// 停止靠「哨兵文件」：上层 touch <out>.stop 即可。
// 不走信号是因为 helper 常被当成后台进程启动，SIGINT 的处置不可靠。
let stopPath = opts.out + ".stop"
let pausePath = opts.out + ".pause"
try? FileManager.default.removeItem(atPath: stopPath)
try? FileManager.default.removeItem(atPath: pausePath)
var wasPaused = false
while !FileManager.default.fileExists(atPath: stopPath) {
    let paused = FileManager.default.fileExists(atPath: pausePath)
    if paused != wasPaused {
        recorder.setPaused(paused)
        wasPaused = paused
    }
    try? await Task.sleep(nanoseconds: 50_000_000)
}
try? FileManager.default.removeItem(atPath: stopPath)
try? FileManager.default.removeItem(atPath: pausePath)
recorder.setPaused(false)
recorder.finish(stream)
// finish 里收尾完会 exit(0)；这里多等一会儿再兜底退出。
try? await Task.sleep(nanoseconds: 8_000_000_000)
exit(4)
