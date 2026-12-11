// 给单个文件（这里是 .dmg）设置 Finder 自定义图标。
//
// 卷图标（.VolumeIcon.icns + kHasCustomIcon）只决定「挂载后的卷」长什么样；
// Finder 里那个 .dmg 文件本身的图标属于文件自己的 Finder Info + 资源分叉，
// 必须用 NSWorkspace 写一次，否则永远是系统默认的白色磁盘。
import AppKit
import Foundation

let args = CommandLine.arguments
guard args.count >= 3 else {
    FileHandle.standardError.write("用法: set-file-icon.swift <icon.png> <target-file>\n".data(using: .utf8)!)
    exit(2)
}
let iconPath = args[1]
let targetPath = args[2]
guard let icon = NSImage(contentsOfFile: iconPath) else {
    FileHandle.standardError.write("读不到图标: \(iconPath)\n".data(using: .utf8)!)
    exit(1)
}
guard FileManager.default.fileExists(atPath: targetPath) else {
    FileHandle.standardError.write("目标文件不存在: \(targetPath)\n".data(using: .utf8)!)
    exit(1)
}
if !NSWorkspace.shared.setIcon(icon, forFile: targetPath, options: []) {
    FileHandle.standardError.write("写图标失败: \(targetPath)\n".data(using: .utf8)!)
    exit(1)
}
print("icon set: \(targetPath)")
