import Testing
import Foundation
@testable import SpoolOS
@testable import SpoolCore
@testable import SpoolIPC

@Suite("Local IPC & RPC Protocol Tests")
struct IPCTests {

    @Test("IPCServer and IPCClient roundtrip over Unix Domain Socket")
    func testIPCRoundtrip() throws {
        let testSocket = "/tmp/spool_unit_test_\(UUID().uuidString.prefix(8)).sock"
        let server = IPCServer(socketPath: testSocket)

        server.onRPCRequest = { request in
            if request.method == "ping" {
                return RPCResponse.ok(id: request.id, data: .flat(["reply": "pong"]))
            } else if request.method == "focus" {
                let dir = request.params?["direction"] ?? "none"
                return RPCResponse.ok(id: request.id, data: .flat(["focused": dir]))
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

    @Test("manual reconcile is the only refresh RPC method")
    func testManualReconcileProtocol() {
        #expect(RPCMethod.reconcile.rawValue == "reconcile")
        #expect(RPCMethod.allCases.contains(.reconcile))
        #expect(ReconcileOutcome.ran.rawValue == "ran")
        #expect(ReconcileOutcome.queued.rawValue == "queued")
        #expect(ReconcileOutcome.disabled.rawValue == "disabled")

        // 旧的 retile 不能再被解析成已知方法；这样服务端只能把它落到 unknown method，
        // 不会误执行另一套会重建容器树的语义。
        #expect(RPCMethod(rawValue: "retile") == nil)
        #expect(!RPCMethod.allCases.contains { $0.rawValue == "retile" })
    }

    @Test("CLI treats a ran reconcile response as success")
    func reconcileRanIsSuccess() {
        let response = RPCResponse.ok(id: "1", data: .flat(["status": "ran"]))
        let result = response.reconcileResult

        #expect(result == .succeeded(.ran))
        #expect(result.exitCode == 0)
    }

    @Test("CLI treats a queued reconcile response as success")
    func reconcileQueuedIsSuccess() {
        let response = RPCResponse.ok(id: "1", data: .flat(["status": "queued"]))
        let result = response.reconcileResult

        #expect(result == .succeeded(.queued))
        #expect(result.exitCode == 0)
    }

    @Test("CLI treats a disabled reconcile response as success")
    func reconcileDisabledIsSuccess() {
        let response = RPCResponse.ok(id: "1", data: .flat(["status": "disabled"]))
        let result = response.reconcileResult

        #expect(result == .succeeded(.disabled))
        #expect(result.exitCode == 0)
    }

    @Test("IPCClient detects when daemon is not running")
    func testDaemonNotRunning() {
        let fakeSocket = "/tmp/spool_nonexistent_\(UUID().uuidString).sock"
        #expect(IPCClient.isDaemonRunning(socketPath: fakeSocket) == false)
    }

    @Test("RPC payload round-trips a nested structure through a real socket")
    func testNestedPayloadRoundtrip() throws {
        let testSocket = "/tmp/spool_unit_test_\(UUID().uuidString.prefix(8)).sock"
        let server = IPCServer(socketPath: testSocket)

        // 对象里嵌数组、数组里嵌对象：容器树那种形状的最小样本。
        let payload: RPCValue = .object([
            "tree": .array([
                .object(["id": .number(1), "leaves": .array([.string("a")])])
            ])
        ])

        server.onRPCRequest = { request in
            RPCResponse.ok(id: request.id, data: payload)
        }
        try server.start()
        defer { server.stop() }
        usleep(40_000)

        let response = try IPCClient.send(request: RPCRequest(method: "tree"), socketPath: testSocket)
        #expect(response.data == payload)
    }

    @Test("a boolean payload arrives as a boolean, not as a string")
    func testBooleanPayloadDoesNotDegrade() throws {
        let testSocket = "/tmp/spool_unit_test_\(UUID().uuidString.prefix(8)).sock"
        let server = IPCServer(socketPath: testSocket)

        server.onRPCRequest = { request in
            RPCResponse.ok(id: request.id, data: .object(["tilingEnabled": .bool(true)]))
        }
        try server.start()
        defer { server.stop() }
        usleep(40_000)

        let response = try IPCClient.send(request: RPCRequest(method: "status"), socketPath: testSocket)
        #expect(response.data?["tilingEnabled"]?.boolValue == true)
        #expect(response.data?["tilingEnabled"]?.stringValue == nil)
    }

    @Test("a numeric payload arrives as a number, not as a string")
    func testNumberPayloadDoesNotDegrade() throws {
        let testSocket = "/tmp/spool_unit_test_\(UUID().uuidString.prefix(8)).sock"
        let server = IPCServer(socketPath: testSocket)

        server.onRPCRequest = { request in
            RPCResponse.ok(id: request.id, data: .object(["managedWindows": .number(3)]))
        }
        try server.start()
        defer { server.stop() }
        usleep(40_000)

        let response = try IPCClient.send(request: RPCRequest(method: "status"), socketPath: testSocket)
        #expect(response.data?["managedWindows"]?.doubleValue == 3)
        #expect(response.data?["managedWindows"]?.stringValue == nil)
    }
}
