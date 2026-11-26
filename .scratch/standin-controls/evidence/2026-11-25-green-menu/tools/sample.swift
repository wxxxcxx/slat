import CoreGraphics
import Foundation
import ImageIO

// Usage: sample <png> <x,y,radius> [<x,y,radius> ...]  (pixel coordinates)
func load(_ path: String) -> (Int, Int, [UInt8]) {
    guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
        fatalError("cannot load \(path)")
    }
    let width = image.width, height = image.height
    var bytes = [UInt8](repeating: 0, count: width * height * 4)
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    let context = CGContext(data: &bytes, width: width, height: height, bitsPerComponent: 8,
                            bytesPerRow: width * 4, space: space,
                            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    return (width, height, bytes)
}

let args = CommandLine.arguments
let (width, height, bytes) = load(args[1])
for spec in args.dropFirst(2) {
    let parts = spec.split(separator: ",").compactMap { Double($0) }
    guard parts.count == 3 else { continue }
    let (cx, cy, radius) = (parts[0], parts[1], parts[2])
    var rs = [Double](), gs = [Double](), bs = [Double]()
    var y = -radius
    while y <= radius {
        var x = -radius
        while x <= radius {
            if x * x + y * y <= radius * radius {
                let px = Int((cx + x).rounded()), py = Int((cy + y).rounded())
                if px >= 0, px < width, py >= 0, py < height {
                    let offset = (py * width + px) * 4
                    rs.append(Double(bytes[offset]))
                    gs.append(Double(bytes[offset + 1]))
                    bs.append(Double(bytes[offset + 2]))
                }
            }
            x += 0.5
        }
        y += 0.5
    }
    let mean = { (values: [Double]) in values.reduce(0, +) / Double(max(1, values.count)) }
    let (r, g, b) = (mean(rs), mean(gs), mean(bs))
    let l = 0.2126 * r + 0.7152 * g + 0.0722 * b
    print(String(format: "%@ rgb=(%.1f,%.1f,%.1f) L=%.2f", spec, r, g, b, l))
}
