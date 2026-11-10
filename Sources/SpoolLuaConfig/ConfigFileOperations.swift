import Foundation
import SpoolKit
import SpoolSettings

/// Failure of one of the file operations behind `spool config`.
///
/// Every case carries its whole user-facing sentence, so the CLI only has to prefix the
/// programme name (`spool: `) and print it. Keeping the wording here rather than in
/// `main.swift` is what makes these operations testable: the tests assert on the message a
/// user would actually see.
public enum ConfigFileError: Error, CustomStringConvertible {
    /// `check` was pointed at a path that holds no file. Checking an absent file is not a pass.
    case missingFile(path: String)

    /// The file exists but its bytes could not be read (permissions, encoding, …).
    case unreadable(path: String, reason: String)

    /// The file was read but Lua rejected it (syntax, runtime, budget, wrong field type).
    case invalidConfig(path: String, reason: String)

    /// The bundled `default.lua` is not in the resource bundle. Nothing was written.
    case missingBundledDefault

    /// The existing config could not be copied to its backup. Nothing was overwritten.
    case backupFailed(path: String, backupPath: String, reason: String)

    /// The bundled default could not be written to the config path.
    case writeFailed(path: String, reason: String)

    public var description: String {
        switch self {
        case let .missingFile(path):
            return "no config file at \(path)"
        case let .unreadable(path, reason):
            return "config error at \(path): \(reason)"
        case let .invalidConfig(path, reason):
            return "config error at \(path): \(reason)"
        case .missingBundledDefault:
            return "the bundled default configuration is missing"
        case let .backupFailed(path, backupPath, reason):
            return "cannot back up \(path) to \(backupPath): \(reason)"
        case let .writeFailed(path, reason):
            return "cannot write the default configuration to \(path): \(reason)"
        }
    }
}

/// Filesystem half of the `spool config` subcommands: `check`, `reset` and `show`.
///
/// These live in `SpoolLuaConfig`, not in `main.swift`, because `config reset` rewrites the user's
/// configuration file and is therefore the one destructive command in the CLI. Pulling the
/// work out of `main.swift` lets `SpoolKitTests` assert on it against a temporary directory
/// instead of the real `~/.config/spool/`. The executable target stays a thin printer.
///
/// Nothing here talks to the daemon: the config is read once at daemon start with no hot
/// reload (`.scratch/lua-config/spec.md` §6), so all three operations only touch disk.
public enum ConfigFileOperations {
    /// What `reset` actually did, so the CLI can report it without guessing.
    public struct ResetReport: Equatable, Sendable {
        /// The configuration file that now holds the bundled default.
        public var path: String

        /// Where the previous file was copied, or `nil` when there was no previous file.
        ///
        /// A pre-existing backup from an earlier run is left alone in that case; it is stale
        /// but it is still the only copy of whatever it holds, so it is never deleted here.
        public var backupPath: String?

        public init(path: String, backupPath: String?) {
            self.path = path
            self.backupPath = backupPath
        }
    }

    /// Absolute path of the user configuration file (`~/.config/spool/init.lua`).
    public static var userConfigPath: String {
        LayoutConfig.userConfigPath
    }

    /// Suffix appended to the config path to name its backup (`init.lua` → `init.lua.bak`).
    public static let backupSuffix = ".bak"

    // MARK: - show

    /// Full text of the configuration shipped inside the `SpoolLuaConfig` resource bundle.
    ///
    /// Throws `.missingBundledDefault` rather than returning an empty string: printing nothing
    /// would look like a valid, empty default.
    public static func bundledDefault(
        bundleSource: () -> String? = BundledDefaultConfig.text
    ) throws -> String {
        guard let text = bundleSource() else {
            throw ConfigFileError.missingBundledDefault
        }
        return text
    }

    // MARK: - check

    /// Evaluates the configuration at `path` **without creating, backing up or modifying
    /// anything**.
    ///
    /// This deliberately does not call `LayoutConfig.load(from:)`: that entry point creates the
    /// file from the bundled default when it is missing, which is the wrong answer for a
    /// command whose whole job is to report on the file as it is. `LayoutConfig.parseLua` is
    /// the evaluation-only entry point.
    ///
    /// - Returns: the configuration the file parses to.
    /// - Throws: `ConfigFileError` for an absent or unreadable file and for a chunk Lua rejects.
    @discardableResult
    public static func check(at path: String) throws -> LayoutConfig {
        guard FileManager.default.fileExists(atPath: path) else {
            throw ConfigFileError.missingFile(path: path)
        }

        let source: String
        do {
            source = try String(contentsOfFile: path, encoding: .utf8)
        } catch {
            throw ConfigFileError.unreadable(path: path, reason: "\(error)")
        }

        do {
            return try LayoutConfig.parseLua(source, chunkName: "config.lua")
        } catch let error as LuaRuntimeError {
            throw ConfigFileError.invalidConfig(path: path, reason: error.message)
        } catch {
            throw ConfigFileError.invalidConfig(path: path, reason: "\(error)")
        }
    }

    // MARK: - reset

    /// Replaces the configuration at `path` with the bundled default, backing up whatever was
    /// there first.
    ///
    /// Order matters and is the safety property:
    /// 1. The bundled default is resolved *first*. When it cannot be read, nothing is touched —
    ///    a reset that emptied the user's file because the resource was missing would be the
    ///    worst possible failure.
    /// 2. An existing file is copied to `backupPath` (default: `path + ".bak"`, an existing
    ///    backup is overwritten). A failed copy aborts before the overwrite, so the original is
    ///    still in place.
    /// 3. The default is written atomically.
    ///
    /// - Parameters:
    ///   - path: configuration file to replace.
    ///   - backupPath: where to put the copy of the previous file; defaults to `path + ".bak"`.
    ///   - bundleSource: closure returning the default text to write; defaults to `BundledDefaultConfig.text`.
    ///     Injected by tests so a reset can be checked without depending on the packaged
    ///     resource.
    /// - Returns: whether a backup was made and where.
    /// - Throws: `ConfigFileError` when the default is unavailable, the backup fails or the
    ///   write fails.
    public static func reset(
        at path: String,
        backupPath: String? = nil,
        bundleSource: () -> String? = BundledDefaultConfig.text
    ) throws -> ResetReport {
        // Resolved before anything on disk is touched: a reset that emptied the user's file
        // because the resource was missing would be the worst possible failure.
        let defaultText = try bundledDefault(bundleSource: bundleSource)

        let fileManager = FileManager.default
        var backupDestination: String?

        if fileManager.fileExists(atPath: path) {
            let destination = backupPath ?? path + backupSuffix
            do {
                // Read + atomic write rather than `copyItem`: `copyItem` refuses an existing
                // destination, and the spec wants an old `.bak` overwritten, not preserved.
                let existing = try Data(contentsOf: URL(fileURLWithPath: path))
                try existing.write(to: URL(fileURLWithPath: destination), options: .atomic)
            } catch {
                throw ConfigFileError.backupFailed(
                    path: path,
                    backupPath: destination,
                    reason: "\(error)"
                )
            }
            backupDestination = destination
        }

        let url = URL(fileURLWithPath: path)
        do {
            try fileManager.createDirectory(
                at: url.deletingLastPathComponent(),
                withIntermediateDirectories: true
            )
            try defaultText.write(to: url, atomically: true, encoding: .utf8)
        } catch {
            throw ConfigFileError.writeFailed(path: path, reason: "\(error)")
        }

        return ResetReport(path: path, backupPath: backupDestination)
    }
}
