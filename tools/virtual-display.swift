// 多屏验证用：借助 CoreGraphics 的 CGVirtualDisplay 造一块 1x 屏，
// 和内置 2x 屏拼成混合缩放。改宽高/坐标直接改下面的常量。

import Foundation
import CoreGraphics
import AppKit
import ObjectiveC

func cls(_ n: String) -> AnyClass? { NSClassFromString(n) }
func host(_ c: AnyClass) -> NSObject {
    (c as AnyObject).perform(NSSelectorFromString("alloc"))!.takeUnretainedValue() as! NSObject
}

typealias SetObj = @convention(c) (AnyObject, Selector, AnyObject) -> Void
typealias SetInt = @convention(c) (AnyObject, Selector, Int) -> Void
typealias SetDbl = @convention(c) (AnyObject, Selector, Double) -> Void
typealias SetSize = @convention(c) (AnyObject, Selector, CGSize) -> Void
typealias SetPoint = @convention(c) (AnyObject, Selector, CGPoint) -> Void
typealias Init1 = @convention(c) (AnyObject, Selector, AnyObject) -> AnyObject
typealias Init3 = @convention(c) (AnyObject, Selector, Int, Int, Double) -> AnyObject

func imp<T>(_ c: AnyClass, _ n: String, _ t: T.Type) -> T {
    unsafeBitCast(class_getMethodImplementation(c, NSSelectorFromString(n)), to: T.self)
}

guard let dCls = cls("CGVirtualDisplayDescriptor"), let sCls = cls("CGVirtualDisplaySettings"),
      let mCls = cls("CGVirtualDisplayMode"), let vCls = cls("CGVirtualDisplay") else { print("缺类"); exit(1) }

let desc = host(dCls).perform(NSSelectorFromString("init"))!.takeUnretainedValue() as AnyObject
imp(dCls, "setQueue:", SetObj.self)(desc, NSSelectorFromString("setQueue:"), DispatchQueue.main)
imp(dCls, "setName:", SetObj.self)(desc, NSSelectorFromString("setName:"), "Fraqon Test" as NSString)
imp(dCls, "setSerialNumber:", SetInt.self)(desc, NSSelectorFromString("setSerialNumber:"), 0x9abc)
imp(dCls, "setVendorID:", SetInt.self)(desc, NSSelectorFromString("setVendorID:"), 0x1234)
imp(dCls, "setProductID:", SetInt.self)(desc, NSSelectorFromString("setProductID:"), 0x5678)
imp(dCls, "setMaxPixelsWide:", SetInt.self)(desc, NSSelectorFromString("setMaxPixelsWide:"), 1920)
imp(dCls, "setMaxPixelsHigh:", SetInt.self)(desc, NSSelectorFromString("setMaxPixelsHigh:"), 1080)
imp(dCls, "setSizeInMillimeters:", SetSize.self)(desc, NSSelectorFromString("setSizeInMillimeters:"), CGSize(width: 520, height: 320))
imp(dCls, "setRedPrimary:", SetPoint.self)(desc, NSSelectorFromString("setRedPrimary:"), CGPoint(x: 0.64, y: 0.33))
imp(dCls, "setGreenPrimary:", SetPoint.self)(desc, NSSelectorFromString("setGreenPrimary:"), CGPoint(x: 0.30, y: 0.60))
imp(dCls, "setBluePrimary:", SetPoint.self)(desc, NSSelectorFromString("setBluePrimary:"), CGPoint(x: 0.15, y: 0.06))
imp(dCls, "setWhitePoint:", SetPoint.self)(desc, NSSelectorFromString("setWhitePoint:"), CGPoint(x: 0.3127, y: 0.329))

let vdHost = host(vCls)
let makeDisplay = imp(vCls, "initWithDescriptor:", Init1.self)
let display = makeDisplay(vdHost, NSSelectorFromString("initWithDescriptor:"), desc)

let modeHost = host(mCls)
let makeMode = imp(mCls, "initWithWidth:height:refreshRate:", Init3.self)
let mode = makeMode(modeHost, NSSelectorFromString("initWithWidth:height:refreshRate:"), 1920, 1080, 60)

let settings = host(sCls).perform(NSSelectorFromString("init"))!.takeUnretainedValue() as AnyObject
imp(sCls, "setHiDPI:", SetInt.self)(settings, NSSelectorFromString("setHiDPI:"), 0)
imp(sCls, "setModes:", SetObj.self)(settings, NSSelectorFromString("setModes:"), [mode] as NSArray)

let apply = imp(vCls, "applySettings:", SetObj.self)
apply(display, NSSelectorFromString("applySettings:"), settings)
print("虚拟屏已应用；displayID = \(display.value(forKey: "displayID") ?? "?")")

_ = NSApplication.shared
RunLoop.main.run(until: Date().addingTimeInterval(1800))
