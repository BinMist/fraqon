// 多屏验证用：在指定位置开一块黑白棋盘浮窗，给对齐探针当靶子。
// 和内置 2x 屏拼成混合缩放。改宽高/坐标直接改下面的常量。

import AppKit

// 在指定屏幕区域画一块高对比花纹窗，给多屏对齐探针当靶子。
let app = NSApplication.shared
app.setActivationPolicy(.accessory)

let rect = CGRect(x: 1600, y: 120, width: 280, height: 220)  // CG 坐标（点在屏幕空间）
let mainH = NSScreen.screens[0].frame.height
let winFrame = CGRect(x: rect.minX, y: mainH - rect.maxY, width: rect.width, height: rect.height)

let win = NSWindow(contentRect: winFrame, styleMask: [.borderless], backing: .buffered, defer: false)
win.isOpaque = true
win.backgroundColor = .black
win.level = .floating
win.ignoresMouseEvents = true

class Canvas: NSView {
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        let ctx = NSGraphicsContext.current!.cgContext
        for row in 0..<11 {
            for col in 0..<14 {
                let on = (row + col) % 2 == 0
                ctx.setFillColor(on ? NSColor.white.cgColor : NSColor.black.cgColor)
                ctx.fill(CGRect(x: CGFloat(col) * 20, y: CGFloat(row) * 20, width: 20, height: 20))
            }
        }
        ctx.setFillColor(NSColor.red.cgColor)
        ctx.fill(CGRect(x: 0, y: 0, width: 6, height: 6))
    }
}
win.contentView = Canvas(frame: CGRect(origin: .zero, size: winFrame.size))
win.orderFrontRegardless()
print("靶窗 frame=\(winFrame)")
app.run()
