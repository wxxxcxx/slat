import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

// Usage: crop <input.png> <output.png> <x> <y> <w> <h> [scale]
// Crops a pixel rectangle from the top-left origin and optionally scales it
// with nearest-neighbour-friendly high interpolation.
let args = CommandLine.arguments
guard args.count >= 7,
      let x = Int(args[3]), let y = Int(args[4]),
      let w = Int(args[5]), let h = Int(args[6]) else {
    FileHandle.standardError.write("usage: crop <in> <out> <x> <y> <w> <h> [scale]\n".data(using: .utf8)!)
    exit(2)
}
let scale = args.count > 7 ? Double(args[7]) ?? 1 : 1
guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: args[1]) as CFURL, nil),
      let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
      let cropped = image.cropping(to: CGRect(x: x, y: y, width: w, height: h)) else {
    fatalError("cannot crop")
}
let outW = Int(Double(w) * scale), outH = Int(Double(h) * scale)
let space = CGColorSpace(name: CGColorSpace.sRGB)!
let context = CGContext(data: nil, width: outW, height: outH, bitsPerComponent: 8,
                        bytesPerRow: outW * 4, space: space,
                        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
context.interpolationQuality = .none
context.draw(cropped, in: CGRect(x: 0, y: 0, width: outW, height: outH))
guard let output = context.makeImage(),
      let destination = CGImageDestinationCreateWithURL(
        URL(fileURLWithPath: args[2]) as CFURL, UTType.png.identifier as CFString, 1, nil) else {
    fatalError("cannot write")
}
CGImageDestinationAddImage(destination, output, nil)
CGImageDestinationFinalize(destination)
