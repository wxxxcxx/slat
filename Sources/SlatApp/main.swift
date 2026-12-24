import AppKit
import SlatAppCore

// Entrypoint for SlatApp macOS desktop window management application
let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.run()
