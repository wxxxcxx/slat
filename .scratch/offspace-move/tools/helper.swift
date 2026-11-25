import AppKit
import Foundation

let logPath = "/tmp/offspace-move/helper-events.log"
let statePath = "/tmp/offspace-move/helper-state.json"
let iso = ISO8601DateFormatter()

func log(_ event: String, _ window: NSWindow?) {
    let line: String
    if let w = window {
        let f = w.frame
        line = "\(iso.string(from: Date())) event=\(event) wid=\(w.windowNumber) frame=(\(f.origin.x),\(f.origin.y),\(f.size.width),\(f.size.height)) onActiveSpace=\(w.isOnActiveSpace) visible=\(w.isVisible) occlusion=\(String(describing: w.occlusionState.rawValue))"
        let dict: [String: Any] = [
            "pid": ProcessInfo.processInfo.processIdentifier,
            "wid": w.windowNumber,
            "x": f.origin.x, "y": f.origin.y, "w": f.size.width, "h": f.size.height,
            "onActiveSpace": w.isOnActiveSpace,
            "visible": w.isVisible,
            "timestamp": iso.string(from: Date()),
            "event": event,
        ]
        if let data = try? JSONSerialization.data(withJSONObject: dict, options: [.prettyPrinted, .sortedKeys]) {
            try? data.write(to: URL(fileURLWithPath: statePath))
        }
    } else {
        line = "\(iso.string(from: Date())) event=\(event)"
    }
    if let data = (line + "\n").data(using: .utf8) {
        if let fh = FileHandle(forWritingAtPath: logPath) {
            fh.seekToEndOfFile(); fh.write(data); fh.closeFile()
        } else {
            try? data.write(to: URL(fileURLWithPath: logPath))
        }
    }
    print(line)
    fflush(stdout)
}

final class Delegate: NSObject, NSApplicationDelegate {
    var window: NSWindow!
    var timer: Timer?
    var lastFrame: NSRect = .zero
    var lastActive = false

    func applicationDidFinishLaunching(_ note: Notification) {
        NSApp.setActivationPolicy(.regular)
        let screenH = NSScreen.main?.frame.height ?? 1080
        let rect = NSRect(x: 200, y: screenH - 200 - 420, width: 640, height: 420)
        window = NSWindow(contentRect: rect,
                          styleMask: [.titled, .closable, .resizable, .miniaturizable],
                          backing: .buffered, defer: false)
        window.title = "OFFSPACE-PROBE"
        window.isReleasedWhenClosed = false
        window.setFrame(rect, display: true)
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        lastFrame = window.frame
        lastActive = window.isOnActiveSpace
        log("launched", window)
        NotificationCenter.default.addObserver(forName: NSWindow.didMoveNotification, object: window, queue: .main) { [weak self] _ in
            guard let self else { return }
            self.lastFrame = self.window.frame
            log("didMove", self.window)
        }
        NotificationCenter.default.addObserver(forName: NSWindow.didResizeNotification, object: window, queue: .main) { [weak self] _ in
            guard let self else { return }
            self.lastFrame = self.window.frame
            log("didResize", self.window)
        }
        NotificationCenter.default.addObserver(forName: NSWindow.didChangeOcclusionStateNotification, object: window, queue: .main) { [weak self] _ in
            log("occlusionChanged", self?.window)
        }
        timer = Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { [weak self] _ in
            guard let self, let w = self.window else { return }
            if w.frame != self.lastFrame || w.isOnActiveSpace != self.lastActive {
                let frameChanged = w.frame != self.lastFrame
                self.lastFrame = w.frame
                self.lastActive = w.isOnActiveSpace
                log(frameChanged ? "pollFrameChanged" : "pollActiveChanged", w)
            }
        }
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
}

signal(SIGTERM, SIG_IGN)
let src = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
src.setEventHandler {
    log("sigterm", (NSApp.delegate as? Delegate)?.window)
    NSApp.terminate(nil)
}
src.resume()

let app = NSApplication.shared
let delegate = Delegate()
app.delegate = delegate
app.run()
