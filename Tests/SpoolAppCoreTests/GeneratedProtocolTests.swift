import Foundation
import Testing
@testable import SpoolIPCClient

@Suite("Generated Local IPC protocol")
struct GeneratedProtocolTests {
    @Test("generated RPC method is Codable and uses the Rust wire spelling")
    func generatedMethodIsCodable() throws {
        let encoded = try JSONEncoder().encode(RPCMethod.toggleFloating)
        #expect(String(decoding: encoded, as: UTF8.self) == "\"toggleFloating\"")
    }
}
