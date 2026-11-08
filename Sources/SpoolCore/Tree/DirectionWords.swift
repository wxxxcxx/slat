import Foundation

/// The command spellings a user may type for a `Direction`.
///
/// This table lives in `SpoolCore`, not next to the RPC dispatcher, for one reason: the
/// `spool` executable target is not a test dependency of `SpoolKitTests`
/// (`Package.swift`, `testTarget("SpoolKitTests")` lists only `SpoolKit` and `SpoolCore`),
/// so a word table parked in `Sources/spool/Server.swift` could not be tested at all.
/// The daemon keeps a `parseDirection` wrapper that delegates here, so there is exactly
/// one table, not two that can drift apart.
///
/// Deliberately a static method on `Direction` and nothing else: a top-level free
/// function would land in the module namespace and collide with any importer's own
/// `parseDirection`, and a CLI word table does not belong in the domain model files
/// (`AGENTS.md` §3.1).
extension Direction {
    /// Maps a CLI / RPC spelling (`left`, `h`, `right`, `l`, `up`, `k`, `down`, `j`,
    /// case-insensitive) onto a `Direction`, or `nil` for anything else.
    ///
    /// The aliases are the vim keys already used by `spool focus`, so a user who learnt
    /// `spool focus h` can type `spool swap h`.
    public static func parseCommandWord(_ raw: String) -> Direction? {
        switch raw.lowercased() {
        case "left", "h": return .left
        case "right", "l": return .right
        case "up", "k": return .up
        case "down", "j": return .down
        default: return nil
        }
    }
}
