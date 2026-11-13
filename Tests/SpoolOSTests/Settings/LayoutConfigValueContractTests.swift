import Foundation
import Testing
import SpoolSettings

/// The public JSON decoding contract for layout configuration values.
@Suite("LayoutConfig value contract")
struct LayoutConfigValueContractTests {

    struct FocusWrappingCase: Sendable {
        let jsonValue: String
        let expected: FocusWrapping
    }

    @Test("a full configuration decodes every field")
    func fullConfiguration() throws {
        let json = """
        {
          "padding": { "top": 10, "bottom": 20, "left": 30, "right": 40 },
          "gap": 8,
          "backdropSpread": 4,
          "offscreenCorner": "left",
          "iconOnlyThreshold": { "width": 120, "height": 90 },
          "snapshotRefreshIntervalMs": 250,
          "minContainerSize": { "width": 60, "height": 70 },
          "windowCornerRadius": 6,
          "focusWrapping": "force"
        }
        """

        let config = try decode(json)
        #expect(config.padding == LayoutPadding(top: 10, bottom: 20, left: 30, right: 40))
        #expect(config.gap == 8)
        #expect(config.backdropSpread == 4)
        #expect(config.offscreenCorner == .left)
        #expect(config.iconOnlyThreshold == Size(width: 120, height: 90))
        #expect(config.snapshotRefreshIntervalMs == 250)
        #expect(config.minContainerSize == Size(width: 60, height: 70))
        #expect(config.windowCornerRadius == 6)
        #expect(config.focusWrapping == .force)
    }

    @Test("encoding and decoding a full configuration preserves the value")
    func roundTrip() throws {
        let config = LayoutConfig(
            padding: LayoutPadding(top: 1, bottom: 2, left: 3, right: 4),
            gap: 20,
            backdropSpread: 9,
            offscreenCorner: .bottomLeft,
            iconOnlyThreshold: Size(width: 77, height: 88),
            snapshotRefreshIntervalMs: 125,
            minContainerSize: Size(width: 33, height: 44),
            windowCornerRadius: 5,
            focusWrapping: .workspace
        )

        let data = try JSONEncoder().encode(config)
        #expect(try JSONDecoder().decode(LayoutConfig.self, from: data) == config)
    }

    @Test("partial configuration keeps defaults and derives backdrop spread from gap")
    func partialConfiguration() throws {
        let defaults = LayoutConfig.default
        let config = try decode(#"{"gap":30,"focusWrapping":"workspace"}"#)

        #expect(config.gap == 30)
        #expect(config.backdropSpread == 15)
        #expect(config.focusWrapping == .workspace)
        #expect(config.padding == defaults.padding)
        #expect(config.offscreenCorner == defaults.offscreenCorner)
        #expect(config.iconOnlyThreshold == defaults.iconOnlyThreshold)
        #expect(config.snapshotRefreshIntervalMs == defaults.snapshotRefreshIntervalMs)
        #expect(config.minContainerSize == defaults.minContainerSize)
        #expect(config.windowCornerRadius == defaults.windowCornerRadius)
        #expect(config.keyBindings == defaults.keyBindings)
    }

    @Test("a partial padding block defaults omitted sides")
    func partialPadding() throws {
        #expect(try decode(#"{"padding":{"top":4}}"#).padding == LayoutPadding(top: 4, bottom: 12, left: 12, right: 12))
    }

    @Test("unknown fields are ignored")
    func unknownFields() throws {
        let config = try decode(#"{"unknownField":123,"future":{"nested":[1,2]},"focusWrapping":"yes"}"#)
        #expect(config.focusWrapping == .on)
    }

    @Test(
        "focus wrapping accepts i3 names, canonical names, and booleans",
        arguments: [
            FocusWrappingCase(jsonValue: #""yes""#, expected: .on),
            FocusWrappingCase(jsonValue: #""on""#, expected: .on),
            FocusWrappingCase(jsonValue: #"true"#, expected: .on),
            FocusWrappingCase(jsonValue: #""no""#, expected: .off),
            FocusWrappingCase(jsonValue: #""off""#, expected: .off),
            FocusWrappingCase(jsonValue: #"false"#, expected: .off),
            FocusWrappingCase(jsonValue: #""force""#, expected: .force),
            FocusWrappingCase(jsonValue: #""workspace""#, expected: .workspace),
        ]
    )
    func focusWrappingInputs(entry: FocusWrappingCase) throws {
        #expect(try decode(#"{"focusWrapping":\#(entry.jsonValue)}"#).focusWrapping == entry.expected)
    }

    @Test(
        "invalid enums and field types reject the complete document",
        arguments: [
            #"{"focusWrapping":"sometimes"}"#,
            #"{"offscreenCorner":"nowhere"}"#,
            #"{"gap":"wide"}"#,
            #"{"iconOnlyThreshold":{"width":200}}"#,
            #"{"snapshotRefreshIntervalMs":1.5}"#,
            #"{"padding":12}"#,
        ]
    )
    func invalidDocuments(json: String) {
        #expect(throws: DecodingError.self) {
            try decode(json)
        }
    }

    @Test("the built-in default keeps focus wrapping off")
    func defaultFocusWrapping() {
        #expect(LayoutConfig().focusWrapping == .off)
        #expect(LayoutConfig.default.focusWrapping == .off)
    }

    private func decode(_ json: String) throws -> LayoutConfig {
        try JSONDecoder().decode(LayoutConfig.self, from: Data(json.utf8))
    }
}
