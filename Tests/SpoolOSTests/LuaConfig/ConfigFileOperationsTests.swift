import Foundation
import Testing
import SpoolLuaConfig
import SpoolSettings

/// Public filesystem contracts behind `spool config check`, `reset`, and `show`.
@Suite("spool config file operations")
struct ConfigFileOperationsTests {

    // MARK: - Fixtures

    private func makeTemporaryDirectory() throws -> String {
        let directory = NSTemporaryDirectory() + "spool-config-ops-\(UUID().uuidString)"
        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        return directory
    }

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

    private func configError(_ body: () throws -> Void) -> ConfigFileError? {
        do {
            try body()
            return nil
        } catch let error as ConfigFileError {
            return error
        } catch {
            Issue.record("expected ConfigFileError, got \(error)")
            return nil
        }
    }

    // MARK: - reset safety order

    @Test("reset backs up the existing bytes and overwrites a stale backup")
    private func resetBacksUpExistingConfigAndOverwritesStaleBackup() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        let backupPath = path + ".bak"
        let userText = "# my config\ngap = 30\n"
        try write("stale backup\n", to: backupPath)
        try write(userText, to: path)

        let report = try ConfigFileOperations.reset(at: path)

        #expect(report.path == path)
        #expect(report.backupPath == backupPath)
        #expect(try read(backupPath) == userText)
        #expect(try read(path) == (try bundledDefaultSource()))
        #expect(try LayoutConfig.parseLua(try read(path)).clearingKeyBindings == LayoutConfig.default)
    }

    @Test("reset without an existing config creates the default and no backup")
    private func resetWithoutExistingConfigCreatesOnlyTheFile() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/nested/spool/init.lua"
        let backupPath = path + ".bak"
        let defaultText = "gap = 37\n"

        let report = try ConfigFileOperations.reset(at: path, bundleSource: { defaultText })

        #expect(report.path == path)
        #expect(report.backupPath == nil)
        #expect(try read(path) == defaultText)
        #expect(try LayoutConfig.parseLua(try read(path)).gap == 37)
        #expect(!FileManager.default.fileExists(atPath: backupPath))
    }

    @Test("reset resolves the bundled default before touching an existing config")
    private func resetWithMissingBundledDefaultTouchesNothing() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        let backupPath = path + ".bak"
        let userText = "gap = 42\n"
        try write(userText, to: path)

        let error = configError {
            _ = try ConfigFileOperations.reset(at: path, bundleSource: { nil })
        }

        guard case .missingBundledDefault = error else {
            Issue.record("expected missingBundledDefault, got \(String(describing: error))")
            return
        }
        #expect(try read(path) == userText)
        #expect(!FileManager.default.fileExists(atPath: backupPath))
    }

    @Test("a backup failure aborts reset before overwriting the original")
    private func resetAbortsWhenBackupFails() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        let userText = "gap = 42\n"
        try write(userText, to: path)
        let blocker = directory + "/blocked"
        try write("not a directory", to: blocker)

        let error = configError {
            _ = try ConfigFileOperations.reset(
                at: path,
                backupPath: blocker + "/init.lua.bak"
            )
        }

        guard case .backupFailed(let reportedPath, _, _) = error else {
            Issue.record("expected backupFailed, got \(String(describing: error))")
            return
        }
        #expect(reportedPath == path)
        #expect(try read(path) == userText)
    }

    @Test("a write failure after backup preserves the original and its backup")
    private func resetWriteFailurePreservesOriginalAndBackup() throws {
        let directory = try makeTemporaryDirectory()
        let configDirectory = directory + "/config"
        let backupDirectory = directory + "/backups"
        try FileManager.default.createDirectory(
            atPath: configDirectory,
            withIntermediateDirectories: true
        )
        try FileManager.default.createDirectory(
            atPath: backupDirectory,
            withIntermediateDirectories: true
        )
        defer {
            try? FileManager.default.setAttributes(
                [.posixPermissions: 0o700],
                ofItemAtPath: configDirectory
            )
            try? FileManager.default.removeItem(atPath: directory)
        }
        let path = configDirectory + "/init.lua"
        let backupPath = backupDirectory + "/init.lua.bak"
        let userText = "gap = 42\n"
        try write(userText, to: path)
        try FileManager.default.setAttributes(
            [.posixPermissions: 0o500],
            ofItemAtPath: configDirectory
        )

        let error = configError {
            _ = try ConfigFileOperations.reset(
                at: path,
                backupPath: backupPath,
                bundleSource: { "gap = 37\n" }
            )
        }

        guard case .writeFailed(let reportedPath, _) = error else {
            Issue.record("expected writeFailed, got \(String(describing: error))")
            return
        }
        #expect(reportedPath == path)
        #expect(try read(path) == userText)
        #expect(try read(backupPath) == userText)
    }

    // MARK: - check distinguishes outcomes without creating files

    @Test("check reports a missing file and creates nothing")
    private func checkMissingFileCreatesNothing() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"

        let error = configError { _ = try ConfigFileOperations.check(at: path) }

        guard case .missingFile(let reportedPath) = error else {
            Issue.record("expected missingFile, got \(String(describing: error))")
            return
        }
        #expect(reportedPath == path)
        #expect("\(error!)" == "no config file at \(path)")
        #expect(!FileManager.default.fileExists(atPath: path))
        #expect(try FileManager.default.contentsOfDirectory(atPath: directory).isEmpty)
    }

    @Test("check distinguishes unreadable and invalid configs without modifying them")
    private func checkDistinguishesUnreadableAndInvalidConfigs() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let unreadablePath = directory + "/unreadable.lua"
        let invalidPath = directory + "/invalid.lua"
        try Data([0xFF, 0xFE, 0xFD]).write(to: URL(fileURLWithPath: unreadablePath))
        let invalidText = "gap = = 3\n"
        try write(invalidText, to: invalidPath)

        let unreadable = configError {
            _ = try ConfigFileOperations.check(at: unreadablePath)
        }
        guard case .unreadable(let reportedUnreadablePath, _) = unreadable else {
            Issue.record("expected unreadable, got \(String(describing: unreadable))")
            return
        }
        #expect(reportedUnreadablePath == unreadablePath)

        let invalid = configError {
            _ = try ConfigFileOperations.check(at: invalidPath)
        }
        guard case .invalidConfig(let reportedInvalidPath, let reason) = invalid else {
            Issue.record("expected invalidConfig, got \(String(describing: invalid))")
            return
        }
        #expect(reportedInvalidPath == invalidPath)
        #expect(reason.contains("config.lua:1"))
        #expect(try read(invalidPath) == invalidText)
    }

    @Test("check returns a valid config without rewriting it")
    private func checkAcceptsValidConfigWithoutRewritingIt() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        let validText = "gap = 21\n"
        try write(validText, to: path)
        let before = try Data(contentsOf: URL(fileURLWithPath: path))

        let config = try ConfigFileOperations.check(at: path)

        #expect(config.gap == 21)
        #expect(try Data(contentsOf: URL(fileURLWithPath: path)) == before)
        #expect(try read(path) == validText)
    }

    // MARK: - Default resource and path

    @Test("show returns the packaged default or a missing-resource error")
    private func showReturnsPackagedDefaultOrError() throws {
        #expect(try ConfigFileOperations.bundledDefault() == (try bundledDefaultSource()))

        let error = configError {
            _ = try ConfigFileOperations.bundledDefault(bundleSource: { nil })
        }
        guard case .missingBundledDefault = error else {
            Issue.record("expected missingBundledDefault, got \(String(describing: error))")
            return
        }
    }

    @Test("the public config path is the Settings user path")
    private func userConfigPathForwardsLayoutConfig() {
        #expect(ConfigFileOperations.userConfigPath == LayoutConfig.userConfigPath)
    }
}
