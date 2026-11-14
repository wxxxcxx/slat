import Foundation
import SpoolOS

@main
struct OrcaLimitsExample {
    static func main() {
        print("==================================================")
        print("  SpoolOS: About This Mac Limits Inspector       ")
        print("==================================================")

        let isAuthorized = SpoolOS.isAccessibilityAuthorized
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

            func display(_ bound: SizeBound, unlimited: String) -> String {
                switch bound {
                case .unknown: return "unknown"
                case .unbounded: return unlimited
                case .finite(let value): return "\(Int(value))"
                }
            }
            print("  Min Limits:    width: \(display(limits.minWidth, unlimited: "none")), height: \(display(limits.minHeight, unlimited: "none"))")
            print("  Max Limits:    width: \(display(limits.maxWidth, unlimited: "none (unlimited)")), height: \(display(limits.maxHeight, unlimited: "none (unlimited)"))")

            print("  Summary:       \(limits)")
        }
        print("--------------------------------------------------\n")
    }
}
