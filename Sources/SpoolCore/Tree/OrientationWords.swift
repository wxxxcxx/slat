import Foundation

/// The command spellings a user may type for a `SplitOrientation`.
///
/// Mirrors `DirectionWords.swift`: parked in `SpoolCore` so tests in `SpoolKitTests`
/// can reach the parsing table without depending on the `spool` binary target.
extension SplitOrientation {
    /// Maps a CLI / RPC spelling (`horizontal`, `vertical`, case-insensitive)
    /// onto a `SplitOrientation`, or `nil` for anything else.
    public static func parseCommandWord(_ raw: String) -> SplitOrientation? {
        switch raw.lowercased() {
        case "horizontal": return .horizontal
        case "vertical": return .vertical
        default: return nil
        }
    }
}
