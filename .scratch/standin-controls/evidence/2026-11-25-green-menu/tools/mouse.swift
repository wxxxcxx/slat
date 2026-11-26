import CoreGraphics
import Foundation

// Usage:
//   mouse move <x> <y>
//   mouse down <x> <y>
//   mouse up <x> <y>
//   mouse click <x> <y>
func post(_ type: CGEventType, _ x: Double, _ y: Double) {
    let point = CGPoint(x: x, y: y)
    let event = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left)
    event?.post(tap: .cghidEventTap)
}

let args = CommandLine.arguments
guard args.count >= 4, let x = Double(args[2]), let y = Double(args[3]) else {
    FileHandle.standardError.write("usage: mouse move|down|up|click <x> <y>\n".data(using: .utf8)!)
    exit(2)
}
switch args[1] {
case "move":
    post(.mouseMoved, x, y)
case "down":
    post(.leftMouseDown, x, y)
case "up":
    post(.leftMouseUp, x, y)
case "click":
    post(.leftMouseDown, x, y)
    usleep(60_000)
    post(.leftMouseUp, x, y)
default:
    FileHandle.standardError.write("unknown command \(args[1])\n".data(using: .utf8)!)
    exit(2)
}
