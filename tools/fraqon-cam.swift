// 录屏增强 helper：摄像头浮窗 + 鼠标点击涟漪。
//
// 为什么单独起一个进程：Fraqon 录屏时会把「本进程的窗口」从 SCK 过滤器里排除，
// 防贴图/托盘糊进画面。摄像头和点击动画必须在另一个进程里画，才会被录进去。
//
// 用法：
//   fraqon-cam --stop /tmp/a.mp4.cam.stop [--camera 1] [--clicks 1]
//              [--x 100 --y 100 --w 800 --h 600]
// `--x/--y/--w/--h` 是录制区域的全局逻辑点（左上原点），用来把摄像头放在右下角。

import AppKit
import AVFoundation
import Foundation

struct Options {
    var stop = ""
    var camera = false
    var clicks = false
    var x: Double? = nil
    var y: Double? = nil
    var w: Double? = nil
    var h: Double? = nil
}

func log(_ text: String) {
    FileHandle.standardError.write((text + "\n").data(using: .utf8)!)
}

func die(_ text: String, _ code: Int32) -> Never {
    log(text)
    exit(code)
}

func parse(_ args: [String]) -> Options {
    var o = Options()
    var i = 1
    while i < args.count {
        let key = args[i]
        let value = i + 1 < args.count ? args[i + 1] : ""
        switch key {
        case "--stop": o.stop = value; i += 2
        case "--camera": o.camera = (value == "1" || value == "true"); i += 2
        case "--clicks": o.clicks = (value == "1" || value == "true"); i += 2
        case "--x": o.x = Double(value); i += 2
        case "--y": o.y = Double(value); i += 2
        case "--w": o.w = Double(value); i += 2
        case "--h": o.h = Double(value); i += 2
        default: die("未知参数 \(key)", 3)
        }
    }
    if o.stop.isEmpty { die("缺少 --stop", 3) }
    return o
}

final class RippleView: NSView {
    struct Ripple {
        let at: NSPoint
        let start: TimeInterval
    }

    var screenOrigin = NSPoint.zero
    var ripples: [Ripple] = []

    override var isOpaque: Bool { false }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        let now = ProcessInfo.processInfo.systemUptime
        ripples.removeAll { now - $0.start > 0.5 }
        for ripple in ripples {
            let t = max(0, min(1, (now - ripple.start) / 0.5))
            let radius = 11.0 + 20.0 * t
            let alpha = (1.0 - t) * 0.9

            let ring = NSBezierPath(ovalIn: NSRect(x: ripple.at.x - radius, y: ripple.at.y - radius, width: radius * 2, height: radius * 2))
            ring.lineWidth = 2.5
            NSColor(calibratedWhite: 1.0, alpha: alpha).setStroke()
            ring.stroke()

            // 内圈用深色，白底和深色界面都能看清。
            let inner = NSBezierPath(ovalIn: NSRect(x: ripple.at.x - 7, y: ripple.at.y - 7, width: 14, height: 14))
            inner.lineWidth = 3
            NSColor(calibratedWhite: 0.05, alpha: alpha * 0.75).setStroke()
            inner.stroke()
        }
    }

    func addRipple(_ global: NSPoint) {
        let local = NSPoint(x: global.x - screenOrigin.x, y: global.y - screenOrigin.y)
        guard bounds.contains(local) else { return }
        ripples.append(Ripple(at: local, start: ProcessInfo.processInfo.systemUptime))
        needsDisplay = true
    }

    func tick() {
        if !ripples.isEmpty { needsDisplay = true }
    }
}

final class CamController: NSObject {
    let options: Options
    var cameraWindow: NSWindow?
    var session: AVCaptureSession?
    var directives: NSKeyValueObservation?
    var clickWindows: [NSWindow] = []
    var clickViews: [RippleView] = []
    var clickMonitor: Any?

    init(_ options: Options) {
        self.options = options
    }

    func start() {
        if options.camera { setupCamera() }
        if options.clicks { setupClicks() }
        Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
            guard let self else { return }
            if FileManager.default.fileExists(atPath: self.options.stop) {
                self.shutdown()
            }
            let now = ProcessInfo.processInfo.systemUptime
            _ = now
            for view in self.clickViews { view.tick() }
        }
    }

    func shutdown() {
        session?.stopRunning()
        cameraWindow?.orderOut(nil)
        for window in clickWindows { window.orderOut(nil) }
        if let monitor = clickMonitor { NSEvent.removeMonitor(monitor) }
        log("CAM_STOP")
        NSApp.terminate(nil)
        exit(0)
    }

    // MARK: - 摄像头

    func setupCamera() {
        AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
            DispatchQueue.main.async {
                guard let self else { return }
                if !granted {
                    log("摄像头权限被拒绝，浮窗跳过")
                    return
                }
                self.startCamera()
            }
        }
    }

    func startCamera() {
        guard let device = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: device)
        else {
            log("没有可用摄像头")
            return
        }
        let session = AVCaptureSession()
        session.sessionPreset = .high
        guard session.canAddInput(input) else {
            log("摄像头输入加不进去")
            return
        }
        session.addInput(input)
        self.session = session

        let size = 188.0
        let frame = cameraFrame(size: size)
        let window = NSWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isOpaque = false
        window.backgroundColor = .clear
        window.hasShadow = true
        window.level = .floating
        window.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle]
        window.isMovableByWindowBackground = true
        window.isReleasedWhenClosed = false

        let container = NSView(frame: NSRect(x: 0, y: 0, width: size, height: size))
        container.wantsLayer = true
        container.layer?.cornerRadius = size / 2
        container.layer?.masksToBounds = true
        container.layer?.borderWidth = 3
        container.layer?.borderColor = NSColor(calibratedWhite: 1.0, alpha: 0.92).cgColor
        container.layer?.backgroundColor = NSColor.black.cgColor

        let preview = AVCaptureVideoPreviewLayer(session: session)
        preview.frame = container.bounds
        preview.videoGravity = .resizeAspectFill
        preview.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        container.layer?.addSublayer(preview)

        window.contentView = container
        window.orderFrontRegardless()
        cameraWindow = window

        DispatchQueue.global(qos: .userInitiated).async {
            session.startRunning()
        }
        log("CAM_WINDOW \(Int(frame.minX)),\(Int(frame.minY)) \(Int(size))x\(Int(size))")
    }

    func cameraFrame(size: Double) -> NSRect {
        let margin = 24.0
        let primary = NSScreen.screens.first(where: { $0.frame.origin == .zero }) ?? NSScreen.main
        let primaryH = primary?.frame.height ?? 0
        if let x = options.x, let y = options.y, let w = options.w, let h = options.h {
            let topLeftX = x + w - size - margin
            let topLeftY = y + h - size - margin
            return NSRect(x: topLeftX, y: primaryH - topLeftY - size, width: size, height: size)
        }
        if let screen = NSScreen.main {
            return NSRect(
                x: screen.frame.maxX - size - margin,
                y: screen.frame.minY + margin,
                width: size,
                height: size
            )
        }
        return NSRect(x: 24, y: primaryH - size - 24, width: size, height: size)
    }

    // MARK: - 点击涟漪

    func setupClicks() {
        for screen in NSScreen.screens {
            let frame = screen.frame
            let window = NSWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isOpaque = false
            window.backgroundColor = .clear
            window.hasShadow = false
            window.level = .floating
            window.ignoresMouseEvents = true
            window.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle]
            window.isReleasedWhenClosed = false
            let view = RippleView(frame: NSRect(origin: .zero, size: frame.size))
            view.screenOrigin = frame.origin
            window.contentView = view
            window.orderFrontRegardless()
            clickWindows.append(window)
            clickViews.append(view)
        }
        clickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
            guard let self else { return }
            let at = NSEvent.mouseLocation
            for view in self.clickViews { view.addRipple(at) }
        }
        log("CLICK_OVERLAY \(clickWindows.count) screens")
    }
}

let options = parse(CommandLine.arguments)
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let controller = CamController(options)
controller.start()
app.run()
