// 翻译工具：第一行是要翻的文本，第二行是目标语言（BCP-47）。
// 源语言用 NaturalLanguage 自动判断；语言包没装会明确报错，
// 让上层提示用户去「系统设置 → 通用 → 语言与地区 → 翻译语言」下载。
import Foundation
import NaturalLanguage
import Translation

let args = CommandLine.arguments
guard args.count >= 2 else {
    FileHandle.standardError.write(Data("usage: fraqon-tr <text> [target]\n".utf8)); exit(2)
}
let text = args[1]
let target = args.count >= 3 ? args[2] : "zh-Hans"

let recognizer = NLLanguageRecognizer()
recognizer.processString(text)
let detected = recognizer.dominantLanguage?.rawValue ?? "en"
let source = detected.hasPrefix("zh") ? "zh-Hans" : detected
if source == target {
    print(text)
    exit(0)
}

@available(macOS 15.0, *)
func run() async {
    let session = TranslationSession(
        installedSource: .init(identifier: source),
        target: .init(identifier: target)
    )
    do {
        let resp = try await session.translate(text)
        print(resp.targetText)
    } catch {
        FileHandle.standardError.write(Data("TRANSLATE_NOT_INSTALLED \(error)\n".utf8))
        exit(5)
    }
}
if #available(macOS 15.0, *) { await run() } else { print("TRANSLATE_UNSUPPORTED"); exit(6) }
