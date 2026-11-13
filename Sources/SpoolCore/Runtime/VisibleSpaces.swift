import SpoolOS

/// The distinct Spaces currently shown by the active displays.
///
/// This is a set, not the single global `activeSpace()` reading: every display contributes its own current
/// Space, and duplicate Spaces are collapsed. Ordering follows the display reading so layout and diagnostics
/// remain deterministic. Ticket 04 owns mapping each Space back to one display for geometry.
struct VisibleSpaceSet: Equatable, Sendable {
    let spaceIDs: [SpaceID]

    init(displays: [DisplayInfo]) {
        var seen: Set<SpaceID> = []
        spaceIDs = displays.compactMap(\.currentSpace).filter { seen.insert($0).inserted }
    }

    func contains(_ spaceID: SpaceID) -> Bool {
        spaceIDs.contains(spaceID)
    }

    func isSubset(of other: VisibleSpaceSet) -> Bool {
        Set(spaceIDs).isSubset(of: Set(other.spaceIDs))
    }
}
