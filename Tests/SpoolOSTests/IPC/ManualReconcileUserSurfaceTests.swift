import Foundation
import Testing
@testable import SpoolOS
import SpoolIPC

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

    @Test("CLI reconcile reports a real socket response as user-visible success")
    func reconcileUsesSocketResponseForUserVisibleSuccess() throws {
        let socketPath = "/tmp/spool_cli_reconcile_\(UUID().uuidString.prefix(8)).sock"
        let server = IPCServer(socketPath: socketPath)
        server.onRPCRequest = { request in
            guard request.method == RPCMethod.reconcile.rawValue else {
                return RPCResponse.failure(id: request.id, message: "unexpected method")
            }
            return RPCResponse.reconcile(id: request.id, status: .queued)
        }
        try server.start()
        defer { server.stop() }
        usleep(40_000)

        let result = try runCLI(
            ["reconcile"],
            environment: ["SPOOL_SOCKET_PATH": socketPath]
        )

        #expect(result.status == 0)
        #expect(result.output.contains("Reconcile queued until layout gates open."))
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

    private func runCLI(
        _ arguments: [String],
        environment: [String: String] = [:]
    ) throws -> (status: Int32, output: String) {
        let binary = packageRoot.appendingPathComponent(".build/debug/spool")
        #expect(FileManager.default.isExecutableFile(atPath: binary.path))

        let process = Process()
        process.executableURL = binary
        process.arguments = arguments
        process.environment = ProcessInfo.processInfo.environment.merging(environment) { _, override in
            override
        }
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
