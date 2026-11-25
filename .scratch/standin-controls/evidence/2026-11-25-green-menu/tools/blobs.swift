import CoreGraphics
import Foundation
import ImageIO

// Usage: blobs <png>  — reports centroids of the stand-in control colours.
func load(_ path: String) -> (Int, Int, [UInt8]) {
    guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { fatalError("load") }
    let width = image.width, height = image.height
    var bytes = [UInt8](repeating: 0, count: width * height * 4)
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    let context = CGContext(data: &bytes, width: width, height: height, bitsPerComponent: 8,
                            bytesPerRow: width * 4, space: space,
                            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    return (width, height, bytes)
}

let (width, height, bytes) = load(CommandLine.arguments[1])
struct Blob { var count = 0; var sx = 0.0; var sy = 0.0; var minX = Int.max; var maxX = 0; var minY = Int.max; var maxY = 0 }
var blobs: [String: Blob] = ["red": Blob(), "yellow": Blob(), "green": Blob()]
for y in 0..<min(height, 120) {
    for x in 0..<min(width, 300) {
        let o = (y * width + x) * 4
        let r = Int(bytes[o]), g = Int(bytes[o + 1]), b = Int(bytes[o + 2])
        var name: String?
        if r > 190, g < 140, b < 130 { name = "red" }
        else if r > 190, g > 150, b < 110 { name = "yellow" }
        else if g > 150, r < 130, b < 130 { name = "green" }
        if let name {
            var blob = blobs[name]!
            blob.count += 1; blob.sx += Double(x); blob.sy += Double(y)
            blob.minX = min(blob.minX, x); blob.maxX = max(blob.maxX, x)
            blob.minY = min(blob.minY, y); blob.maxY = max(blob.maxY, y)
            blobs[name] = blob
        }
    }
}
for name in ["red", "yellow", "green"] {
    let blob = blobs[name]!
    guard blob.count > 0 else { print("\(name): none"); continue }
    let cx = blob.sx / Double(blob.count) / 2, cy = blob.sy / Double(blob.count) / 2
    let w = Double(blob.maxX - blob.minX + 1) / 2, h = Double(blob.maxY - blob.minY + 1) / 2
    print(String(format: "%@: center_pt=(%.2f,%.2f) extent_pt=%.2fx%.2f pixels=%d", name, cx, cy, w, h, blob.count))
}
