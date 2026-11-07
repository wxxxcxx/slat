import Foundation
import CoreGraphics
import AppKit

/// A strongly-typed representation of a captured window image.
public struct WindowScreenshot: Sendable {
    /// The raw PNG data representing the image.
    public let data: Data

    /// The pixel width of the captured image.
    public let pixelWidth: Int

    /// The pixel height of the captured image.
    public let pixelHeight: Int

    /// The dimensions of the image represented as a `Size`.
    public var size: Size {
        Size(width: Double(pixelWidth), height: Double(pixelHeight))
    }

    public init(data: Data, pixelWidth: Int, pixelHeight: Int) {
        self.data = data
        self.pixelWidth = pixelWidth
        self.pixelHeight = pixelHeight
    }

    /// Initializes a `WindowScreenshot` from a native `CGImage`.
    public init?(cgImage: CGImage) {
        let bitmapRep = NSBitmapImageRep(cgImage: cgImage)
        guard let pngData = bitmapRep.representation(using: .png, properties: [:]) else {
            return nil
        }
        self.data = pngData
        self.pixelWidth = cgImage.width
        self.pixelHeight = cgImage.height
    }

    /// Writes the screenshot PNG data to the specified file URL.
    public func write(to url: URL) throws {
        try data.write(to: url, options: .atomic)
    }

    /// Converts the screenshot to a native AppKit `NSImage`.
    public func asNSImage() -> NSImage? {
        NSImage(data: data)
    }

    /// Converts the screenshot to a native `CGImage`.
    public func asCGImage() -> CGImage? {
        guard let provider = CGDataProvider(data: data as CFData) else { return nil }
        return CGImage(
            pngDataProviderSource: provider,
            decode: nil,
            shouldInterpolate: true,
            intent: .defaultIntent
        )
    }
}
