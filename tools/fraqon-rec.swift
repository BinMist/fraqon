// 录音工具：按 Ctrl-C（SIGINT）停，落一个 m4a。
// AVAudioRecorder 只在 app 里有 runloop 才好用，命令行这里自己转 runloop。
import AVFoundation
import Foundation

let args = CommandLine.arguments
guard args.count >= 2 else { FileHandle.standardError.write(Data("usage: fraqon-rec <out.m4a>\n".utf8)); exit(2) }
let url = URL(fileURLWithPath: args[1])
let settings: [String: Any] = [
    AVFormatIDKey: kAudioFormatMPEG4AAC,
    AVSampleRateKey: 44100.0,
    AVNumberOfChannelsKey: 1,
    AVEncoderAudioQualityKey: AVAudioQuality.high.rawValue,
]
do {
    let rec = try AVAudioRecorder(url: url, settings: settings)
    guard rec.record() else { FileHandle.standardError.write(Data("麦克风打不开\n".utf8)); exit(3) }
    signal(SIGINT) { _ in }
    signal(SIGTERM) { _ in }
    var stopped = false
    let source = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
    source.setEventHandler { stopped = true; CFRunLoopStop(CFRunLoopGetMain()) }
    source.resume()
    let source2 = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
    source2.setEventHandler { stopped = true; CFRunLoopStop(CFRunLoopGetMain()) }
    source2.resume()
    CFRunLoopRun()
    rec.stop()
    _ = stopped
    exit(0)
} catch {
    FileHandle.standardError.write(Data("录音失败：\(error)\n".utf8)); exit(4)
}
