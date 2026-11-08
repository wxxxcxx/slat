import Foundation
import CoreGraphics
import ColorSync

/// Bridge between CoreGraphics display identifiers and the `DisplayID` domain type.
///
/// Lives in `SpoolKit.OS` — not in `Models` — because `CGDirectDisplayID` is a system
/// type and, per `AGENTS.md §3.1`, it may appear only on the internal bridging layer,
/// never on a `SpoolKit` `public` API. The bridge itself is therefore `internal`.
///
/// The mapping used is the public CoreGraphics one, not a SkyLight private API:
/// `CGDisplayCreateUUIDFromDisplayID` returns a `CFUUID` whose string form is
/// byte-for-byte equal to the `Display Identifier` string that
/// `SLSCopyManagedDisplaySpaces` reports for the same display. That equality was
/// measured on this machine for `CGMainDisplayID()`; `CGDisplayGetDisplayIDFromUUID`
/// converts back. This is why the bridge is a separate file from `SkyLightBridge`,
/// whose stated scope is SkyLight private APIs only.
enum DisplayBridge {

    /// Returns the `DisplayID` for a CoreGraphics display, using the public ColorSync mapping.
    ///
    /// - Parameter display: The CoreGraphics display identifier, e.g. `CGMainDisplayID()`.
    /// - Returns: The matching `DisplayID`, or `nil` when CoreGraphics cannot build a
    ///   UUID for `display` (an unknown or already-disconnected display ID).
    static func displayID(forDisplay display: CGDirectDisplayID) -> DisplayID? {
        guard let uuid = CGDisplayCreateUUIDFromDisplayID(display) else {
            return nil
        }
        guard let string = CFUUIDCreateString(kCFAllocatorDefault, uuid.takeRetainedValue()) else {
            return nil
        }
        return DisplayID(string as String)
    }
}
