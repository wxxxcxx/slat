import CoreGraphics
import Foundation
import ImageIO

// Usage: profile <png> <axis: x|y> <fixed-coordinate-px> <from-px> <to-px>
// Prints L for every pixel along the line, then the maximum adjacent jump.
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

let args = CommandLine.arguments
let (width, height, bytes) = load(args[1])
let axis = args[2]
let fixed = Int(args[3])!
let from = Int(args[4])!, to = Int(args[5])!
func l(_ x: Int, _ y: Int) -> Double {
    let o = (y * width + x) * 4
    return 0.2126 * Double(bytes[o]) + 0.7152 * Double(bytes[o + 1]) + 0.0722 * Double(bytes[o + 2])
}
var values: [(Int, Double)] = []
let step = to >= from ? 1 : -1
var i = from
while i != to + step {
    if axis == "x", i >= 0, i < width, fixed >= 0, fixed < height { values.append((i, l(i, fixed))) }
    if axis == "y", i >= 0, i < height, fixed >= 0, fixed < width { values.append((i, l(fixed, i))) }
    i += step
}
var maxJump = 0.0
var maxAt = 0
for (index, value) in values.enumerated() where index > 0 {
    let jump = abs(value.1 - values[index - 1].1)
    if jump > maxJump { maxJump = jump; maxAt = value.0 }
}
let text = values.map { String(format: "%d:%.1f", $0.0, $0.1) }.joined(separator: " ")
print("max_adjacent_jump=\(String(format: "%.2f", maxJump)) at_px=\(maxAt)")
print(text)
