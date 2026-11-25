import CoreGraphics
import Foundation
import ImageIO

// Usage:
//   analyze <png> <originX> <originY> <scale> <standinW> <standinH> <windowW> <windowH> [label]
// Coordinates are screen points with a top-left origin. The png is a screenshot
// region whose top-left corner is <originX>,<originY> at <scale> device pixels
// per point. Traffic-light centers live at (16,16), (39,16), (62,16) in window
// points (research §5.1: 14pt diameter, 23pt spacing, 9pt inset).

struct Pixel {
    var r: Double
    var g: Double
    var b: Double
    var l: Double { 0.2126 * r + 0.7152 * g + 0.0722 * b }
}

func loadPixels(_ path: String) -> (width: Int, height: Int, data: [Pixel]) {
    guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
        fatalError("cannot load \(path)")
    }
    let width = image.width
    let height = image.height
    var bytes = [UInt8](repeating: 0, count: width * height * 4)
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    guard let context = CGContext(
        data: &bytes, width: width, height: height, bitsPerComponent: 8,
        bytesPerRow: width * 4, space: space,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else { fatalError("context") }
    context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    var pixels = [Pixel]()
    pixels.reserveCapacity(width * height)
    for index in stride(from: 0, to: bytes.count, by: 4) {
        let a = Double(bytes[index + 3])
        let factor = a > 0 ? 255.0 / a : 0
        pixels.append(Pixel(
            r: Double(bytes[index]) * factor,
            g: Double(bytes[index + 1]) * factor,
            b: Double(bytes[index + 2]) * factor
        ))
    }
    return (width, height, pixels)
}

func median(_ values: [Double]) -> Double {
    guard !values.isEmpty else { return 0 }
    let sorted = values.sorted()
    let middle = sorted.count / 2
    if sorted.count % 2 == 0 { return (sorted[middle - 1] + sorted[middle]) / 2 }
    return sorted[middle]
}

func percentile(_ values: [Double], _ fraction: Double) -> Double {
    guard !values.isEmpty else { return 0 }
    let sorted = values.sorted()
    let index = min(sorted.count - 1, max(0, Int((Double(sorted.count - 1) * fraction).rounded())))
    return sorted[index]
}

let args = CommandLine.arguments
guard args.count >= 9,
      let originX = Double(args[2]), let originY = Double(args[3]),
      let scale = Double(args[4]),
      let standinW = Double(args[5]), let standinH = Double(args[6]),
      let windowW = Double(args[7]), let windowH = Double(args[8]) else {
    FileHandle.standardError.write(
        "usage: analyze <png> <originX> <originY> <scale> <standinW> <standinH> <windowW> <windowH> [label]\n".data(using: .utf8)!)
    exit(2)
}
let label = args.count > 9 ? args[9] : (args[1] as NSString).lastPathComponent
// The ScreenCaptureKit window image includes the window's shadow margin, so the
// baked traffic lights sit a little further inside the image than the native
// 16pt window inset. Pass the measured centers in snapshot points to override.
let lightInsetX = args.count > 10 ? Double(args[10]) ?? 16.0 : 16.0
let lightInsetY = args.count > 11 ? Double(args[11]) ?? 16.0 : 16.0
let (width, height, pixels) = loadPixels(args[1])

let kx = standinW / windowW
let ky = standinH / windowH
let plateauW = 73.0
let plateauH = 27.0
let lightInset = 16.0
let lightSpacing = 23.0
let lightRadius = 7.0

func pixelIndex(screenX: Double, screenY: Double) -> Int? {
    let px = Int(((screenX - originX) * scale).rounded())
    let py = Int(((screenY - originY) * scale).rounded())
    guard px >= 0, px < width, py >= 0, py < height else { return nil }
    return py * width + px
}

// Background: the plateau rectangle, inset by 1pt, excluding every light disc
// plus a 1pt margin. The plateau is the fully opaque region.
let lights = [0.0, lightSpacing, 2 * lightSpacing].map { inset in
    (x: (lightInsetX + inset) * kx, y: lightInsetY * ky)
}
var backgroundL = [Double]()
var backgroundR = [Double]()
var backgroundG = [Double]()
var backgroundB = [Double]()
var y = 1.0
while y <= plateauH - 1 {
    var x = 1.0
    while x <= plateauW - 1 {
        let insideLight = lights.contains { center in
            let dx = (x - center.x) / (lightRadius * kx + 1)
            let dy = (y - center.y) / (lightRadius * ky + 1)
            return dx * dx + dy * dy <= 1
        }
        if !insideLight, let index = pixelIndex(screenX: originX + x, screenY: originY + y) {
            backgroundL.append(pixels[index].l)
            backgroundR.append(pixels[index].r)
            backgroundG.append(pixels[index].g)
            backgroundB.append(pixels[index].b)
        }
        x += 0.25
    }
    y += 0.25
}

let bgL = median(backgroundL)
let bgR = median(backgroundR)
let bgG = median(backgroundG)
let bgB = median(backgroundB)
let bgMean = backgroundL.reduce(0, +) / Double(max(1, backgroundL.count))
let bgStd = sqrt(backgroundL.reduce(0) { $0 + ($1 - bgMean) * ($1 - bgMean) } / Double(max(1, backgroundL.count)))
let deviations = backgroundL.map { abs($0 - bgL) }
let bgMad = median(deviations)

struct LightResult {
    let index: Int
    let meanL: Double
    let peakL: Double
    let meanRGB: (Double, Double, Double)
    let deltaMean: Double
    let deltaPeak: Double
    let deltaP99: Double
    let chroma: Double
}

var results = [LightResult]()
for (index, center) in lights.enumerated() {
    var values = [Double]()
    var rs = [Double]()
    var gs = [Double]()
    var bs = [Double]()
    var sy = -lightRadius * ky
    while sy <= lightRadius * ky {
        var sx = -lightRadius * kx
        while sx <= lightRadius * kx {
            let normX = sx / (lightRadius * kx)
            let normY = sy / (lightRadius * ky)
            if normX * normX + normY * normY <= 0.81,
               let pixel = pixelIndex(screenX: originX + center.x + sx, screenY: originY + center.y + sy) {
                values.append(pixels[pixel].l)
                rs.append(pixels[pixel].r)
                gs.append(pixels[pixel].g)
                bs.append(pixels[pixel].b)
            }
            sx += 0.25
        }
        sy += 0.25
    }
    let mean = values.reduce(0, +) / Double(max(1, values.count))
    let peak = values.max() ?? 0
    let meanR = median(rs)
    let meanG = median(gs)
    let meanB = median(bs)
    // Chroma is the distance of the mean colour from grey at the same luminance:
    // a residual colored light shows here even when its L delta is small.
    let grey = 0.2126 * meanR + 0.7152 * meanG + 0.0722 * meanB
    let chroma = sqrt(pow(meanR - grey, 2) + pow(meanG - grey, 2) + pow(meanB - grey, 2))
    results.append(LightResult(
        index: index,
        meanL: mean,
        peakL: peak,
        meanRGB: (meanR, meanG, meanB),
        deltaMean: mean - bgL,
        deltaPeak: peak - bgL,
        deltaP99: percentile(values, 0.99) - bgL,
        chroma: chroma
    ))
}

let names = ["close", "minimize", "fullscreen"]
var lightJSON = [String]()
for result in results {
    let center = lights[result.index]
    var fields = [String]()
    fields.append("\"light\":\"\(names[result.index])\"")
    fields.append("\"center_pt\":[\(String(format: "%.2f", center.x)),\(String(format: "%.2f", center.y))]")
    fields.append("\"mean_rgb\":[\(String(format: "%.1f", result.meanRGB.0)),\(String(format: "%.1f", result.meanRGB.1)),\(String(format: "%.1f", result.meanRGB.2))]")
    fields.append("\"mean_l\":\(String(format: "%.3f", result.meanL))")
    fields.append("\"peak_l\":\(String(format: "%.3f", result.peakL))")
    fields.append("\"delta_mean\":\(String(format: "%.3f", result.deltaMean))")
    fields.append("\"delta_peak\":\(String(format: "%.3f", result.deltaPeak))")
    fields.append("\"delta_p99\":\(String(format: "%.3f", result.deltaP99))")
    fields.append("\"chroma\":\(String(format: "%.3f", result.chroma))")
    lightJSON.append("{" + fields.joined(separator: ",") + "}")
}

var report = [String]()
report.append("\"label\":\"\(label)\"")
report.append("\"image\":\"\(args[1])\"")
report.append("\"k\":[\(String(format: "%.4f", kx)),\(String(format: "%.4f", ky))]")
report.append("\"background_l\":\(String(format: "%.3f", bgL))")
report.append("\"background_rgb\":[\(String(format: "%.1f", bgR)),\(String(format: "%.1f", bgG)),\(String(format: "%.1f", bgB))]")
report.append("\"background_mean_l\":\(String(format: "%.3f", bgMean))")
report.append("\"background_std_l\":\(String(format: "%.3f", bgStd))")
report.append("\"background_mad_l\":\(String(format: "%.3f", bgMad))")
report.append("\"background_samples\":\(backgroundL.count)")
report.append("\"lights\":[\(lightJSON.joined(separator: ","))]")
print("{" + report.joined(separator: ",") + "}")
