import AppKit
import SpoolAppCore

// Entrypoint for SpoolApp macOS desktop window management application
let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.run()
