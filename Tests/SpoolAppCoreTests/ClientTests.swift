import Foundation
import Testing
@testable import SpoolIPCClient

@Suite("App IPC client")
struct ClientTests {
    @Test("the client treats an absent socket as daemon-not-running")
    func absentSocketIsNotRunning() {
        let socketPath = "/tmp/spool-nonexistent-\(UUID().uuidString).sock"
        #expect(SpoolIPCClient.isDaemonRunning(socketPath: socketPath) == false)
    }

    @Test("RPC payloads preserve nested JSON value shapes")
    func nestedPayloadRoundTrip() throws {
        let payload: RPCValue = .object([
            "nested": .array([.number(1), .bool(true), .string("value"), .null]),
            "object": .object(["ok": .bool(true), "count": .number(2)]),
        ])

        let encoded = try JSONEncoder().encode(payload)
        let decoded = try JSONDecoder().decode(RPCValue.self, from: encoded)
        #expect(decoded == payload)
    }

    @Test("generated response DTO decodes boolean and numeric fields without string coercion")
    func responseValueTypesDoNotDegrade() throws {
        let data = Data(#"{"id":"1","success":true,"data":{"enabled":true,"count":3}}"#.utf8)
        let response = try JSONDecoder().decode(RPCResponse.self, from: data)

        #expect(response.data?["enabled"]?.boolValue == true)
        #expect(response.data?["count"]?.doubleValue == 3)
        #expect(response.data?["count"]?.stringValue == nil)
    }

    @Test("the App request convenience initializer creates a fresh generated request")
    func requestConvenienceUsesGeneratedShape() {
        let first = RPCRequest(method: RPCMethod.focus.rawValue, params: ["direction": "left"])
        let second = RPCRequest(method: RPCMethod.focus.rawValue)

        #expect(first.id != second.id)
        #expect(first.method == "focus")
        #expect(first.params == ["direction": "left"])
    }

    @Test("response convenience constructors use the generated optional-field semantics")
    func responseConvenienceConstructors() throws {
        let success = RPCResponse.ok(id: "ok", data: .flat(["status": "ran"]))
        let failure = RPCResponse.failure(id: "bad", message: "no daemon")
        let successJSON = try unwrapJSONObject(JSONEncoder().encode(success))
        let failureJSON = try unwrapJSONObject(JSONEncoder().encode(failure))

        #expect(success.success)
        #expect(successJSON["error"] == nil)
        #expect(failure.success == false)
        #expect(failureJSON["data"] == nil)
        #expect(failure.error == "no daemon")
    }

    private func unwrapJSONObject(_ data: Data) throws -> [String: Any] {
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw NSError(domain: "ClientTests", code: 1)
        }
        return object
    }
}
