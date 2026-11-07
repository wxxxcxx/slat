import Foundation
import CoreGraphics
import AppKit

/// High-level options for capturing window screenshots.
public struct CaptureOptions: Sendable {
    /// Whether to exclude the window drop shadow from the captured image. Default is `true`.
    public var ignoreFraming: Bool

    /// Whether to capture at the display's native resolution (e.g. 2x on Retina displays). Default is `true`.
    public var bestResolution: Bool

    /// Optional sub-rectangle of the window to capture. Defaults to `nil` (entire window).
    public var customBounds: Rect?

    public init(
        ignoreFraming: Bool = true,
        bestResolution: Bool = true,
        customBounds: Rect? = nil
    ) {
        self.ignoreFraming = ignoreFraming
        self.bestResolution = bestResolution
        self.customBounds = customBounds
    }

    public static let `default` = CaptureOptions(ignoreFraming: true, bestResolution: true)
    public static let withShadow = CaptureOptions(ignoreFraming: false, bestResolution: true)
}

/// Provides window screenshot capture APIs decoupled from platform-native graphics frameworks.
enum WindowCapture {

    /// Captures a screenshot of the specified window returning a wrapped `WindowScreenshot`.
    /// - Parameters:
    ///   - windowID: The `WindowID` of the target window.
    ///   - options: Capture options.
    /// - Returns: A `WindowScreenshot` if capture succeeds, or `nil`.
    static func capture(
        windowID: WindowID,
        options: CaptureOptions = .default
    ) -> WindowScreenshot? {
        var imageOptions: CGWindowImageOption = []
        if options.ignoreFraming {
            imageOptions.insert(.boundsIgnoreFraming)
        }
        if options.bestResolution {
            imageOptions.insert(.bestResolution)
        } else {
            imageOptions.insert(.nominalResolution)
        }

        let cgBounds = options.customBounds?.cgRect ?? .null

        guard let cgImage = CGWindowListCreateImage(
            cgBounds,
            .optionIncludingWindow,
            windowID.rawValue,
            imageOptions
        ) else {
            return nil
        }

        return WindowScreenshot(cgImage: cgImage)
    }

    /// Captures a screenshot of the specified window and encodes it into PNG image data.
    public static func captureAsPNGData(
        windowID: WindowID,
        options: CaptureOptions = .default
    ) -> Data? {
        capture(windowID: windowID, options: options)?.data
    }
}
