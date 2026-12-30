import AppKit

let arguments = CommandLine.arguments
let count = arguments.count > 1 ? Int(arguments[1]) ?? 20 : 20
let animate = arguments.count > 2 && arguments[2] == "animate"

let app = NSApplication.shared
app.setActivationPolicy(.accessory)

var windows: [NSWindow] = []
for index in 0..<count {
    let xPosition = 40 + (index % 5) * 180
    let yPosition = 40 + (index / 5) * 110
    let window = NSWindow(contentRect: NSRect(x: xPosition, y: yPosition, width: 170, height: 100),
                          styleMask: [.titled, .closable, .resizable],
                          backing: .buffered, defer: false)
    window.title = "poll-host-\(index)"
    window.makeKeyAndOrderFront(nil)
    windows.append(window)
}

if animate {
    let target = windows[0]
    var phase = 0.0
    Timer.scheduledTimer(withTimeInterval: 1.0 / 60.0, repeats: true) { _ in
        phase += 0.08
        let xPosition = 60 + 40 * sin(phase)
        let frame = NSRect(x: xPosition, y: 60, width: 170, height: 100)
        target.setFrame(frame, display: true)
    }
}

DispatchQueue.main.asyncAfter(deadline: .now() + 40) { exit(0) }
print("ready count=\(windows.count) animate=\(animate)")
fflush(stdout)
app.run()
