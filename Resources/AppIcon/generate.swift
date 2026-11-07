#!/usr/bin/env swift
import Foundation
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers
import AppKit

// =============================================================================
// Spool macOS AppIcon Generator & Producer
// Generates candidates (1024x1024), full Apple standard .iconset (10 sizes),
// and compiles AppIcon.icns via iconutil.
// =============================================================================

// MARK: - Color & Drawing Utilities

func color(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1.0) -> CGColor {
    return CGColor(red: r, green: g, blue: b, alpha: a)
}

func hexColor(_ hex: UInt32, alpha: CGFloat = 1.0) -> CGColor {
    let r = CGFloat((hex >> 16) & 0xFF) / 255.0
    let g = CGFloat((hex >> 8) & 0xFF) / 255.0
    let b = CGFloat(hex & 0xFF) / 255.0
    return CGColor(red: r, green: g, blue: b, alpha: alpha)
}

func createLinearGradient(colors: [CGColor], locations: [CGFloat]) -> CGGradient {
    let colorSpace = CGColorSpaceCreateDeviceRGB()
    return CGGradient(colorsSpace: colorSpace, colors: colors as CFArray, locations: locations)!
}

func savePNG(image: CGImage, to path: String) {
    let url = URL(fileURLWithPath: path) as CFURL
    guard let dest = CGImageDestinationCreateWithURL(url, UTType.png.identifier as CFString, 1, nil) else {
        fatalError("Failed to create CGImageDestination for \(path)")
    }
    CGImageDestinationAddImage(dest, image, nil)
    guard CGImageDestinationFinalize(dest) else {
        fatalError("Failed to finalize PNG write to \(path)")
    }
}

func createContext(size: Int) -> CGContext {
    let colorSpace = CGColorSpaceCreateDeviceRGB()
    let bitmapInfo = CGImageAlphaInfo.premultipliedLast.rawValue
    guard let ctx = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: size * 4, space: colorSpace, bitmapInfo: bitmapInfo) else {
        fatalError("Failed to allocate CGContext for size \(size)")
    }
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)
    ctx.interpolationQuality = .high
    
    // Flip coordinate system so (0,0) is top-left
    ctx.translateBy(x: 0, y: CGFloat(size))
    ctx.scaleBy(x: 1.0, y: -1.0)
    return ctx
}

// Full-bleed background canvas (no manual squircle clipping, system handles corners)
func drawCanvasBackground(ctx: CGContext, size: CGFloat) {
    ctx.saveGState()
    let s = size / 1024.0
    
    // Deep cosmic slate gradient
    let bgColors = [hexColor(0x231E38), hexColor(0x161426), hexColor(0x0C0B14)]
    let bgGrad = createLinearGradient(colors: bgColors, locations: [0.0, 0.55, 1.0])
    ctx.drawLinearGradient(bgGrad, start: CGPoint(x: 100 * s, y: 100 * s), end: CGPoint(x: 924 * s, y: 924 * s), options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
    
    // Ambient directional glow from top-left (macOS signature lighting)
    let radialColors = [hexColor(0x7C3AED, alpha: 0.18), hexColor(0x4F46E5, alpha: 0.08), hexColor(0x0C0B14, alpha: 0.0)]
    let radialGrad = createLinearGradient(colors: radialColors, locations: [0.0, 0.45, 1.0])
    ctx.drawRadialGradient(radialGrad, startCenter: CGPoint(x: 340 * s, y: 340 * s), startRadius: 0, endCenter: CGPoint(x: 340 * s, y: 340 * s), endRadius: 650 * s, options: [.drawsAfterEndLocation])
    
    // Subtle top specular edge highlight
    let topGrad = createLinearGradient(colors: [hexColor(0xFFFFFF, alpha: 0.12), hexColor(0xFFFFFF, alpha: 0.0)], locations: [0.0, 1.0])
    ctx.saveGState()
    ctx.clip(to: CGRect(x: 0, y: 0, width: size, height: 3 * s))
    ctx.drawLinearGradient(topGrad, start: CGPoint(x: 200 * s, y: 0), end: CGPoint(x: 824 * s, y: 0), options: [])
    ctx.restoreGState()
    
    ctx.restoreGState()
}

// MARK: - Candidate 1: Spool Reel (1024x1024)
func drawCandidate1(ctx: CGContext) {
    drawCanvasBackground(ctx: ctx, size: 1024)
    let center = CGPoint(x: 440, y: 512)
    let outerRadius: CGFloat = 240
    
    ctx.saveGState()
    
    // Unspooling film ribbon to the right
    let ribbonY: CGFloat = 432
    let ribbonH: CGFloat = 160
    let ribbonX1: CGFloat = 440
    let ribbonX2: CGFloat = 924
    
    ctx.saveGState()
    ctx.setShadow(offset: CGSize(width: 8, height: 18), blur: 24, color: color(0, 0, 0, 0.5))
    let ribbonPath = CGMutablePath()
    ribbonPath.move(to: CGPoint(x: ribbonX1, y: ribbonY))
    ribbonPath.addLine(to: CGPoint(x: ribbonX2, y: ribbonY))
    ribbonPath.addLine(to: CGPoint(x: ribbonX2, y: ribbonY + ribbonH))
    ribbonPath.addLine(to: CGPoint(x: ribbonX1, y: ribbonY + ribbonH))
    ribbonPath.closeSubpath()
    ctx.setFillColor(hexColor(0x1B182B))
    ctx.addPath(ribbonPath)
    ctx.fillPath()
    ctx.restoreGState()
    
    let ribbonGrad = createLinearGradient(colors: [hexColor(0x2E274A), hexColor(0x1F1A33), hexColor(0x161324)], locations: [0.0, 0.5, 1.0])
    ctx.saveGState()
    ctx.addPath(ribbonPath)
    ctx.clip()
    ctx.drawLinearGradient(ribbonGrad, start: CGPoint(x: ribbonX1, y: ribbonY), end: CGPoint(x: ribbonX2, y: ribbonY), options: [])
    
    let perfW: CGFloat = 14
    let perfH: CGFloat = 20
    let perfRadius: CGFloat = 4
    for px in stride(from: ribbonX1 + 20, through: ribbonX2 - 20, by: 32) {
        let topRect = CGRect(x: px, y: ribbonY + 8, width: perfW, height: perfH)
        ctx.setFillColor(hexColor(0x0C0A14))
        let topP = CGPath(roundedRect: topRect, cornerWidth: perfRadius, cornerHeight: perfRadius, transform: nil)
        ctx.addPath(topP)
        ctx.fillPath()
        
        let botRect = CGRect(x: px, y: ribbonY + ribbonH - 28, width: perfW, height: perfH)
        let botP = CGPath(roundedRect: botRect, cornerWidth: perfRadius, cornerHeight: perfRadius, transform: nil)
        ctx.addPath(botP)
        ctx.fillPath()
    }
    
    // Window frames on ribbon
    let frame1 = CGRect(x: 520, y: ribbonY + 36, width: 140, height: ribbonH - 72)
    let f1P = CGPath(roundedRect: frame1, cornerWidth: 8, cornerHeight: 8, transform: nil)
    ctx.setFillColor(hexColor(0x3B335E, alpha: 0.9))
    ctx.addPath(f1P)
    ctx.fillPath()
    ctx.setStrokeColor(hexColor(0xA855F7, alpha: 0.9))
    ctx.setLineWidth(2)
    ctx.addPath(f1P)
    ctx.strokePath()
    
    let frame2 = CGRect(x: 700, y: ribbonY + 36, width: 140, height: ribbonH - 72)
    let f2P = CGPath(roundedRect: frame2, cornerWidth: 8, cornerHeight: 8, transform: nil)
    ctx.setFillColor(hexColor(0x27223D, alpha: 0.8))
    ctx.addPath(f2P)
    ctx.fillPath()
    ctx.setStrokeColor(hexColor(0x6366F1, alpha: 0.6))
    ctx.setLineWidth(1.5)
    ctx.addPath(f2P)
    ctx.strokePath()
    ctx.restoreGState()
    
    // Spool Reel Body
    ctx.saveGState()
    ctx.setShadow(offset: CGSize(width: 10, height: 26), blur: 36, color: color(0, 0, 0, 0.65))
    let reelRect = CGRect(x: center.x - outerRadius, y: center.y - outerRadius, width: outerRadius * 2, height: outerRadius * 2)
    ctx.setFillColor(hexColor(0x1E1A30))
    ctx.fillEllipse(in: reelRect)
    ctx.restoreGState()
    
    let rimGrad = createLinearGradient(colors: [hexColor(0x4E4670), hexColor(0x2F2947), hexColor(0x1B172B)], locations: [0.0, 0.45, 1.0])
    ctx.saveGState()
    ctx.addEllipse(in: reelRect)
    ctx.clip()
    ctx.drawLinearGradient(rimGrad, start: CGPoint(x: center.x - outerRadius, y: center.y - outerRadius), end: CGPoint(x: center.x + outerRadius, y: center.y + outerRadius), options: [])
    ctx.restoreGState()
    
    let innerRimRect = reelRect.insetBy(dx: 18, dy: 18)
    ctx.setStrokeColor(color(1, 1, 1, 0.2))
    ctx.setLineWidth(2)
    ctx.strokeEllipse(in: innerRimRect)
    
    let wellRect = reelRect.insetBy(dx: 42, dy: 42)
    let wellGrad = createLinearGradient(colors: [hexColor(0x120F1D), hexColor(0x1D182E), hexColor(0x2A2342)], locations: [0.0, 0.5, 1.0])
    ctx.saveGState()
    ctx.addEllipse(in: wellRect)
    ctx.clip()
    ctx.drawLinearGradient(wellGrad, start: CGPoint(x: center.x - outerRadius, y: center.y - outerRadius), end: CGPoint(x: center.x + outerRadius, y: center.y + outerRadius), options: [])
    ctx.restoreGState()
    
    let filmRing = reelRect.insetBy(dx: 70, dy: 70)
    let filmGrad = createLinearGradient(colors: [hexColor(0x8B5CF6), hexColor(0x6366F1), hexColor(0x4338CA)], locations: [0.0, 0.5, 1.0])
    ctx.saveGState()
    ctx.addEllipse(in: filmRing)
    ctx.clip()
    ctx.drawLinearGradient(filmGrad, start: CGPoint(x: center.x - 100, y: center.y - 100), end: CGPoint(x: center.x + 100, y: center.y + 100), options: [])
    ctx.restoreGState()
    
    // 3 Cutouts
    let cutoutRadius: CGFloat = 34
    let cutoutOrbit: CGFloat = 118
    for i in 0..<3 {
        let angle = CGFloat(i) * (2.0 * .pi / 3.0) - .pi / 6.0
        let holeCenter = CGPoint(x: center.x + cos(angle) * cutoutOrbit, y: center.y + sin(angle) * cutoutOrbit)
        let holeRect = CGRect(x: holeCenter.x - cutoutRadius, y: holeCenter.y - cutoutRadius, width: cutoutRadius * 2, height: cutoutRadius * 2)
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 2, height: 4), blur: 8, color: color(0, 0, 0, 0.7))
        ctx.setFillColor(hexColor(0x0C0A14))
        ctx.fillEllipse(in: holeRect)
        ctx.restoreGState()
        ctx.setStrokeColor(color(1, 1, 1, 0.25))
        ctx.setLineWidth(1.5)
        ctx.strokeEllipse(in: holeRect)
    }
    
    // Spool Hub
    let hubRadius: CGFloat = 52
    let hubRect = CGRect(x: center.x - hubRadius, y: center.y - hubRadius, width: hubRadius * 2, height: hubRadius * 2)
    ctx.saveGState()
    ctx.setShadow(offset: CGSize(width: 4, height: 8), blur: 14, color: color(0, 0, 0, 0.55))
    let hubGrad = createLinearGradient(colors: [hexColor(0x564E7A), hexColor(0x312A4A), hexColor(0x1E1A30)], locations: [0.0, 0.5, 1.0])
    ctx.addEllipse(in: hubRect)
    ctx.clip()
    ctx.drawLinearGradient(hubGrad, start: CGPoint(x: center.x - hubRadius, y: center.y - hubRadius), end: CGPoint(x: center.x + hubRadius, y: center.y + hubRadius), options: [])
    ctx.restoreGState()
    
    let axleRect = CGRect(x: center.x - 14, y: center.y - 14, width: 28, height: 28)
    ctx.setFillColor(hexColor(0x0A0812))
    ctx.fillEllipse(in: axleRect)
    ctx.setStrokeColor(color(1, 1, 1, 0.3))
    ctx.setLineWidth(1.5)
    ctx.strokeEllipse(in: axleRect)
    
    ctx.restoreGState()
}

// MARK: - Candidate 3: Container Tree (1024x1024)
func drawCandidate3(ctx: CGContext) {
    drawCanvasBackground(ctx: ctx, size: 1024)
    ctx.saveGState()
    
    let masterRect = CGRect(x: 172, y: 172, width: 680, height: 680)
    let masterR: CGFloat = 28
    let masterP = CGPath(roundedRect: masterRect, cornerWidth: masterR, cornerHeight: masterR, transform: nil)
    
    ctx.saveGState()
    ctx.setShadow(offset: CGSize(width: 0, height: 20), blur: 36, color: color(0, 0, 0, 0.6))
    ctx.setFillColor(hexColor(0x181428))
    ctx.addPath(masterP)
    ctx.fillPath()
    ctx.restoreGState()
    
    let masterGrad = createLinearGradient(colors: [hexColor(0x211C36), hexColor(0x131022)], locations: [0.0, 1.0])
    ctx.saveGState()
    ctx.addPath(masterP)
    ctx.clip()
    ctx.drawLinearGradient(masterGrad, start: CGPoint(x: 172, y: 172), end: CGPoint(x: 852, y: 852), options: [])
    ctx.restoreGState()
    
    ctx.setStrokeColor(color(1, 1, 1, 0.15))
    ctx.setLineWidth(2)
    ctx.addPath(masterP)
    ctx.strokePath()
    
    let pad: CGFloat = 20
    let gap: CGFloat = 16
    let innerW = masterRect.width - pad * 2
    let innerH = masterRect.height - pad * 2
    
    let leftW = (innerW - gap) * 0.42
    let rightW = innerW - gap - leftW
    
    let col1X = masterRect.minX + pad
    let col2X = col1X + leftW + gap
    
    let leftTopH = (innerH - gap) * 0.44
    let leftBotH = innerH - gap - leftTopH
    let row1Y = masterRect.minY + pad
    let row2Y = row1Y + leftTopH + gap
    
    let rightTopH = (innerH - gap) * 0.62
    let rightBotH = innerH - gap - rightTopH
    let rightRow2Y = row1Y + rightTopH + gap
    
    let paneR: CGFloat = 14
    
    // Left Top Pane
    let p1Rect = CGRect(x: col1X, y: row1Y, width: leftW, height: leftTopH)
    let p1P = CGPath(roundedRect: p1Rect, cornerWidth: paneR, cornerHeight: paneR, transform: nil)
    ctx.setFillColor(hexColor(0x1A162B))
    ctx.addPath(p1P)
    ctx.fillPath()
    ctx.setStrokeColor(color(1, 1, 1, 0.1))
    ctx.setLineWidth(1)
    ctx.addPath(p1P)
    ctx.strokePath()
    for i in 0..<3 {
        let dRect = CGRect(x: p1Rect.minX + 14 + CGFloat(i * 12), y: p1Rect.minY + 14, width: 6, height: 6)
        ctx.setFillColor(color(1, 1, 1, 0.2))
        ctx.fillEllipse(in: dRect)
    }
    let termPrompt = CGRect(x: p1Rect.minX + 14, y: p1Rect.minY + 36, width: 24, height: 8)
    ctx.setFillColor(hexColor(0x34D399, alpha: 0.7))
    ctx.fill(termPrompt)
    
    // Left Bottom Pane
    let p2Rect = CGRect(x: col1X, y: row2Y, width: leftW, height: leftBotH)
    let p2P = CGPath(roundedRect: p2Rect, cornerWidth: paneR, cornerHeight: paneR, transform: nil)
    ctx.setFillColor(hexColor(0x1A162B))
    ctx.addPath(p2P)
    ctx.fillPath()
    ctx.setStrokeColor(color(1, 1, 1, 0.1))
    ctx.setLineWidth(1)
    ctx.addPath(p2P)
    ctx.strokePath()
    for i in 0..<6 {
        let itemRect = CGRect(x: p2Rect.minX + 16, y: p2Rect.minY + 20 + CGFloat(i * 26), width: CGFloat(50 + (i % 3) * 35), height: 8)
        let itemP = CGPath(roundedRect: itemRect, cornerWidth: 4, cornerHeight: 4, transform: nil)
        ctx.setFillColor(color(1, 1, 1, 0.15))
        ctx.addPath(itemP)
        ctx.fillPath()
    }
    
    // Right Bottom Pane
    let p3Rect = CGRect(x: col2X, y: rightRow2Y, width: rightW, height: rightBotH)
    let p3P = CGPath(roundedRect: p3Rect, cornerWidth: paneR, cornerHeight: paneR, transform: nil)
    ctx.setFillColor(hexColor(0x1A162B))
    ctx.addPath(p3P)
    ctx.fillPath()
    ctx.setStrokeColor(color(1, 1, 1, 0.1))
    ctx.setLineWidth(1)
    ctx.addPath(p3P)
    ctx.strokePath()
    let badge1 = CGRect(x: p3Rect.minX + 16, y: p3Rect.minY + 20, width: 48, height: 16)
    ctx.setFillColor(hexColor(0x6366F1, alpha: 0.5))
    ctx.fill(badge1)
    
    // Right Top Pane (Focus Bubble)
    let p4Rect = CGRect(x: col2X, y: row1Y, width: rightW, height: rightTopH)
    let bubbleSpread: CGFloat = 12
    let p4BubbleRect = p4Rect.insetBy(dx: -bubbleSpread, dy: -bubbleSpread)
    let p4BubbleP = CGPath(roundedRect: p4BubbleRect, cornerWidth: paneR + 8, cornerHeight: paneR + 8, transform: nil)
    ctx.saveGState()
    ctx.setShadow(offset: CGSize(width: 0, height: 12), blur: 24, color: hexColor(0x8B5CF6, alpha: 0.5))
    ctx.setFillColor(hexColor(0x8B5CF6, alpha: 0.25))
    ctx.addPath(p4BubbleP)
    ctx.fillPath()
    ctx.restoreGState()
    
    ctx.setStrokeColor(hexColor(0xA855F7, alpha: 0.9))
    ctx.setLineWidth(2.5)
    ctx.addPath(p4BubbleP)
    ctx.strokePath()
    
    let p4P = CGPath(roundedRect: p4Rect, cornerWidth: paneR, cornerHeight: paneR, transform: nil)
    let p4Grad = createLinearGradient(colors: [hexColor(0x2A2346), hexColor(0x1C1730)], locations: [0.0, 1.0])
    ctx.saveGState()
    ctx.addPath(p4P)
    ctx.clip()
    ctx.drawLinearGradient(p4Grad, start: CGPoint(x: p4Rect.minX, y: p4Rect.minY), end: CGPoint(x: p4Rect.maxX, y: p4Rect.maxY), options: [])
    for i in 0..<3 {
        let colors: [UInt32] = [0xFF5F56, 0xFFBD2E, 0x27C93F]
        let dRect = CGRect(x: p4Rect.minX + 16 + CGFloat(i * 14), y: p4Rect.minY + 16, width: 8, height: 8)
        ctx.setFillColor(hexColor(colors[i]))
        ctx.fillEllipse(in: dRect)
    }
    for row in 0..<6 {
        let cW = CGFloat(60 + (row * 37) % 140)
        let cRect = CGRect(x: p4Rect.minX + 18, y: p4Rect.minY + 44 + CGFloat(row * 24), width: cW, height: 8)
        let cP = CGPath(roundedRect: cRect, cornerWidth: 4, cornerHeight: 4, transform: nil)
        let colors: [UInt32] = [0xC084FC, 0x38BDF8, 0xF59E0B, 0xE2E8F0, 0x10B981, 0x818CF8]
        ctx.setFillColor(hexColor(colors[row], alpha: 0.85))
        ctx.addPath(cP)
        ctx.fillPath()
    }
    ctx.restoreGState()
    ctx.setStrokeColor(color(1, 1, 1, 0.25))
    ctx.setLineWidth(1.5)
    ctx.addPath(p4P)
    ctx.strokePath()
    
    // Split handles
    let vHandleY = row1Y + innerH / 2 - 24
    let vHandleRect = CGRect(x: col1X + leftW + (gap - 6) / 2, y: vHandleY, width: 6, height: 48)
    let vHandleP = CGPath(roundedRect: vHandleRect, cornerWidth: 3, cornerHeight: 3, transform: nil)
    ctx.setFillColor(hexColor(0x8B5CF6, alpha: 0.9))
    ctx.addPath(vHandleP)
    ctx.fillPath()
    
    let hHandleX = col1X + leftW / 2 - 24
    let hHandleRect = CGRect(x: hHandleX, y: row1Y + leftTopH + (gap - 6) / 2, width: 48, height: 6)
    let hHandleP = CGPath(roundedRect: hHandleRect, cornerWidth: 3, cornerHeight: 3, transform: nil)
    ctx.setFillColor(hexColor(0x8B5CF6, alpha: 0.9))
    ctx.addPath(hHandleP)
    ctx.fillPath()
    
    ctx.restoreGState()
}

// MARK: - Candidate 2: Strip with Size-Adaptive Readability
// Used for candidate-2-strip.png and the full AppIcon.iconset suite
func drawCandidate2(targetSize: Int) -> CGImage {
    let ctx = createContext(size: targetSize)
    let size = CGFloat(targetSize)
    let s = size / 1024.0
    
    // Canvas background
    drawCanvasBackground(ctx: ctx, size: size)
    
    if targetSize == 16 {
        // 16x16 SPECIFIC HAND-TUNED RENDERING (Pixel-aligned, high readability)
        // Solves the "glowing ring / eye" breakdown:
        // - Drops perforations
        // - Clearly renders three windows side-by-side: left dim window, right dim window, center highlighted window
        // - Fills center window with solid pane + syntax bars (NOT a dark hollow hole)
        ctx.setAllowsAntialiasing(false)
        
        // 1. Background vertical subtle gradient (y=0 top to y=15 bottom)
        for y in 0..<16 {
            let t = CGFloat(y) / 15.0
            let r = (0x23 * (1.0 - t) + 0x0C * t) / 255.0
            let g = (0x1E * (1.0 - t) + 0x0B * t) / 255.0
            let b = (0x38 * (1.0 - t) + 0x14 * t) / 255.0
            ctx.setFillColor(CGColor(red: r, green: g, blue: b, alpha: 1.0))
            ctx.fill(CGRect(x: 0, y: y, width: 16, height: 1))
        }
        
        // Top subtle specular highlight
        ctx.setFillColor(hexColor(0xFFFFFF, alpha: 0.15))
        ctx.fill(CGRect(x: 2, y: 0, width: 12, height: 1))
        
        // 2. Continuous horizontal strip guide rails (y=2 and y=13)
        ctx.setFillColor(hexColor(0x3B3356, alpha: 0.65))
        ctx.fill(CGRect(x: 1, y: 2, width: 14, height: 1))
        ctx.fill(CGRect(x: 1, y: 13, width: 14, height: 1))
        
        // 3. Left Window: flat inactive window on strip (x: 1..3, y: 4..11)
        ctx.setFillColor(hexColor(0x564B7A)) // Titlebar
        ctx.fill(CGRect(x: 1, y: 4, width: 3, height: 1))
        ctx.setFillColor(hexColor(0x28223C)) // Body
        ctx.fill(CGRect(x: 1, y: 5, width: 3, height: 7))
        
        // 4. Right Window: flat inactive window on strip (x: 12..14, y: 4..11)
        ctx.setFillColor(hexColor(0x564B7A)) // Titlebar
        ctx.fill(CGRect(x: 12, y: 4, width: 3, height: 1))
        ctx.setFillColor(hexColor(0x28223C)) // Body
        ctx.fill(CGRect(x: 12, y: 5, width: 3, height: 7))
        
        // 5. Center Window with Glowing Focus Bubble:
        // Focus bubble glowing rim: x: 5..10 (w: 6), y: 3..12 (h: 10)
        ctx.setFillColor(hexColor(0x38BDF8)) // Electric cyan top highlight
        ctx.fill(CGRect(x: 5, y: 3, width: 6, height: 1))
        ctx.setFillColor(hexColor(0xC084FC)) // Neon violet side borders
        ctx.fill(CGRect(x: 5, y: 4, width: 1, height: 8))
        ctx.fill(CGRect(x: 10, y: 4, width: 1, height: 8))
        ctx.setFillColor(hexColor(0x818CF8)) // Indigo bottom border
        ctx.fill(CGRect(x: 5, y: 12, width: 6, height: 1))
        
        // Center active window titlebar: x: 6..9, y=4
        ctx.setFillColor(hexColor(0xC084FC))
        ctx.fill(CGRect(x: 6, y: 4, width: 4, height: 1))
        
        // Center window solid interior pane (x: 6..9, y: 5..11)
        ctx.setFillColor(hexColor(0x241F3A))
        ctx.fill(CGRect(x: 6, y: 5, width: 4, height: 7))
        
        // Active content / syntax bars:
        ctx.setFillColor(hexColor(0x38BDF8)) // Cyan bar: x: 6..9, y: 6..7
        ctx.fill(CGRect(x: 6, y: 6, width: 4, height: 2))
        ctx.setFillColor(hexColor(0xF59E0B)) // Amber bar: x: 6..8, y: 9..10
        ctx.fill(CGRect(x: 6, y: 9, width: 3, height: 2))
    } else if targetSize == 32 {
        // 32x32 RENDERING (Approved reference)
        let midY = size / 2.0
        let winH = round(size * 0.40)
        let winY = round(midY - winH / 2.0)
        
        // Horizontal guide track (film strip impression)
        let railColor = hexColor(0x4C4372, alpha: 0.45)
        ctx.setFillColor(railColor)
        ctx.fill(CGRect(x: round(size * 0.1), y: winY - 2, width: round(size * 0.8), height: 1))
        ctx.fill(CGRect(x: round(size * 0.1), y: winY + winH + 1, width: round(size * 0.8), height: 1))
        
        // Left Window Wing
        let leftW = round(size * 0.22)
        let leftX = round(size * 0.10)
        let leftRect = CGRect(x: leftX, y: winY, width: leftW, height: winH)
        ctx.setFillColor(hexColor(0x1F1B30, alpha: 0.95))
        ctx.fill(leftRect)
        ctx.setStrokeColor(hexColor(0x564E7A, alpha: 0.7))
        ctx.setLineWidth(1)
        ctx.stroke(leftRect)
        
        // Right Window Wing
        let rightW = round(size * 0.22)
        let rightX = round(size * 0.68)
        let rightRect = CGRect(x: rightX, y: winY, width: rightW, height: winH)
        ctx.setFillColor(hexColor(0x1F1B30, alpha: 0.95))
        ctx.fill(rightRect)
        ctx.setStrokeColor(hexColor(0x564E7A, alpha: 0.7))
        ctx.setLineWidth(1)
        ctx.stroke(rightRect)
        
        // Center Active Window with Glowing Focus Bubble
        let centerW = round(size * 0.32)
        let centerX = round((size - centerW) / 2.0)
        let bubblePad: CGFloat = 3.0
        let bubbleRect = CGRect(x: centerX - bubblePad, y: winY - bubblePad, width: centerW + bubblePad * 2, height: winH + bubblePad * 2)
        let bubbleR: CGFloat = 4.0
        let bubbleP = CGPath(roundedRect: bubbleRect, cornerWidth: bubbleR, cornerHeight: bubbleR, transform: nil)
        
        // Bubble Fill & Outer Glow
        ctx.setFillColor(hexColor(0x8B5CF6, alpha: 0.60))
        ctx.addPath(bubbleP)
        ctx.fillPath()
        
        // Bubble Glowing Rim
        ctx.setStrokeColor(hexColor(0x38BDF8, alpha: 0.98))
        ctx.setLineWidth(1.5)
        ctx.addPath(bubbleP)
        ctx.strokePath()
        
        // Center Window Core
        let centerRect = CGRect(x: centerX, y: winY, width: centerW, height: winH)
        let centerR: CGFloat = 2.5
        let centerP = CGPath(roundedRect: centerRect, cornerWidth: centerR, cornerHeight: centerR, transform: nil)
        ctx.setFillColor(hexColor(0x161324))
        ctx.addPath(centerP)
        ctx.fillPath()
        ctx.setStrokeColor(hexColor(0xC084FC, alpha: 0.85))
        ctx.setLineWidth(1.0)
        ctx.addPath(centerP)
        ctx.strokePath()
        
        // Traffic lights at 32x32
        let dotColors: [UInt32] = [0xFF5F56, 0xFFBD2E, 0x27C93F]
        for (i, c) in dotColors.enumerated() {
            let dr = CGRect(x: centerX + 2.5 + CGFloat(i * 3), y: winY + 2.5, width: 2, height: 2)
            ctx.setFillColor(hexColor(c))
            ctx.fillEllipse(in: dr)
        }
        let bar1 = CGRect(x: centerX + 2.5, y: winY + 6.5, width: centerW - 5, height: 1.5)
        ctx.setFillColor(hexColor(0x38BDF8, alpha: 0.85))
        ctx.fill(bar1)
        let bar2 = CGRect(x: centerX + 2.5, y: winY + 9.5, width: centerW - 7, height: 1.5)
        ctx.setFillColor(hexColor(0xC084FC, alpha: 0.85))
        ctx.fill(bar2)
    } else {
        // STANDARD HIGH-RESOLUTION RENDERER (64 to 1024)
        let trackY: CGFloat = 264 * s
        let trackH: CGFloat = 496 * s
        let railH: CGFloat = 36 * s
        let perfW: CGFloat = 16 * s
        let perfH: CGFloat = 20 * s
        let perfR: CGFloat = 4 * s
        
        let railGrad = createLinearGradient(colors: [hexColor(0x201C34, alpha: 0.6), hexColor(0x141222, alpha: 0.3)], locations: [0.0, 1.0])
        
        let topRail = CGRect(x: 100 * s, y: trackY + 8 * s, width: 824 * s, height: railH)
        let botRail = CGRect(x: 100 * s, y: trackY + trackH - railH - 8 * s, width: 824 * s, height: railH)
        
        ctx.saveGState()
        ctx.addRect(topRail)
        ctx.clip()
        ctx.drawLinearGradient(railGrad, start: CGPoint(x: 100 * s, y: trackY + 8 * s), end: CGPoint(x: 924 * s, y: trackY + 8 * s), options: [])
        ctx.restoreGState()
        
        ctx.saveGState()
        ctx.addRect(botRail)
        ctx.clip()
        ctx.drawLinearGradient(railGrad, start: CGPoint(x: 100 * s, y: trackY + trackH - railH - 8 * s), end: CGPoint(x: 924 * s, y: trackY + trackH - railH - 8 * s), options: [])
        ctx.restoreGState()
        
        for px in stride(from: 116 * s, through: 908 * s, by: 36 * s) {
            let tp = CGRect(x: px, y: trackY + 16 * s, width: perfW, height: perfH)
            let tpPath = CGPath(roundedRect: tp, cornerWidth: perfR, cornerHeight: perfR, transform: nil)
            ctx.setFillColor(hexColor(0x0C0B14, alpha: 0.9))
            ctx.addPath(tpPath)
            ctx.fillPath()
            ctx.setStrokeColor(hexColor(0xFFFFFF, alpha: 0.08))
            ctx.setLineWidth(max(0.75, 1 * s))
            ctx.addPath(tpPath)
            ctx.strokePath()
            
            let bp = CGRect(x: px, y: trackY + trackH - 36 * s, width: perfW, height: perfH)
            let bpPath = CGPath(roundedRect: bp, cornerWidth: perfR, cornerHeight: perfR, transform: nil)
            ctx.setFillColor(hexColor(0x0C0B14, alpha: 0.9))
            ctx.addPath(bpPath)
            ctx.fillPath()
            ctx.setStrokeColor(hexColor(0xFFFFFF, alpha: 0.08))
            ctx.setLineWidth(max(0.75, 1 * s))
            ctx.addPath(bpPath)
            ctx.strokePath()
        }
        
        let windowY: CGFloat = 338 * s
        let windowH: CGFloat = 348 * s
        let windowR: CGFloat = 20 * s
        
        // Left Window
        let leftWinRect = CGRect(x: 112 * s, y: windowY, width: 206 * s, height: windowH)
        let leftWinPath = CGPath(roundedRect: leftWinRect, cornerWidth: windowR, cornerHeight: windowR, transform: nil)
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 4 * s, height: 12 * s), blur: 20 * s, color: hexColor(0x000000, alpha: 0.45))
        let leftGrad = createLinearGradient(colors: [hexColor(0x221E36, alpha: 0.85), hexColor(0x161324, alpha: 0.85)], locations: [0.0, 1.0])
        ctx.addPath(leftWinPath)
        ctx.clip()
        ctx.drawLinearGradient(leftGrad, start: CGPoint(x: 112 * s, y: windowY), end: CGPoint(x: 318 * s, y: windowY + windowH), options: [])
        ctx.setFillColor(hexColor(0x2B2642, alpha: 0.7))
        ctx.fill(CGRect(x: 112 * s, y: windowY, width: 206 * s, height: 38 * s))
        for i in 0..<3 {
            let dotRect = CGRect(x: (128 + CGFloat(i * 14)) * s, y: windowY + 14 * s, width: 8 * s, height: 8 * s)
            ctx.setFillColor(hexColor(0xFFFFFF, alpha: 0.25))
            ctx.fillEllipse(in: dotRect)
        }
        for (idx, ly) in [windowY + 60 * s, windowY + 84 * s, windowY + 108 * s, windowY + 144 * s, windowY + 168 * s].enumerated() {
            let lw: CGFloat = (idx == 3 ? 120 : (idx == 0 ? 140 : 90)) * s
            let lineRect = CGRect(x: 130 * s, y: ly, width: lw, height: 8 * s)
            let lineP = CGPath(roundedRect: lineRect, cornerWidth: 4 * s, cornerHeight: 4 * s, transform: nil)
            ctx.setFillColor(hexColor(0xFFFFFF, alpha: 0.12))
            ctx.addPath(lineP)
            ctx.fillPath()
        }
        ctx.restoreGState()
        ctx.setStrokeColor(hexColor(0xFFFFFF, alpha: 0.12))
        ctx.setLineWidth(max(1.0, 1.5 * s))
        ctx.addPath(leftWinPath)
        ctx.strokePath()
        
        // Right Window
        let rightWinRect = CGRect(x: 706 * s, y: windowY, width: 206 * s, height: windowH)
        let rightWinPath = CGPath(roundedRect: rightWinRect, cornerWidth: windowR, cornerHeight: windowR, transform: nil)
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 4 * s, height: 12 * s), blur: 20 * s, color: hexColor(0x000000, alpha: 0.45))
        let rightGrad = createLinearGradient(colors: [hexColor(0x221E36, alpha: 0.85), hexColor(0x161324, alpha: 0.85)], locations: [0.0, 1.0])
        ctx.addPath(rightWinPath)
        ctx.clip()
        ctx.drawLinearGradient(rightGrad, start: CGPoint(x: 706 * s, y: windowY), end: CGPoint(x: 912 * s, y: windowY + windowH), options: [])
        ctx.setFillColor(hexColor(0x2B2642, alpha: 0.7))
        ctx.fill(CGRect(x: 706 * s, y: windowY, width: 206 * s, height: 38 * s))
        for i in 0..<3 {
            let dotRect = CGRect(x: (722 + CGFloat(i * 14)) * s, y: windowY + 14 * s, width: 8 * s, height: 8 * s)
            ctx.setFillColor(hexColor(0xFFFFFF, alpha: 0.25))
            ctx.fillEllipse(in: dotRect)
        }
        let promptRect = CGRect(x: 724 * s, y: windowY + 58 * s, width: 28 * s, height: 12 * s)
        ctx.setFillColor(hexColor(0x34D399, alpha: 0.6))
        ctx.fill(promptRect)
        for row in 0..<3 {
            for col in 0..<2 {
                let cardRect = CGRect(x: (724 + CGFloat(col * 78)) * s, y: windowY + (90 + CGFloat(row * 72)) * s, width: 68 * s, height: 56 * s)
                let cardP = CGPath(roundedRect: cardRect, cornerWidth: 8 * s, cornerHeight: 8 * s, transform: nil)
                ctx.setFillColor(hexColor(0x2D2745, alpha: 0.5))
                ctx.addPath(cardP)
                ctx.fillPath()
            }
        }
        ctx.restoreGState()
        ctx.setStrokeColor(hexColor(0xFFFFFF, alpha: 0.12))
        ctx.setLineWidth(max(1.0, 1.5 * s))
        ctx.addPath(rightWinPath)
        ctx.strokePath()
        
        // Center Window with Focus Bubble Backdrop
        let centerWinRect = CGRect(x: 366 * s, y: windowY, width: 292 * s, height: windowH)
        let bubbleSpread: CGFloat = 24 * s
        let bubbleRect = centerWinRect.insetBy(dx: -bubbleSpread, dy: -bubbleSpread)
        let bubbleR: CGFloat = windowR + bubbleSpread * 0.6
        let bubblePath = CGPath(roundedRect: bubbleRect, cornerWidth: bubbleR, cornerHeight: bubbleR, transform: nil)
        
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 0, height: 18 * s), blur: 36 * s, color: hexColor(0x7C3AED, alpha: 0.55))
        ctx.setFillColor(hexColor(0x8B5CF6, alpha: 0.35))
        ctx.addPath(bubblePath)
        ctx.fillPath()
        ctx.restoreGState()
        
        let bubbleGrad = createLinearGradient(
            colors: [hexColor(0xA855F7, alpha: 0.45), hexColor(0x7C3AED, alpha: 0.30), hexColor(0x4F46E5, alpha: 0.25)],
            locations: [0.0, 0.5, 1.0]
        )
        ctx.saveGState()
        ctx.addPath(bubblePath)
        ctx.clip()
        ctx.drawLinearGradient(bubbleGrad, start: CGPoint(x: bubbleRect.minX, y: bubbleRect.minY), end: CGPoint(x: bubbleRect.maxX, y: bubbleRect.maxY), options: [])
        ctx.restoreGState()
        
        let bubbleRimGrad = createLinearGradient(
            colors: [hexColor(0x38BDF8, alpha: 0.95), hexColor(0xC084FC, alpha: 0.90), hexColor(0x818CF8, alpha: 0.70)],
            locations: [0.0, 0.45, 1.0]
        )
        ctx.saveGState()
        ctx.setLineWidth(max(1.5, 3.0 * s))
        ctx.addPath(bubblePath)
        ctx.replacePathWithStrokedPath()
        ctx.clip()
        ctx.drawLinearGradient(bubbleRimGrad, start: CGPoint(x: bubbleRect.minX, y: bubbleRect.minY), end: CGPoint(x: bubbleRect.maxX, y: bubbleRect.maxY), options: [])
        ctx.restoreGState()
        
        let centerWinPath = CGPath(roundedRect: centerWinRect, cornerWidth: windowR, cornerHeight: windowR, transform: nil)
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 0, height: 16 * s), blur: 28 * s, color: hexColor(0x000000, alpha: 0.65))
        ctx.setFillColor(hexColor(0x1B172B))
        ctx.addPath(centerWinPath)
        ctx.fillPath()
        ctx.restoreGState()
        
        let winGrad = createLinearGradient(colors: [hexColor(0x28233E), hexColor(0x1C182D), hexColor(0x131120)], locations: [0.0, 0.55, 1.0])
        ctx.saveGState()
        ctx.addPath(centerWinPath)
        ctx.clip()
        ctx.drawLinearGradient(winGrad, start: CGPoint(x: centerWinRect.minX, y: centerWinRect.minY), end: CGPoint(x: centerWinRect.maxX, y: centerWinRect.maxY), options: [])
        
        let titleH: CGFloat = 42 * s
        let titlebarRect = CGRect(x: centerWinRect.minX, y: centerWinRect.minY, width: centerWinRect.width, height: titleH)
        let titleGrad = createLinearGradient(colors: [hexColor(0x352E52, alpha: 0.8), hexColor(0x25203A, alpha: 0.8)], locations: [0.0, 1.0])
        ctx.saveGState()
        ctx.addRect(titlebarRect)
        ctx.clip()
        ctx.drawLinearGradient(titleGrad, start: CGPoint(x: titlebarRect.minX, y: titlebarRect.minY), end: CGPoint(x: titlebarRect.minX, y: titlebarRect.maxY), options: [])
        ctx.restoreGState()
        
        ctx.setFillColor(hexColor(0xFFFFFF, alpha: 0.12))
        ctx.fill(CGRect(x: centerWinRect.minX, y: centerWinRect.minY + titleH - 1, width: centerWinRect.width, height: 1))
        
        let trafficColors: [UInt32] = [0xFF5F56, 0xFFBD2E, 0x27C93F]
        for (i, tColor) in trafficColors.enumerated() {
            let dotR: CGFloat = 5.5 * s
            let dotCenter = CGPoint(x: centerWinRect.minX + (22 + CGFloat(i * 18)) * s, y: centerWinRect.minY + titleH / 2)
            let dotRect = CGRect(x: dotCenter.x - dotR, y: dotCenter.y - dotR, width: dotR * 2, height: dotR * 2)
            ctx.setFillColor(hexColor(tColor))
            ctx.fillEllipse(in: dotRect)
        }
        
        let sideW: CGFloat = 72 * s
        let sideRect = CGRect(x: centerWinRect.minX + 14 * s, y: centerWinRect.minY + titleH + 14 * s, width: sideW, height: windowH - titleH - 28 * s)
        let sideP = CGPath(roundedRect: sideRect, cornerWidth: 8 * s, cornerHeight: 8 * s, transform: nil)
        ctx.setFillColor(hexColor(0x1E1A30, alpha: 0.8))
        ctx.addPath(sideP)
        ctx.fillPath()
        
        for row in 0..<5 {
            let itemW: CGFloat = (row == 1 ? 52 : (row == 3 ? 46 : 38)) * s
            let itemRect = CGRect(x: centerWinRect.minX + 22 * s, y: centerWinRect.minY + titleH + (26 + CGFloat(row * 24)) * s, width: itemW, height: 7 * s)
            let itemP = CGPath(roundedRect: itemRect, cornerWidth: 3.5 * s, cornerHeight: 3.5 * s, transform: nil)
            ctx.setFillColor(row == 1 ? hexColor(0x8B5CF6, alpha: 0.9) : hexColor(0xFFFFFF, alpha: 0.18))
            ctx.addPath(itemP)
            ctx.fillPath()
        }
        
        let editorRect = CGRect(x: centerWinRect.minX + 14 * s + sideW + 12 * s, y: centerWinRect.minY + titleH + 14 * s, width: centerWinRect.width - sideW - 40 * s, height: windowH - titleH - 28 * s)
        let editorP = CGPath(roundedRect: editorRect, cornerWidth: 8 * s, cornerHeight: 8 * s, transform: nil)
        ctx.setFillColor(hexColor(0x181528, alpha: 0.9))
        ctx.addPath(editorP)
        ctx.fillPath()
        
        let codeLines: [(CGFloat, UInt32, CGFloat)] = [
            (48, 0xC084FC, 0.9), (94, 0x38BDF8, 0.85), (76, 0xF59E0B, 0.8),
            (110, 0xE2E8F0, 0.7), (64, 0x10B981, 0.8), (88, 0x818CF8, 0.8), (56, 0xC084FC, 0.9)
        ]
        for (idx, (w, cHex, alpha)) in codeLines.enumerated() {
            let indent: CGFloat = (idx == 1 || idx == 2 || idx == 4) ? 20 * s : 10 * s
            let cY = editorRect.minY + 16 * s + CGFloat(idx) * 22 * s
            let barRect = CGRect(x: editorRect.minX + indent, y: cY, width: w * s, height: 7 * s)
            let barP = CGPath(roundedRect: barRect, cornerWidth: 3.5 * s, cornerHeight: 3.5 * s, transform: nil)
            ctx.setFillColor(hexColor(cHex, alpha: alpha))
            ctx.addPath(barP)
            ctx.fillPath()
        }
        
        let winBevel = createLinearGradient(colors: [hexColor(0xFFFFFF, alpha: 0.25), hexColor(0xFFFFFF, alpha: 0.05)], locations: [0.0, 1.0])
        ctx.setLineWidth(max(1.0, 1.5 * s))
        ctx.addPath(centerWinPath)
        ctx.replacePathWithStrokedPath()
        ctx.clip()
        ctx.drawLinearGradient(winBevel, start: CGPoint(x: centerWinRect.minX, y: centerWinRect.minY), end: CGPoint(x: centerWinRect.maxX, y: centerWinRect.maxY), options: [])
        ctx.restoreGState()
    }
    
    return ctx.makeImage()!
}

// MARK: - Main Execution

func main() {
    print("🎨 Spool macOS AppIcon Producer starting...")
    
    let fm = FileManager.default
    let scriptURL = URL(fileURLWithPath: CommandLine.arguments[0]).standardized
    let scriptDir = scriptURL.deletingLastPathComponent().path
    
    // Determine target output directory
    let outputDir: String
    if fm.fileExists(atPath: scriptDir + "/AppIcon.iconset") || scriptDir.hasSuffix("Resources/AppIcon") {
        outputDir = scriptDir
    } else {
        // Fallback to relative path from repo root
        outputDir = "Resources/AppIcon"
    }
    
    let iconsetDir = outputDir + "/AppIcon.iconset"
    let icnsPath = outputDir + "/AppIcon.icns"
    
    try? fm.createDirectory(atPath: iconsetDir, withIntermediateDirectories: true)
    
    print("📁 Output directory: \(outputDir)")
    print("📁 Iconset directory: \(iconsetDir)")
    
    // 1. Render Candidate 1: Spool (1024x1024)
    print("🖼️  Rendering Candidate 1 (Spool)...")
    let ctx1 = createContext(size: 1024)
    drawCandidate1(ctx: ctx1)
    savePNG(image: ctx1.makeImage()!, to: outputDir + "/candidate-1-spool.png")
    
    // 2. Render Candidate 2: Strip (1024x1024)
    print("🖼️  Rendering Candidate 2 (Strip)...")
    let img2_1024 = drawCandidate2(targetSize: 1024)
    savePNG(image: img2_1024, to: outputDir + "/candidate-2-strip.png")
    
    // 3. Render Candidate 3: Tree (1024x1024)
    print("🖼️  Rendering Candidate 3 (Tree)...")
    let ctx3 = createContext(size: 1024)
    drawCandidate3(ctx: ctx3)
    savePNG(image: ctx3.makeImage()!, to: outputDir + "/candidate-3-tree.png")
    
    // 4. Render Apple .iconset (10 sizes with size-adaptive optimization)
    print("📦 Generating Apple .iconset files for selected Candidate 2 (Horizontal Strip)...")
    let iconSpecs: [(size: Int, filename: String)] = [
        (16, "icon_16x16.png"),
        (32, "icon_16x16@2x.png"),
        (32, "icon_32x32.png"),
        (64, "icon_32x32@2x.png"),
        (128, "icon_128x128.png"),
        (256, "icon_128x128@2x.png"),
        (256, "icon_256x256.png"),
        (512, "icon_256x256@2x.png"),
        (512, "icon_512x512.png"),
        (1024, "icon_512x512@2x.png")
    ]
    
    for spec in iconSpecs {
        let img = drawCandidate2(targetSize: spec.size)
        let filePath = iconsetDir + "/" + spec.filename
        savePNG(image: img, to: filePath)
        print("  ✓ Rendered \(spec.filename) (\(spec.size)x\(spec.size))")
    }
    
    // 5. Generate .icns via iconutil
    print("🔨 Running iconutil to compile AppIcon.icns...")
    let proc = Process()
    proc.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
    proc.arguments = ["-c", "icns", iconsetDir, "-o", icnsPath]
    
    do {
        try proc.run()
        proc.waitUntilExit()
        if proc.terminationStatus == 0 {
            print("✅ Successfully generated \(icnsPath)")
        } else {
            fatalError("iconutil failed with code \(proc.terminationStatus)")
        }
    } catch {
        fatalError("Failed to execute iconutil: \(error)")
    }
    
    // 6. Generate 16x16 Upscaled Previews for Inspection
    let p16Path = iconsetDir + "/icon_16x16.png"
    if let image16 = NSImage(contentsOfFile: p16Path) {
        // 24x nearest-neighbor zoom (384x384) directly to Resources/AppIcon/preview-16x16-zoom.png
        let zoom24Size = 16 * 24 // 384x384
        if let rep24 = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: zoom24Size, pixelsHigh: zoom24Size, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: zoom24Size * 4, bitsPerPixel: 32) {
            NSGraphicsContext.saveGraphicsState()
            if let ctx = NSGraphicsContext(bitmapImageRep: rep24) {
                NSGraphicsContext.current = ctx
                ctx.imageInterpolation = .none
                image16.draw(in: NSRect(x: 0, y: 0, width: zoom24Size, height: zoom24Size), from: NSRect.zero, operation: .copy, fraction: 1.0)
            }
            NSGraphicsContext.restoreGraphicsState()
            if let pngData = rep24.representation(using: .png, properties: [:]) {
                let zoomURL = URL(fileURLWithPath: outputDir + "/preview-16x16-zoom.png")
                try? pngData.write(to: zoomURL)
                print("🔍 Saved 24x nearest-neighbor inspection preview to \(zoomURL.path)")
            }
        }
        
        let upSize = 512
        if let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: upSize, pixelsHigh: upSize, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: upSize * 4, bitsPerPixel: 32) {
            NSGraphicsContext.saveGraphicsState()
            if let ctx = NSGraphicsContext(bitmapImageRep: rep) {
                NSGraphicsContext.current = ctx
                ctx.imageInterpolation = .none
                image16.draw(in: NSRect(x: 0, y: 0, width: upSize, height: upSize), from: NSRect.zero, operation: .copy, fraction: 1.0)
            }
            NSGraphicsContext.restoreGraphicsState()
            if let pngData = rep.representation(using: .png, properties: [:]) {
                try? pngData.write(to: URL(fileURLWithPath: "/tmp/preview-16x16-upscaled.png"))
                print("🔍 Saved 16x16 nearest-neighbor inspection preview to /tmp/preview-16x16-upscaled.png")
            }
        }
    }
    
    print("🎉 All deliverables successfully generated in \(outputDir)!")
}

main()
