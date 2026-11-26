// One-off research prototype for `.scratch/standin-controls/research.md`.
//
// It is NOT product code. It answers two questions with a real macOS 27 run:
//   1. Does AXPress on a standard window's traffic-light buttons still work
//      after the window is parked entirely off-screen?
//   2. Does an NSVisualEffectView with `.withinWindow` + a gradient `maskImage`
//      blur the window's own snapshot content and fade to clear?
//
// Run inside the shared desktop test lock:
//   ./scripts/desktop-test-lock swift .scratch/standin-controls/prototype/standin_controls_probe.swift --visual
//   ./scripts/desktop-test-lock swift .scratch/standin-controls/prototype/standin_controls_probe.swift --ax
//
// `--visual` keeps a window on screen for ~8s and prints its window number so
// an external `screencapture -x -l <number>` can capture the composited blur.
// `--ax` parks the window off-screen and presses the three AX buttons.

import AppKit
import ApplicationServices

func log(_ message: String) {
    print(message)
    fflush(stdout)
}

func after(_ seconds: Double, _ block: @escaping () -> Void) {
    DispatchQueue.main.asyncAfter(deadline: .now() + seconds, execute: block)
}

func axAttribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    let error = AXUIElementCopyAttributeValue(element, name as CFString, &value)
    if error != .success {
        return nil
    }
    return value
}

func axString(_ element: AXUIElement, _ name: String) -> String? {
    axAttribute(element, name) as? String
}

func axBool(_ element: AXUIElement, _ name: String) -> Bool? {
    axAttribute(element, name) as? Bool
}

func axPoint(_ element: AXUIElement, _ name: String) -> CGPoint? {
    guard let value = axAttribute(element, name), CFGetTypeID(value) == AXValueGetTypeID() else {
        return nil
    }
    var point = CGPoint.zero
    guard AXValueGetValue(value as! AXValue, .cgPoint, &point) else { return nil }
    return point
}

func axSize(_ element: AXUIElement, _ name: String) -> CGSize? {
    guard let value = axAttribute(element, name), CFGetTypeID(value) == AXValueGetTypeID() else {
        return nil
    }
    var size = CGSize.zero
    guard AXValueGetValue(value as! AXValue, .cgSize, &size) else { return nil }
    return size
}

func axSetPoint(_ element: AXUIElement, _ name: String, _ point: CGPoint) -> AXError {
    var point = point
    guard let value = AXValueCreate(.cgPoint, &point) else { return .failure }
    return AXUIElementSetAttributeValue(element, name as CFString, value)
}

func axSetBool(_ element: AXUIElement, _ name: String, _ flag: Bool) -> AXError {
    AXUIElementSetAttributeValue(element, name as CFString, flag as CFBoolean)
}

func axPress(_ element: AXUIElement) -> AXError {
    AXUIElementPerformAction(element, kAXPressAction as CFString)
}

func firstAXWindow(pid: pid_t) -> AXUIElement? {
    let app = AXUIElementCreateApplication(pid)
    guard let windows = axAttribute(app, kAXWindowsAttribute) as? [AXUIElement] else {
        return nil
    }
    return windows.first
}

func describeButton(_ window: AXUIElement, _ attribute: String) -> String {
    guard let value = axAttribute(window, attribute) else {
        return "\(attribute)=<absent>"
    }
    guard CFGetTypeID(value) == AXUIElementGetTypeID() else {
        return "\(attribute)=<not-an-element>"
    }
    let button = value as! AXUIElement
    let enabled = axBool(button, kAXEnabledAttribute).map(String.init) ?? "?"
    let title = axString(button, kAXTitleAttribute) ?? ""
    var names: CFArray?
    let actionError = AXUIElementCopyActionNames(button, &names)
    let actions = (names as? [String]) ?? []
    return "\(attribute)=<element enabled=\(enabled) title=\(title) actionError=\(actionError.rawValue) actions=\(actions)>"
}

/// A 2D alpha ramp: strongest at the top-left, zero at the right and bottom
/// edges. Generated at 64x32 and stretched by AppKit, matching Apple's advice
/// to use the smallest mask image possible.
func fadeImage(color: NSColor, maxAlpha: CGFloat) -> NSImage {
    let width = 64
    let height = 32
    let space = CGColorSpaceCreateDeviceRGB()
    guard let context = CGContext(
        data: nil,
        width: width,
        height: height,
        bitsPerComponent: 8,
        bytesPerRow: 0,
        space: space,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else { fatalError("context") }
    let rgb = color.usingColorSpace(.sRGB) ?? NSColor.white
    for y in 0..<height {
        for x in 0..<width {
            let fx = 1.0 - CGFloat(x) / CGFloat(width - 1)
            let fy = CGFloat(y) / CGFloat(height - 1)
            let alpha = maxAlpha * fx.squareRoot() * fy.squareRoot()
            context.setFillColor(CGColor(
                red: rgb.redComponent,
                green: rgb.greenComponent,
                blue: rgb.blueComponent,
                alpha: alpha
            ))
            context.fill(CGRect(x: x, y: y, width: 1, height: 1))
        }
    }
    guard let cgImage = context.makeImage() else { fatalError("image") }
    return NSImage(cgImage: cgImage, size: NSSize(width: width, height: height))
}

/// Downsample a crop and hand it back at the crop's size; stretching it in an
/// image view restores the size with bilinear smoothing, which is a cheap blur.
func blurredCrop(_ image: NSImage, crop: NSRect, downscale: CGFloat) -> NSImage {
    let smallSize = NSSize(width: crop.width / downscale, height: crop.height / downscale)
    let small = NSImage(size: smallSize)
    small.lockFocus()
    NSGraphicsContext.current?.imageInterpolation = .high
    image.draw(
        in: NSRect(origin: .zero, size: smallSize),
        from: crop,
        operation: .copy,
        fraction: 1.0
    )
    small.unlockFocus()
    return small
}

/// A high-frequency "snapshot": a fake traffic-light cluster plus fine text and
/// stripes so blur is obvious in a screenshot.
func snapshotImage(size: NSSize) -> NSImage {
    let image = NSImage(size: size)
    image.lockFocus()
    NSColor(calibratedWhite: 0.92, alpha: 1.0).setFill()
    NSRect(origin: .zero, size: size).fill()

    let colors: [NSColor] = [.systemRed, .systemYellow, .systemGreen]
    for (index, color) in colors.enumerated() {
        let rect = NSRect(x: 14 + CGFloat(index) * 20, y: size.height - 26, width: 12, height: 12)
        color.setFill()
        NSBezierPath(ovalIn: rect).fill()
    }

    let text = "TRAFFIC LIGHTS 0123456789 — the quick brown fox jumps over the lazy dog"
    let attributes: [NSAttributedString.Key: Any] = [
        .font: NSFont.monospacedSystemFont(ofSize: 10, weight: .regular),
        .foregroundColor: NSColor.black,
    ]
    for line in 0..<8 {
        text.draw(
            at: NSPoint(x: 8, y: size.height - 58 - CGFloat(line) * 16),
            withAttributes: attributes
        )
    }
    NSColor.black.setStroke()
    for x in stride(from: 8.0, to: size.width - 8, by: 6.0) {
        let path = NSBezierPath()
        path.move(to: NSPoint(x: x, y: 8))
        path.line(to: NSPoint(x: x, y: size.height - 70))
        path.lineWidth = 1
        path.stroke()
    }
    image.unlockFocus()
    return image
}

/// A standard titled window normally constrains its frame so a titlebar sliver
/// stays on screen. Spool parks real windows at `screen - 1pt`; this subclass
/// lets the prototype reproduce that exact fully-off-screen position so the AX
/// press is tested with the traffic lights entirely outside the display.
final class UnconstrainedWindow: NSWindow {
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
        frameRect
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    var window: NSWindow!
    let mode: String

    init(mode: String) {
        self.mode = mode
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        let frame = NSRect(x: 120, y: 160, width: 520, height: 340)
        window = UnconstrainedWindow(
            contentRect: frame,
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.title = "Spool stand-in controls prototype"
        window.isReleasedWhenClosed = false

        let content = NSView(frame: NSRect(origin: .zero, size: frame.size))
        content.wantsLayer = true

        let snapshot = NSImageView(frame: content.bounds)
        snapshot.imageScaling = .scaleAxesIndependently
        snapshot.image = snapshotImage(size: content.bounds.size)
        content.addSubview(snapshot)

        // Band A: blur material + a dark veil, both faded with the same 2D
        // alpha ramp. The veil is what actually hides baked-in coloured pixels;
        // the material alone is too translucent.
        let bandFrame = NSRect(x: 0, y: content.bounds.height - 96, width: 260, height: 96)
        let band = NSVisualEffectView(frame: bandFrame)
        band.material = .underWindowBackground
        band.blendingMode = .withinWindow
        band.state = .active
        band.maskImage = fadeImage(color: .white, maxAlpha: 1.0)
        content.addSubview(band)

        let veil = NSImageView(frame: bandFrame)
        veil.imageScaling = .scaleAxesIndependently
        veil.image = fadeImage(color: .black, maxAlpha: 0.85)
        content.addSubview(veil)

        // Band B: a downsampled crop of the same snapshot, stretched back up
        // (a cheap blur) and faded with a CAGradientLayer mask. This shows a
        // blurred version of the exact pixels underneath, so the baked-in
        // lights become an indistinct smear instead of recognisable circles.
        let blurFrame = NSRect(x: 280, y: content.bounds.height - 80, width: 260, height: 80)
        let blurView = NSImageView(frame: blurFrame)
        blurView.imageScaling = .scaleAxesIndependently
        blurView.image = blurredCrop(
            snapshot.image!,
            crop: NSRect(x: 0, y: content.bounds.height - 80, width: 260, height: 80),
            downscale: 16
        )
        blurView.wantsLayer = true
        let gradient = CAGradientLayer()
        gradient.frame = blurView.bounds
        gradient.colors = [
            NSColor.white.cgColor,
            NSColor.white.withAlphaComponent(0.0).cgColor,
        ]
        gradient.startPoint = CGPoint(x: 0.0, y: 1.0)
        gradient.endPoint = CGPoint(x: 1.0, y: 0.0)
        blurView.layer?.mask = gradient
        content.addSubview(blurView)

        let blurVeil = NSImageView(frame: blurFrame)
        blurVeil.imageScaling = .scaleAxesIndependently
        blurVeil.image = fadeImage(color: .black, maxAlpha: 0.45)
        content.addSubview(blurVeil)

        window.contentView = content
        window.center()
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)

        log("probe mode=\(mode) pid=\(getpid()) windowNumber=\(window.windowNumber)")
        log("screen=\(NSScreen.main?.frame ?? .zero)")

        after(0.8) { [weak self] in
            self?.captureAndDescribe()
        }

        if mode == "ax" {
            after(1.6) { [weak self] in self?.runAXSequence() }
        } else {
            after(9.0) { NSApp.terminate(nil) }
        }
    }

    func captureAndDescribe() {
        guard let axWindow = firstAXWindow(pid: getpid()) else {
            log("AX: no AX window found")
            return
        }
        log("AX frame=\(String(describing: axPoint(axWindow, kAXPositionAttribute))) size=\(String(describing: axSize(axWindow, kAXSizeAttribute)))")
        for attribute in [
            kAXCloseButtonAttribute,
            kAXMinimizeButtonAttribute,
            kAXZoomButtonAttribute,
            kAXFullScreenButtonAttribute,
        ] {
            log("AX \(describeButton(axWindow, attribute))")
        }
        log("AX minimized=\(String(describing: axBool(axWindow, kAXMinimizedAttribute))) fullScreen=\(String(describing: axBool(axWindow, "AXFullScreen")))")
        log("VISUAL: capture window number \(window.windowNumber) now")
    }

    func runAXSequence() {
        guard let axWindow = firstAXWindow(pid: getpid()) else {
            log("AX: no window for sequence")
            NSApp.terminate(nil)
            return
        }
        let screen = NSScreen.main?.frame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        // Spool's offscreen anchor keeps 1pt of the window at the bottom-right
        // of the display (engine coordinates use a top-left origin). In AppKit
        // bottom-left coordinates that is x = maxX - 1, y = -height + 1, which
        // leaves only the window's top-left corner pixels on screen; the
        // traffic lights sit 9..69pt right and 9..23pt below that corner, fully
        // outside the display.
        let parked = CGPoint(x: screen.maxX - 1.0, y: screen.minY - window.frame.height + 1.0)
        let parkError = axSetPoint(axWindow, kAXPositionAttribute, parked)
        log("AX park error=\(parkError.rawValue) readback=\(String(describing: axPoint(axWindow, kAXPositionAttribute)))")
        log("AX appActiveBeforeDeactivate=\(NSApp.isActive)")
        // This did not actually deactivate the app on macOS 27 in this harness;
        // the logs record the observed isActive so the evidence is not
        // over-claimed.
        NSApp.deactivate()

        after(0.6) {
            log("AX appActiveAfterDeactivate=\(NSApp.isActive)")
            log("AX --- minimize on parked window (app Active=\(NSApp.isActive)) ---")
            if let minimize = axAttribute(axWindow, kAXMinimizeButtonAttribute) {
                let error = axPress(minimize as! AXUIElement)
                log("AX press minimize error=\(error.rawValue)")
            } else {
                log("AX minimize button absent")
            }
            after(1.0) {
                log("AX after minimize: minimized=\(String(describing: axBool(axWindow, kAXMinimizedAttribute))) frame=\(String(describing: axPoint(axWindow, kAXPositionAttribute)))")
                let restore = axSetBool(axWindow, kAXMinimizedAttribute, false)
                log("AX deminiaturize error=\(restore.rawValue)")
                after(1.0) {
                    self.stepFullscreen(axWindow)
                }
            }
        }
    }

    func stepFullscreen(_ axWindow: AXUIElement) {
        log("AX --- fullscreen on parked window ---")
        // Deminiaturize may have moved the window; re-park it fully off-screen
        // so this step is tested under the same condition as minimize.
        let screen = NSScreen.main?.frame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let parked = CGPoint(x: screen.maxX - 1.0, y: screen.minY - window.frame.height + 1.0)
        let repark = axSetPoint(axWindow, kAXPositionAttribute, parked)
        log("AX repark error=\(repark.rawValue) readback=\(String(describing: axPoint(axWindow, kAXPositionAttribute)))")
        after(0.4) {
            guard let fullScreenButton = axAttribute(axWindow, kAXFullScreenButtonAttribute) else {
                log("AX fullscreen button absent")
                self.stepClose(axWindow)
                return
            }
            log("AX pre-fullscreen frame=\(String(describing: axPoint(axWindow, kAXPositionAttribute)))")
            let error = axPress(fullScreenButton as! AXUIElement)
            log("AX press fullscreen error=\(error.rawValue)")
            after(2.5) {
                log("AX after fullscreen: fullScreen=\(String(describing: axBool(axWindow, "AXFullScreen"))) frame=\(String(describing: axPoint(axWindow, kAXPositionAttribute))) size=\(String(describing: axSize(axWindow, kAXSizeAttribute)))")
                if let button = axAttribute(axWindow, kAXFullScreenButtonAttribute) {
                    let exit = axPress(button as! AXUIElement)
                    log("AX press exit-fullscreen error=\(exit.rawValue)")
                }
                after(2.0) {
                    log("AX after exit: fullScreen=\(String(describing: axBool(axWindow, "AXFullScreen"))) frame=\(String(describing: axPoint(axWindow, kAXPositionAttribute))) size=\(String(describing: axSize(axWindow, kAXSizeAttribute)))")
                    self.stepClose(axWindow)
                }
            }
        }
    }

    func stepClose(_ axWindow: AXUIElement) {
        log("AX --- close on parked window ---")
        // Exit-fullscreen returned the window on screen; park it fully
        // off-screen again so the close press is also tested there.
        let screen = NSScreen.main?.frame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let parked = CGPoint(x: screen.maxX - 1.0, y: screen.minY - window.frame.height + 1.0)
        let repark = axSetPoint(axWindow, kAXPositionAttribute, parked)
        log("AX close repark error=\(repark.rawValue) readback=\(String(describing: axPoint(axWindow, kAXPositionAttribute)))")
        after(0.4) {
            guard let close = axAttribute(axWindow, kAXCloseButtonAttribute) else {
                log("AX close button absent")
                NSApp.terminate(nil)
                return
            }
            log("AX pre-close frame=\(String(describing: axPoint(axWindow, kAXPositionAttribute)))")
            let error = axPress(close as! AXUIElement)
            log("AX press close error=\(error.rawValue)")
            after(1.5) {
                let remaining = (axAttribute(AXUIElementCreateApplication(getpid()), kAXWindowsAttribute) as? [AXUIElement])?.count ?? -1
                log("AX after close: window count=\(remaining)")
                NSApp.terminate(nil)
            }
        }
    }
}

let mode = CommandLine.arguments.contains("--ax") ? "ax" : "visual"
let app = NSApplication.shared
let delegate = AppDelegate(mode: mode)
app.delegate = delegate
app.run()
