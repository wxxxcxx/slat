import SpoolOS

/// One Space currently shown by a display, together with the display that owns its geometry.
struct VisibleSpace: Equatable, Sendable {
    let spaceID: SpaceID
    let display: DisplayInfo
}

/// The distinct Spaces currently shown by the active displays.
///
/// This is a set, not the single global `activeSpace()` reading: every display contributes its own current
/// Space, and duplicate Spaces are collapsed to one deterministic owner display. Ordering follows the first
/// display that showed each Space so layout and diagnostics remain deterministic.
struct VisibleSpaceSet: Equatable, Sendable {
    let spaces: [VisibleSpace]
    let spaceIDs: [SpaceID]

    init(displays: [DisplayInfo]) {
        var indexBySpace: [SpaceID: Int] = [:]
        var resolved: [VisibleSpace] = []

        for display in displays {
            guard let spaceID = display.currentSpace else { continue }
            guard let index = indexBySpace[spaceID] else {
                indexBySpace[spaceID] = resolved.count
                resolved.append(VisibleSpace(spaceID: spaceID, display: display))
                continue
            }

            // A Space visible on several displays gets one geometry. The active display wins; otherwise the
            // display that appears first in the Desktop Reading remains the owner.
            if display.isActive && !resolved[index].display.isActive {
                resolved[index] = VisibleSpace(spaceID: spaceID, display: display)
            }
        }

        spaces = resolved
        spaceIDs = resolved.map(\.spaceID)
    }

    func contains(_ spaceID: SpaceID) -> Bool {
        spaceIDs.contains(spaceID)
    }
}
