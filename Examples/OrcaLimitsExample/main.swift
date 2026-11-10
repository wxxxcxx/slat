import Foundation
import SpoolKit

@main
struct OrcaLimitsExample {
    static func main() {
        print("==================================================")
        print("  SpoolKit: About This Mac Limits Inspector       ")
        print("==================================================")

        let isAuthorized = SpoolKit.isAccessibilityAuthorized
        print("Accessibility Permission: \(isAuthorized ? "✅ Granted" : "⚠️ Not Granted")")

        let desktop = SystemDesktop()
        let visibleWindows = desktop.windows(filter: .all, on: nil)

        let targetWindows = visibleWindows.filter { win in
            let name = (win.appName ?? "").lowercased()
            let title = (desktop.window(win.id)?.title ?? "").lowercased()
            let bundle = (win.pid.bundleIdentifier ?? "").lowercased()
            return name.contains("information") || name.contains("about") ||
                   title.contains("about") || title.contains("关于") ||
                   bundle.contains("systeminformation")
        }

        if targetWindows.isEmpty {
            print("⚠️ 'About this Mac' window is not currently open.")
            print("Attempting to open System Information...")
            let process = Process()
            process.executableURL = URL(fileURLWithPath: "/usr/bin/open")
            process.arguments = ["/System/Applications/Utilities/System Information.app"]
            try? process.run()
            process.waitUntilExit()
            Thread.sleep(forTimeInterval: 1.0)
            main()
            return
        }

        print("\nFound \(targetWindows.count) 'About This Mac' / System Information window(s):\n")

        for win in targetWindows {
            let live = desktop.window(win.id)
            let app = win.appName ?? "Unknown"
            let title = live?.title ?? "<untitled>"
            let limits = desktop.limits(of: win.id)

            print("--------------------------------------------------")
            print("  App:           \(app) (PID: \(win.pid.rawValue), WID: \(win.id.rawValue))")
            print("  Bundle ID:     \(win.pid.bundleIdentifier ?? "N/A")")
            print("  Title:         \"\(title)\"")
            print("  Layer:         \(win.layer)")
            print("  On Screen:     \(win.isOnScreen)")
            print("  Standard Win:  \(live?.subrole == "AXStandardWindow")")
            print("  Resizable:     \(live?.isResizable ?? false)")
            if let frame = live?.frame {
                print("  Current Frame: \(Int(frame.width)) x \(Int(frame.height)) at (\(Int(frame.x)), \(Int(frame.y)))")
            }

            let minWStr = limits.minWidth.map { "\(Int($0))" } ?? "none"
            let minHStr = limits.minHeight.map { "\(Int($0))" } ?? "none"
            print("  Min Limits:    width: \(minWStr), height: \(minHStr)")

            let maxWStr = limits.maxWidth.map { "\(Int($0))" } ?? "none (unlimited)"
            let maxHStr = limits.maxHeight.map { "\(Int($0))" } ?? "none (unlimited)"
            print("  Max Limits:    width: \(maxWStr), height: \(maxHStr)")

            print("  Summary:       \(limits)")
        }
        print("--------------------------------------------------\n")
    }
}
