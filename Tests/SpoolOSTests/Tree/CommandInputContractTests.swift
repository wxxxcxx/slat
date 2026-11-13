import Testing
@testable import SpoolCore
import SpoolIPC

/// The user-facing command words and their RPC wire names, kept in one place so the
/// tree-behavior suites do not repeat the same spelling contract.
@Suite("Command input contract")
struct CommandInputContractTests {
    @Test("direction words form one case-insensitive table")
    func directionWords() {
        let accepted: [(String, Direction)] = [
            ("left", .left), ("h", .left),
            ("right", .right), ("l", .right),
            ("up", .up), ("k", .up),
            ("down", .down), ("j", .down),
        ]

        for (word, direction) in accepted {
            #expect(Direction.parseCommandWord(word) == direction)
            #expect(Direction.parseCommandWord(word.uppercased()) == direction)
            #expect(Direction.parseCommandWord(word.capitalized) == direction)
        }
        for rejected in ["", "diagonal", "leftt", "4200123"] {
            #expect(Direction.parseCommandWord(rejected) == nil)
        }
    }

    @Test("orientation words form one case-insensitive table")
    func orientationWords() {
        let accepted: [(String, SplitOrientation)] = [
            ("horizontal", .horizontal),
            ("vertical", .vertical),
        ]

        for (word, orientation) in accepted {
            #expect(SplitOrientation.parseCommandWord(word) == orientation)
            #expect(SplitOrientation.parseCommandWord(word.uppercased()) == orientation)
            #expect(SplitOrientation.parseCommandWord(word.capitalized) == orientation)
        }
        for rejected in ["", "diagonal", "horiz", "vert", "h", "v", "4300101"] {
            #expect(SplitOrientation.parseCommandWord(rejected) == nil)
        }
    }

    @Test("RPC wire names are stable and unique")
    func rpcWireNames() {
        let expected: [(RPCMethod, String)] = [
            (.status, "status"),
            (.reconcile, "reconcile"),
            (.focus, "focus"),
            (.toggle, "toggle"),
            (.rescue, "rescue"),
            (.swap, "swap"),
            (.layout, "layout"),
            (.quit, "quit"),
            (.moveWindow, "moveWindow"),
            (.resizeWindow, "resizeWindow"),
            (.toggleFloating, "toggleFloating"),
        ]

        for (method, rawValue) in expected {
            #expect(method.rawValue == rawValue)
            #expect(RPCMethod(rawValue: rawValue) == method)
        }

        let rawValues = RPCMethod.allCases.map(\.rawValue)
        #expect(Set(rawValues) == Set(expected.map { $0.1 }))
        #expect(Set(rawValues).count == rawValues.count)
    }
}
