import Testing
import Foundation
@testable import SpoolKit
@testable import SpoolCore
@testable import SpoolIPC

@Suite("LPC / Local IPC & RPC Protocol Tests")
struct IPCTests {

    @Test("IPCServer and IPCClient roundtrip over Unix Domain Socket")
    func testIPCRoundtrip() throws {
        let testSocket = "/tmp/spool_unit_test_\(UUID().uuidString.prefix(8)).sock"
        let server = IPCServer(socketPath: testSocket)

        server.onRPCRequest = { request in
            if request.method == "ping" {
                return RPCResponse.ok(id: request.id, data: ["reply": "pong"])
            } else if request.method == "focus" {
                let dir = request.params?["direction"] ?? "none"
                return RPCResponse.ok(id: request.id, data: ["focused": dir])
            }
            return RPCResponse.failure(id: request.id, message: "unknown method")
        }

        try server.start()
        defer { server.stop() }

        // Give the background listener a brief moment to start accept loop
        usleep(40_000)

        // Test ping
        let pingReq = RPCRequest(method: "ping")
        let pingResp = try IPCClient.send(request: pingReq, socketPath: testSocket)
        #expect(pingResp.success == true)
        #expect(pingResp.data?["reply"] == "pong")

        // Test focus with params
        let focusReq = RPCRequest(method: "focus", params: ["direction": "left"])
        let focusResp = try IPCClient.send(request: focusReq, socketPath: testSocket)
        #expect(focusResp.success == true)
        #expect(focusResp.data?["focused"] == "left")

        // Test unknown method
        let unknownReq = RPCRequest(method: "nonexistent")
        let unknownResp = try IPCClient.send(request: unknownReq, socketPath: testSocket)
        #expect(unknownResp.success == false)
        #expect(unknownResp.error == "unknown method")
    }

    @Test("IPCClient detects when daemon is not running")
    func testDaemonNotRunning() {
        let fakeSocket = "/tmp/spool_nonexistent_\(UUID().uuidString).sock"
        #expect(IPCClient.isDaemonRunning(socketPath: fakeSocket) == false)
    }
}
