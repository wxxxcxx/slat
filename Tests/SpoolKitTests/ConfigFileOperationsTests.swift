import Foundation
import Testing
@testable import SpoolKit
@testable import SpoolLuaConfig
import SpoolSettings

/// Tests for the filesystem half of `spool config`
/// (`Sources/SpoolLuaConfig/ConfigFileOperations.swift`).
///
/// Why these exist: `config reset` is the only destructive operation in the CLI — it rewrites
/// the user's `~/.config/spool/init.lua`. The four subcommands live in the `spool` executable
/// target, which `SpoolKitTests` cannot import, so the work was lifted into `SpoolLuaConfig` and is
/// tested here.
///
/// Every test uses a fresh directory under the system temporary directory. Nothing in this
/// file reads or writes the real `~/.config/spool/`.
///
/// Traceability: `.scratch/lua-config/spec.md` §6 (the four subcommands and "no reload").
@Suite("spool config file operations")
struct ConfigFileOperationsTests {

    // MARK: - Fixtures

    /// A fresh temporary directory, removed by the calling test's `defer`.
    private func makeTemporaryDirectory() throws -> String {
        let directory = NSTemporaryDirectory() + "spool-config-ops-\(UUID().uuidString)"
        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        return directory
    }

    /// Text of the packaged `Sources/SpoolLuaConfig/Resources/default.lua`.
    private func bundledDefaultSource() throws -> String {
        try #require(
            BundledDefaultConfig.text(),
            "Resources/default.lua must be packaged into the SpoolLuaConfig resource bundle"
        )
    }

    private func read(_ path: String) throws -> String {
        try String(contentsOfFile: path, encoding: .utf8)
    }

    private func write(_ text: String, to path: String) throws {
        try Data(text.utf8).write(to: URL(fileURLWithPath: path))
    }

    // MARK: - 1./2./3. reset

    @Test("reset backs up an existing config, and the backup holds the original bytes")
    func resetBacksUpExistingConfig() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        let backupPath = path + ".bak"
        let userText = "# my config\ngap = 30\n"
        try write(userText, to: path)

        let report = try ConfigFileOperations.reset(at: path)

        #expect(report.path == path)
        #expect(report.backupPath == backupPath)
        #expect(FileManager.default.fileExists(atPath: backupPath))
        #expect(try read(backupPath) == userText)
    }

    @Test("reset overwrites a stale .bak instead of refusing to back up")
    func resetOverwritesStaleBackup() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        let backupPath = path + ".bak"
        try write("stale backup from an earlier reset\n", to: backupPath)
        try write("gap = 7\n", to: path)

        let report = try ConfigFileOperations.reset(at: path)

        #expect(report.backupPath == backupPath)
        #expect(try read(backupPath) == "gap = 7\n")
    }

    @Test("reset with no existing config creates the file and no backup")
    func resetWithoutExistingConfigCreatesOnlyTheFile() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/nested/spool/init.lua"
        let backupPath = path + ".bak"

        let report = try ConfigFileOperations.reset(at: path)

        #expect(report.backupPath == nil)
        #expect(FileManager.default.fileExists(atPath: path))
        #expect(!FileManager.default.fileExists(atPath: backupPath))
    }

    @Test("reset leaves the config file equal to the bundled default")
    func resetWritesBundledDefault() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        try write("gap = 99\n", to: path)

        _ = try ConfigFileOperations.reset(at: path)

        #expect(try read(path) == (try bundledDefaultSource()))
        // The written text must also be a config the loader accepts, not just equal bytes.
        // `keys` is compared separately: the bundled default lists the twelve chords, the
        // built-in default carries none.
        #expect(try LayoutConfig.parseLua(try read(path)).clearingKeyBindings == LayoutConfig.default)
    }

    @Test("reset without the bundled default touches nothing")
    func resetWithoutBundledDefaultTouchesNothing() throws {
        // The thrown error path is what guards the "do not empty the user's file" rule. The
        // injected-empty case cannot be triggered through the public default argument without
        // an unbuilt bundle, so the assertion here is that a *failure before the write* leaves
        // both files exactly as they were — exercised with an unreadable backup destination.
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        let userText = "gap = 42\n"
        try write(userText, to: path)

        // A backup destination whose parent is a regular file: reading the original works,
        // writing the copy must fail, and the original must survive untouched.
        let blocker = directory + "/blocked"
        try write("not a directory", to: blocker)

        #expect(throws: ConfigFileError.self) {
            _ = try ConfigFileOperations.reset(at: path, backupPath: blocker + "/init.lua.bak")
        }
        #expect(try read(path) == userText)
    }

    @Test("reset when bundled default is missing throws and leaves config untouched")
    func resetWhenBundledDefaultMissingTouchesNothing() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        let backupPath = path + ".bak"
        let userText = "gap = 42\n"
        try write(userText, to: path)

        #expect {
            try ConfigFileOperations.reset(at: path, backupPath: backupPath, bundleSource: { nil })
        } throws: { error in
            guard let configError = error as? ConfigFileError,
                  case .missingBundledDefault = configError else {
                return false
            }
            return true
        }

        #expect(try read(path) == userText)
        #expect(!FileManager.default.fileExists(atPath: backupPath))
    }

    // MARK: - 4./5. check

    @Test("check never creates the file it is asked about")
    func checkCreatesNothing() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"

        #expect(throws: ConfigFileError.self) {
            _ = try ConfigFileOperations.check(at: path)
        }
        #expect(!FileManager.default.fileExists(atPath: path))
        // Nothing else may appear next to it either — in particular no `.bak`.
        #expect(try FileManager.default.contentsOfDirectory(atPath: directory).isEmpty)
    }

    @Test("check reports a missing file with the path in the message")
    func checkMissingFileMessage() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"

        do {
            _ = try ConfigFileOperations.check(at: path)
            Issue.record("check must reject a missing file")
        } catch let error as ConfigFileError {
            #expect("\(error)" == "no config file at \(path)")
        }
    }

    @Test("check accepts a valid config and reports its values")
    func checkAcceptsValidConfig() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        try write("gap = 21\n", to: path)

        let config = try ConfigFileOperations.check(at: path)

        #expect(config.gap == 21)
        #expect(try read(path) == "gap = 21\n")
    }

    @Test("check accepts the bundled default itself")
    func checkAcceptsBundledDefault() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        try write(try bundledDefaultSource(), to: path)

        let checked = try ConfigFileOperations.check(at: path)
        #expect(checked.clearingKeyBindings == LayoutConfig.default)
        #expect(checked.keyBindings.count == 12)
    }

    @Test("check rejects a syntax error and a wrong field type")
    func checkRejectsInvalidConfigs() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }

        let syntaxError = directory + "/syntax.lua"
        try write("gap = = 3\n", to: syntaxError)
        #expect(throws: ConfigFileError.self) {
            _ = try ConfigFileOperations.check(at: syntaxError)
        }

        let typeError = directory + "/type.lua"
        try write(#"gap = "wide""#, to: typeError)
        #expect(throws: ConfigFileError.self) {
            _ = try ConfigFileOperations.check(at: typeError)
        }

        // A rejected file is still left untouched on disk.
        #expect(try read(syntaxError) == "gap = = 3\n")
        #expect(try read(typeError) == #"gap = "wide""#)
    }

    // MARK: - 6. show

    @Test("the printed default equals the bundled default.lua")
    func showEqualsBundledDefault() throws {
        #expect(try ConfigFileOperations.bundledDefault() == (try bundledDefaultSource()))

        #expect {
            try ConfigFileOperations.bundledDefault(bundleSource: { nil })
        } throws: { error in
            guard let configError = error as? ConfigFileError,
                  case .missingBundledDefault = configError else {
                return false
            }
            return true
        }
    }

    // MARK: - 7. Path forwarding

    @Test("userConfigPath forwards LayoutConfig.userConfigPath")
    func userConfigPathForwardsLayoutConfig() {
        #expect(ConfigFileOperations.userConfigPath == LayoutConfig.userConfigPath)
    }
}
