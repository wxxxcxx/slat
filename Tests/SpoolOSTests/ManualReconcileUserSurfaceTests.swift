import Carbon.HIToolbox.Events
import Foundation
import Testing
@testable import SpoolCore
@testable import SpoolLuaConfig
@testable import SpoolOS
@testable import SpoolSettings

@Suite("Manual Reconcile user surface")
struct ManualReconcileUserSurfaceTests {
    private var packageRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    @Test("bundled default binds cmd+alt+r to the Manual Reconcile action")
    func bundledDefaultBindsReconcile() throws {
        let source = try #require(BundledDefaultConfig.text())
        #expect(!source.contains("retile"))

        let bindings = try LayoutConfig.parseKeyBindings(source)
        let refresh = try #require(bindings.first { $0.chord == (try? KeyChord(parsing: "cmd+alt+r")) })
        #expect(refresh.action == .reconcile)

        let table = KeyBindingTable(bindings: bindings)
        #expect(
            table.action(modifiers: [.command, .option], keyCode: UInt16(kVK_ANSI_R))
                == .reconcile
        )
    }

    @Test("current README only presents Manual Reconcile as the manual refresh entry")
    func currentReadmePresentsManualReconcile() throws {
        let readme = try String(
            contentsOf: packageRoot.appendingPathComponent("README.md"),
            encoding: .utf8
        )

        #expect(!readme.contains("retile"))
        #expect(readme.contains("spool reconcile"))
        #expect(readme.contains("action = \"reconcile\""))
        #expect(readme.contains("⌥⌘R"))
    }

    @Test("the removed retile CLI command fails explicitly and exits non-zero")
    func removedRetileCommandFails() throws {
        let binary = packageRoot.appendingPathComponent(".build/debug/spool")
        #expect(FileManager.default.isExecutableFile(atPath: binary.path))

        let process = Process()
        process.executableURL = binary
        process.arguments = ["retile"]
        let outputPipe = Pipe()
        process.standardOutput = outputPipe
        process.standardError = outputPipe

        try process.run()
        process.waitUntilExit()
        let output = String(
            data: outputPipe.fileHandleForReading.readDataToEndOfFile(),
            encoding: .utf8
        ) ?? ""

        #expect(process.terminationStatus != 0)
        #expect(output.contains("Unknown command: 'retile'"))
        #expect(!output.contains("Reconcile ran"))
    }

    @Test("current CLI help only presents Manual Reconcile as the manual refresh command")
    func currentCLIHelpPresentsManualReconcile() throws {
        let mainSource = try String(
            contentsOf: packageRoot.appendingPathComponent("Sources/spool/main.swift"),
            encoding: .utf8
        )
        let usageStart = try #require(mainSource.range(of: "Spool - Modern"))
        let usageEnd = try #require(
            mainSource.range(of: "\n    \"\"\")", range: usageStart.upperBound..<mainSource.endIndex)
        )
        let usage = mainSource[usageStart.lowerBound..<usageEnd.lowerBound]

        #expect(!usage.contains("retile"))
        #expect(usage.contains("reconcile"))
        #expect(usage.contains("⌥⌘R"))
    }

    @Test("current CLI calls its transport Local IPC rather than an undefined abbreviation")
    func currentCLIUsesLocalIPCTerminology() throws {
        let mainSource = try String(
            contentsOf: packageRoot.appendingPathComponent("Sources/spool/main.swift"),
            encoding: .utf8
        )

        let undefinedAbbreviation = "LP" + "C"
        #expect(!mainSource.contains(undefinedAbbreviation))
        #expect(mainSource.contains("Local IPC"))
    }
}
