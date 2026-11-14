import AppKit
import Testing
@testable import SpoolAppCore
@testable import SpoolIPC

@MainActor
private final class RecordingMenuRPCTransport: MenuRPCTransport {
    var requests: [RPCRequest] = []

    func isDaemonRunning() -> Bool { true }

    func send(_ request: RPCRequest, timeoutSeconds: Int) throws -> RPCResponse {
        requests.append(request)
        return RPCResponse.ok(id: request.id)
    }
}

@Suite("Menu bar commands")
@MainActor
struct MenuTests {
    @Test("the refresh menu item is Reconcile and sends the reconcile RPC")
    func reconcileMenuItemSendsRPC() throws {
        let transport = RecordingMenuRPCTransport()
        let delegate = AppDelegate(transport: transport)
        let menu = delegate.makeMenu()

        let item = try #require(menu.items.first { $0.title == "Reconcile" })
        #expect(!menu.items.contains { $0.title.contains("Retile") })
        #expect(item.keyEquivalent == "r")
        #expect(item.keyEquivalentModifierMask == [.option, .command])

        let target = try #require(item.target as? NSObject)
        let action = try #require(item.action)
        #expect(target.responds(to: action))
        target.perform(action, with: item)

        #expect(transport.requests.map(\.method) == [RPCMethod.reconcile.rawValue])
    }
}
