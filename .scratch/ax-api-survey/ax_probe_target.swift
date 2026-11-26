// One-off AX measurement target for the AX API survey.
// Not product code. Creates standard, titled, resizable AppKit windows in a
// separate process so the probe can measure cross-process AX reads, writes and
// actions without ever touching a window the user is working in.
//
// Usage: ax_probe_target <window-count> [--offscreen]
// Prints its pid on stdout, then runs its event loop until SIGTERM.

import Cocoa
import Foundation

let arguments = CommandLine.arguments.dropFirst()
let windowCount = Int(arguments.first { !$0.hasPrefix("--") } ?? "1") ?? 1
let offscreen = arguments.contains("--offscreen")

let app = NSApplication.shared
app.setActivationPolicy(.accessory)

for index in 0..<windowCount {
    let frame: NSRect
    if offscreen {
        frame = NSRect(x: -4200 - CGFloat(index) * 24, y: -4200, width: 320, height: 200)
    } else {
        frame = NSRect(x: 160 + CGFloat(index) * 36, y: 240 + CGFloat(index) * 36, width: 640, height: 400)
    }
    let window = NSWindow(
        contentRect: frame,
        styleMask: [.titled, .closable, .miniaturizable, .resizable],
        backing: .buffered,
        defer: false
    )
    window.title = "AX Probe \(index)"
    window.isReleasedWhenClosed = false
    window.collectionBehavior.insert(.fullScreenPrimary)
    window.makeKeyAndOrderFront(nil)
}

// Keep the process alive and responsive to AppKit events.
print(ProcessInfo.processInfo.processIdentifier)
fflush(stdout)
app.run()
