import Foundation
import Testing
@testable import SpoolOS

@Suite("Manual Reconcile user surface")
struct ManualReconcileUserSurfaceTests {
    private var packageRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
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
        let result = try runCLI(["retile"])

        #expect(result.status != 0)
        #expect(result.output.contains("Unknown command: 'retile'"))
        #expect(!result.output.contains("Reconcile ran"))
    }

    @Test("current CLI help only presents Manual Reconcile as the manual refresh command")
    func currentCLIHelpPresentsManualReconcile() throws {
        let result = try runCLI(["--help"])

        #expect(result.status == 0)
        #expect(!result.output.contains("retile"))
        #expect(result.output.contains("Manual Reconcile"))
        #expect(result.output.contains("⌥⌘R"))
    }

    private func runCLI(_ arguments: [String]) throws -> (status: Int32, output: String) {
        let binary = packageRoot.appendingPathComponent(".build/debug/spool")
        #expect(FileManager.default.isExecutableFile(atPath: binary.path))

        let process = Process()
        process.executableURL = binary
        process.arguments = arguments
        let outputPipe = Pipe()
        process.standardOutput = outputPipe
        process.standardError = outputPipe

        try process.run()
        let output = String(
            data: outputPipe.fileHandleForReading.readDataToEndOfFile(),
            encoding: .utf8
        ) ?? ""
        process.waitUntilExit()
        return (process.terminationStatus, output)
    }
}
