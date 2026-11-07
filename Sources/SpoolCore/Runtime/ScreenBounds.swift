import SpoolKit
import AppKit

/// The usable desktop area, in Screen Top-Left coordinates.
///
/// A pure function of the current `NSScreen`, kept out of `TilingCoordinator` so the extracted types can
/// ask for it without holding a reference to anything. Every caller that needs it reads it here; nothing
/// caches it.
///
/// Coordinates follow `AGENTS.md` §3.3: origin top-left, X right, Y down.
enum ScreenBounds {

    /// The usable desktop area in Screen Top-Left coordinates, excluding Dock and Menu Bar.
    static var current: Rect {
        guard let screen = NSScreen.main ?? NSScreen.screens.first else {
            return Rect(x: 0, y: 0, width: 1920, height: 1080)
        }

        let frame = screen.frame
        let visibleFrame = screen.visibleFrame

        // Convert AppKit visibleFrame to Top-Left screen coordinates
        let topY = frame.height - (visibleFrame.origin.y + visibleFrame.height)

        return Rect(
            x: visibleFrame.origin.x,
            y: topY,
            width: visibleFrame.width,
            height: visibleFrame.height
        )
    }
}
