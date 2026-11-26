import CoreGraphics
import Foundation

// Usage: keys toggle-fullscreen  (Ctrl+Cmd+F)
func postKey(_ code: CGKeyCode, _ flags: CGEventFlags) {
    let src = CGEventSource(stateID: .hidSystemState)
    let down = CGEvent(keyboardEventSource: src, virtualKey: code, keyDown: true)
    down?.flags = flags
    down?.post(tap: .cghidEventTap)
    usleep(30_000)
    let up = CGEvent(keyboardEventSource: src, virtualKey: code, keyDown: false)
    up?.flags = flags
    up?.post(tap: .cghidEventTap)
}
let args = CommandLine.arguments
guard args.count >= 2 else { print("usage: keys toggle-fullscreen"); exit(2) }
switch args[1] {
case "toggle-fullscreen":
    postKey(3, [.maskControl, .maskCommand]) // kVK_ANSI_F
default:
    print("unknown"); exit(2)
}
