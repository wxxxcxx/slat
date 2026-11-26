import Foundation

@main
struct ContractCheck {
    static func data(_ directory: URL, _ name: String) throws -> Data {
        try Data(contentsOf: directory.appendingPathComponent(name))
    }

    static func main() throws {
        let directory = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let decoder = JSONDecoder()

        let noParams = try decoder.decode(
            RPCRequest.self,
            from: data(directory, "request-no-params.json")
        )
        precondition(noParams.method == "status")
        precondition(noParams.params == nil)

        let params = try decoder.decode(
            RPCRequest.self,
            from: data(directory, "request-params.json")
        )
        precondition(params.params?["direction"] == "left")

        let success = try decoder.decode(
            RPCResponse.self,
            from: data(directory, "response-success-nested.json")
        )
        precondition(success.success)
        precondition(
            success.data == .object([
                "nested": .array([.number(1), .bool(true), .string("value"), .null]),
                "object": .object(["ok": .bool(true)]),
            ])
        )

        let unknownMethod = try decoder.decode(
            RPCRequest.self,
            from: data(directory, "request-unknown-method.json")
        )
        precondition(unknownMethod.method == "retile")
        let unknownEncoded = try JSONEncoder().encode(unknownMethod)
        let unknownRoundTrip = try decoder.decode(RPCRequest.self, from: unknownEncoded)
        precondition(unknownRoundTrip.method == "retile")
        precondition(unknownRoundTrip.params?["direction"] == "left")

        let unknownRequest = try decoder.decode(
            RPCRequest.self,
            from: data(directory, "request-with-unknown-field.json")
        )
        precondition(unknownRequest.method == "focus")
        precondition(unknownRequest.params?["direction"] == "left")

        let successEncoded = try JSONEncoder().encode(success)
        let successRoundTrip = try decoder.decode(RPCResponse.self, from: successEncoded)
        precondition(successRoundTrip.id == success.id)
        precondition(successRoundTrip.success == success.success)
        precondition(successRoundTrip.data == success.data)
        precondition(successRoundTrip.error == success.error)
        let successObject = try unwrapJSONObject(successEncoded)
        precondition(successObject["error"] == nil)

        let failure = try decoder.decode(
            RPCResponse.self,
            from: data(directory, "response-failure.json")
        )
        let encoded = try JSONEncoder().encode(failure)
        let object = try unwrapJSONObject(encoded)
        precondition(object["data"] == nil)
        precondition(object["error"] as? String == "Unknown RPC method 'retile'")

        let forward = try decoder.decode(
            RPCResponse.self,
            from: data(directory, "response-with-unknown-field.json")
        )
        precondition(forward.success)

        let floatingMove = FloatingMove(dx: 12.5, dy: -24)
        precondition(floatingMove.dx == 12.5 && floatingMove.dy == -24)
        precondition(RPCMethod.floatingMove.rawValue == "floatingMove")
        // Every new RPC method used to force a manual count edit here, and the
        // count drifted when rulesExplain/rulesUndo landed. The generated enum
        // is checked against Rust by scripts/check-ipc-schema; this fixture
        // only needs the rule methods the App client now consumes.
        precondition(RPCMethod.allCases.contains(.rulesExplain))
        precondition(RPCMethod.allCases.contains(.rulesUndo))
        print("Swift IPC contract checks passed.")
    }

    static func unwrapJSONObject(_ data: Data) throws -> [String: Any] {
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw NSError(domain: "ContractCheck", code: 1)
        }
        return object
    }
}
