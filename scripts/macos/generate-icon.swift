#!/usr/bin/env swift

import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

struct IconVariant {
    let filename: String
    let pixels: Int
}

let variants: [IconVariant] = [
    IconVariant(filename: "icon_16x16.png", pixels: 16),
    IconVariant(filename: "icon_16x16@2x.png", pixels: 32),
    IconVariant(filename: "icon_32x32.png", pixels: 32),
    IconVariant(filename: "icon_32x32@2x.png", pixels: 64),
    IconVariant(filename: "icon_128x128.png", pixels: 128),
    IconVariant(filename: "icon_128x128@2x.png", pixels: 256),
    IconVariant(filename: "icon_256x256.png", pixels: 256),
    IconVariant(filename: "icon_256x256@2x.png", pixels: 512),
    IconVariant(filename: "icon_512x512.png", pixels: 512),
    IconVariant(filename: "icon_512x512@2x.png", pixels: 1024),
]

func makeColor(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1.0) -> CGColor {
    CGColor(srgbRed: r, green: g, blue: b, alpha: a)
}

func makeContinuousRoundedRectPath(rect: CGRect, radius: CGFloat) -> CGPath {
    CGPath(roundedRect: rect, cornerWidth: radius, cornerHeight: radius, transform: nil)
}

func renderIcon(pixels: Int, to url: URL) throws {
    let colorSpace = CGColorSpace(name: CGColorSpace.sRGB)!
    let bitmapInfo = CGImageAlphaInfo.premultipliedLast.rawValue
    guard let ctx = CGContext(
        data: nil,
        width: pixels,
        height: pixels,
        bitsPerComponent: 8,
        bytesPerRow: pixels * 4,
        space: colorSpace,
        bitmapInfo: bitmapInfo
    ) else {
        throw NSError(domain: "GenerateIcon", code: 1, userInfo: [NSLocalizedDescriptionKey: "Failed to create CGContext"])
    }

    ctx.interpolationQuality = .high
    ctx.setShouldAntialias(true)
    ctx.setAllowsAntialiasing(true)

    let scale = CGFloat(pixels) / 1024.0
    // Flip into top-left 1024x1024 design coordinate space
    ctx.translateBy(x: 0, y: CGFloat(pixels))
    ctx.scaleBy(x: scale, y: -scale)

    // macOS App Icon standard outer margin (~100px per side on 1024px canvas)
    let tileRect = CGRect(x: 100, y: 100, width: 824, height: 824)
    let tileRadius: CGFloat = 185.0
    let tilePath = makeContinuousRoundedRectPath(rect: tileRect, radius: tileRadius)

    // 1. Soft drop shadow underneath squircle
    ctx.saveGState()
    ctx.setShadow(
        offset: CGSize(width: 0, height: -18),
        blur: 32,
        color: makeColor(0, 0, 0, 0.42)
    )
    ctx.addPath(tilePath)
    ctx.setFillColor(makeColor(0.08, 0.09, 0.12, 1.0))
    ctx.fillPath()
    ctx.restoreGState()

    // 2. Clipped squircle background fill
    ctx.saveGState()
    ctx.addPath(tilePath)
    ctx.clip()

    let bgColors = [
        makeColor(0.165, 0.184, 0.231, 1.0), // #2A2F3B
        makeColor(0.094, 0.106, 0.137, 1.0), // #181B23
        makeColor(0.055, 0.063, 0.086, 1.0), // #0E1016
    ] as CFArray
    let bgGradient = CGGradient(colorsSpace: colorSpace, colors: bgColors, locations: [0.0, 0.55, 1.0])!
    ctx.drawLinearGradient(
        bgGradient,
        start: CGPoint(x: 512, y: 100),
        end: CGPoint(x: 512, y: 924),
        options: []
    )

    // Subtle upper ambient glow inside the tile
    let sheenColors = [
        makeColor(0.45, 0.56, 0.78, 0.16),
        makeColor(0.45, 0.56, 0.78, 0.0),
    ] as CFArray
    let sheenGradient = CGGradient(colorsSpace: colorSpace, colors: sheenColors, locations: [0.0, 1.0])!
    ctx.drawRadialGradient(
        sheenGradient,
        startCenter: CGPoint(x: 512, y: 210),
        startRadius: 0,
        endCenter: CGPoint(x: 512, y: 360),
        endRadius: 520,
        options: [.drawsBeforeStartLocation]
    )

    // Subtle inner rim highlight
    ctx.addPath(makeContinuousRoundedRectPath(rect: tileRect.insetBy(dx: 2, dy: 2), radius: tileRadius - 2))
    ctx.setStrokeColor(makeColor(1.0, 1.0, 1.0, 0.14))
    ctx.setLineWidth(4)
    ctx.strokePath()

    // 3. Codex Native open "C" emblem derived from empty-state-dark.svg
    // Source SVG viewBox 436x360 path:
    // M354 78 C298 35 230 22 170 38 C86 60 36 118 36 180 C36 242 86 300 170 322 C230 338 298 325 354 282
    let svgScale: CGFloat = 1.44
    let offsetX: CGFloat = 512.0 - 208.0 * svgScale
    let offsetY: CGFloat = 512.0 - 180.0 * svgScale
    func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
        CGPoint(x: offsetX + x * svgScale, y: offsetY + y * svgScale)
    }

    let cPath = CGMutablePath()
    cPath.move(to: p(354, 78))
    cPath.addCurve(to: p(170, 38), control1: p(298, 35), control2: p(230, 22))
    cPath.addCurve(to: p(36, 180), control1: p(86, 60), control2: p(36, 118))
    cPath.addCurve(to: p(170, 322), control1: p(36, 242), control2: p(86, 300))
    cPath.addCurve(to: p(354, 282), control1: p(230, 338), control2: p(298, 325))

    let strokeWidth: CGFloat = 60.0
    let strokedC = cPath.copy(
        strokingWithWidth: strokeWidth,
        lineCap: .round,
        lineJoin: .round,
        miterLimit: 4
    )

    // Soft glow behind the C arc
    ctx.saveGState()
    ctx.setShadow(
        offset: CGSize(width: 0, height: -4),
        blur: 24,
        color: makeColor(0.38, 0.58, 0.96, 0.28)
    )
    ctx.addPath(strokedC)
    ctx.setFillColor(makeColor(0.95, 0.97, 1.0, 1.0))
    ctx.fillPath()
    ctx.restoreGState()

    // Crisp metallic-platinum vertical gradient on the C arc
    ctx.saveGState()
    ctx.addPath(strokedC)
    ctx.clip()
    let arcColors = [
        makeColor(1.0, 1.0, 1.0, 1.0),
        makeColor(0.88, 0.91, 0.96, 1.0),
        makeColor(0.71, 0.77, 0.87, 1.0),
    ] as CFArray
    let arcGradient = CGGradient(colorsSpace: colorSpace, colors: arcColors, locations: [0.0, 0.55, 1.0])!
    ctx.drawLinearGradient(
        arcGradient,
        start: CGPoint(x: 512, y: 240),
        end: CGPoint(x: 512, y: 784),
        options: []
    )
    ctx.restoreGState()

    // 4. Minimalist coding prompt mark centered inside the C mouth (`> _`)
    let accentColor = makeColor(0.42, 0.68, 1.0, 1.0) // crisp sky-blue accent
    ctx.saveGState()
    ctx.setLineCap(.round)
    ctx.setLineJoin(.round)
    ctx.setLineWidth(40)
    ctx.setStrokeColor(accentColor)
    ctx.setShadow(
        offset: .zero,
        blur: 16,
        color: makeColor(0.35, 0.65, 1.0, 0.35)
    )

    let chevron = CGMutablePath()
    chevron.move(to: CGPoint(x: 452, y: 456))
    chevron.addLine(to: CGPoint(x: 522, y: 512))
    chevron.addLine(to: CGPoint(x: 452, y: 568))
    ctx.addPath(chevron)
    ctx.strokePath()

    // Underscore cursor bar
    let cursor = CGMutablePath()
    cursor.move(to: CGPoint(x: 556, y: 568))
    cursor.addLine(to: CGPoint(x: 632, y: 568))
    ctx.addPath(cursor)
    ctx.setStrokeColor(makeColor(0.92, 0.95, 1.0, 0.95))
    ctx.strokePath()
    ctx.restoreGState()

    ctx.restoreGState()

    guard let image = ctx.makeImage() else {
        throw NSError(domain: "GenerateIcon", code: 2, userInfo: [NSLocalizedDescriptionKey: "Failed to make CGImage"])
    }
    guard let destination = CGImageDestinationCreateWithURL(
        url as CFURL,
        UTType.png.identifier as CFString,
        1,
        nil
    ) else {
        throw NSError(domain: "GenerateIcon", code: 3, userInfo: [NSLocalizedDescriptionKey: "Failed to create PNG destination"])
    }
    CGImageDestinationAddImage(destination, image, nil)
    if !CGImageDestinationFinalize(destination) {
        throw NSError(domain: "GenerateIcon", code: 4, userInfo: [NSLocalizedDescriptionKey: "Failed to finalize PNG"])
    }
}

guard CommandLine.arguments.count == 2 else {
    fputs("usage: generate-icon.swift OUTPUT_ICONSET_DIR\n", stderr)
    exit(1)
}

let outputDir = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
try FileManager.default.createDirectory(at: outputDir, withIntermediateDirectories: true)

for variant in variants {
    try renderIcon(pixels: variant.pixels, to: outputDir.appendingPathComponent(variant.filename))
}
