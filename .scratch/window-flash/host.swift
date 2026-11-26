// Scratch window host for the window-flash prototype.
//
// Creates standard titled/resizable windows on command so the measurement tool
// can correlate "app drew its default frame" with the AX notification and the
// first composited frame. The content view is solid red so a 60 fps capture can
// tell whether the window is visible at the default position.
//
// usage: host <log-path> <command-path>
// commands (newline separated, last line wins): "new", "close-all"

import AppKit
import Foundation

let logPath = CommandLine.arguments[1]
let commandPath = CommandLine.arguments[2]

func now() -> UInt64 { DispatchTime.now().uptimeNanoseconds }

final class Log {
    private let handle: FileHandle
    private let lock = NSLock()
    init(_ path: String) {
        FileManager.default.createFile(atPath: path, contents: nil)
        handle = FileHandle(forWritingAtPath: path)!
        handle.seekToEndOfFile()
    }
    func write(_ fields: [String: Any]) {
        var object = fields
        object["t"] = now()
        guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]) else { return }
        lock.lock()
        handle.write(data)
        handle.write(Data([0x0a]))
        lock.unlock()
    }
}

let log = Log(logPath)
let red = NSColor(calibratedRed: 0.85, green: 0.10, blue: 0.10, alpha: 1.0)

final class Controller: NSObject, NSApplicationDelegate {
    var windows: [NSWindow] = []
    var pollTimer: Timer?
    var lastCommand = ""

    func applicationDidFinishLaunching(_ notification: Notification) {
        log.write(["event": "host-ready", "pid": ProcessInfo.processInfo.processIdentifier])
        lastCommand = (try? String(contentsOfFile: commandPath, encoding: .utf8)) ?? ""
        pollTimer = Timer.scheduledTimer(withTimeInterval: 0.002, repeats: true) { [weak self] _ in
            self?.pollCommand()
        }
    }

    func pollCommand() {
        let content = ((try? String(contentsOfFile: commandPath, encoding: .utf8)) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard content != lastCommand else { return }
        lastCommand = content
        log.write(["event": "command", "command": content])
        switch content {
        case "new": createWindow()
        case "close-all": closeAll()
        default: break
        }
    }

    func createWindow() {
        let rect = NSRect(x: 250, y: 180, width: 720, height: 520)
        let window = NSWindow(
            contentRect: rect,
            styleMask: [.titled, .resizable, .closable, .miniaturizable],
            backing: .buffered,
            defer: false
        )
        window.title = "flash-scratch"
        window.isReleasedWhenClosed = false
        window.backgroundColor = red
        window.contentView?.wantsLayer = true
        window.contentView?.layer?.backgroundColor = red.cgColor
        // Follow the Space that is active when the window is ordered in. Without
        // this the app is assigned to the Space it was launched from, and
        // activating it would drag the whole desktop to that Space.
        window.collectionBehavior.insert(.moveToActiveSpace)

        if ProcessInfo.processInfo.environment["FLASH_ACTIVATE"] == "1" {
            NSApp.activate(ignoringOtherApps: true)
        }
        log.write([
            "event": "create-begin",
            "defaultCg": cgBounds(rect),
        ])
        if ProcessInfo.processInfo.environment["FLASH_KEY"] == "1" {
            window.makeKeyAndOrderFront(nil)
        } else {
            window.orderFrontRegardless()
        }
        log.write([
            "event": "create-end",
            "wid": window.windowNumber,
            "defaultCg": cgBounds(rect),
            "visible": window.isVisible,
            "occlusion": window.occlusionState.rawValue,
            "appActive": NSApp.isActive,
        ])
        windows.append(window)
    }

    func cgBounds(_ rect: NSRect) -> [String: Double] {
        let screen = NSScreen.screens.first!
        let cgY = screen.frame.height - rect.origin.y - rect.height
        return ["x": rect.origin.x, "y": cgY, "w": rect.width, "h": rect.height]
    }

    func closeAll() {
        for window in windows {
            log.write(["event": "close", "wid": window.windowNumber])
            window.orderOut(nil)
            window.close()
        }
        windows.removeAll()
    }
}

let app = NSApplication.shared
let controller = Controller()
app.delegate = controller
app.setActivationPolicy(.regular)
app.run()
