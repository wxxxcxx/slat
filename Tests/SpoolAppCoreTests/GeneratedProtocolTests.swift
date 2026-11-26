import Foundation
import Testing
@testable import SpoolIPCClient

@Suite("Generated Local IPC protocol")
struct GeneratedProtocolTests {
    @Test("generated RPC method is Codable and uses the Rust wire spelling")
    func generatedMethodIsCodable() throws {
        let encoded = try JSONEncoder().encode(RPCMethod.floatingMove)
        #expect(String(decoding: encoded, as: UTF8.self) == "\"floatingMove\"")
        #expect(FloatingMove(dx: 24, dy: -24).dx == 24)
    }
}
