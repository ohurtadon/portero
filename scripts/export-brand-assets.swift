import AppKit
import Foundation

struct Export {
    let source: URL
    let destination: URL
    let width: Int
    let height: Int
}

let root = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
let brandDirectory = root.appendingPathComponent("design/brand", isDirectory: true)
let previewDirectory = brandDirectory.appendingPathComponent("exports", isDirectory: true)
let assetDirectory = root.appendingPathComponent("app/Portinel/Assets.xcassets", isDirectory: true)

func exportPNG(_ export: Export) throws {
    guard let image = NSImage(contentsOf: export.source) else {
        throw NSError(domain: "BrandAssetExport", code: 1, userInfo: [NSLocalizedDescriptionKey: "Could not read SVG at \(export.source.path)"])
    }

    let pixelSize = NSSize(width: export.width, height: export.height)
    guard let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: export.width,
        pixelsHigh: export.height,
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .deviceRGB,
        bytesPerRow: 0,
        bitsPerPixel: 0
    ) else {
        throw NSError(domain: "BrandAssetExport", code: 2, userInfo: [NSLocalizedDescriptionKey: "Could not allocate bitmap for \(export.destination.path)"])
    }

    bitmap.size = pixelSize
    NSGraphicsContext.saveGraphicsState()
    defer { NSGraphicsContext.restoreGraphicsState() }
    guard let context = NSGraphicsContext(bitmapImageRep: bitmap) else {
        throw NSError(domain: "BrandAssetExport", code: 3, userInfo: [NSLocalizedDescriptionKey: "Could not create bitmap context"])
    }
    NSGraphicsContext.current = context
    context.imageInterpolation = .high
    NSColor.clear.setFill()
    NSRect(origin: .zero, size: pixelSize).fill(using: .copy)

    let scale = min(pixelSize.width / image.size.width, pixelSize.height / image.size.height)
    let fittedSize = NSSize(width: image.size.width * scale, height: image.size.height * scale)
    let destinationRect = NSRect(
        x: (pixelSize.width - fittedSize.width) / 2,
        y: (pixelSize.height - fittedSize.height) / 2,
        width: fittedSize.width,
        height: fittedSize.height
    )
    image.draw(in: destinationRect, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: false, hints: [.interpolation: NSImageInterpolation.high])

    guard let data = bitmap.representation(using: .png, properties: [:]) else {
        throw NSError(domain: "BrandAssetExport", code: 4, userInfo: [NSLocalizedDescriptionKey: "Could not encode PNG at \(export.destination.path)"])
    }
    try FileManager.default.createDirectory(at: export.destination.deletingLastPathComponent(), withIntermediateDirectories: true)
    try data.write(to: export.destination)
}

let appIconSource = brandDirectory.appendingPathComponent("portinel-app-icon.svg")
let menuIconSource = brandDirectory.appendingPathComponent("portinel-menu.svg")
let markSource = brandDirectory.appendingPathComponent("portinel-mark.svg")
let darkMarkSource = brandDirectory.appendingPathComponent("portinel-mark-dark-ui.svg")
let brandVariants: [(String, String)] = [
    ("portinel-mark", "portinel-mark.svg"),
    ("portinel-mark-stopped", "portinel-mark-stopped.svg"),
    ("portinel-mark-dark", "portinel-mark-dark.svg"),
    ("portinel-mark-dark-ui", "portinel-mark-dark-ui.svg"),
    ("portinel-mark-monochrome", "portinel-mark-monochrome.svg"),
    ("portinel-mark-outline", "portinel-mark-outline.svg"),
]
let appIconDirectory = assetDirectory.appendingPathComponent("AppIcon.appiconset", isDirectory: true)
let menuIconDirectory = assetDirectory.appendingPathComponent("PortinelMenuIcon.imageset", isDirectory: true)
let markDirectory = assetDirectory.appendingPathComponent("PortinelMark.imageset", isDirectory: true)

var exports: [Export] = []
let appIconSizes: [(String, Int)] = [
    ("icon_16.png", 16),
    ("icon_16@2x.png", 32),
    ("icon_32.png", 32),
    ("icon_32@2x.png", 64),
    ("icon_128.png", 128),
    ("icon_128@2x.png", 256),
    ("icon_256.png", 256),
    ("icon_256@2x.png", 512),
    ("icon_512.png", 512),
    ("icon_512@2x.png", 1024),
]
for (filename, size) in appIconSizes {
    exports.append(Export(
        source: appIconSource,
        destination: appIconDirectory.appendingPathComponent(filename),
        width: size,
        height: size
    ))
}
exports.append(Export(source: menuIconSource, destination: menuIconDirectory.appendingPathComponent("portinel-menu-18.png"), width: 18, height: 18))
exports.append(Export(source: menuIconSource, destination: menuIconDirectory.appendingPathComponent("portinel-menu-36.png"), width: 36, height: 36))
exports.append(Export(source: markSource, destination: markDirectory.appendingPathComponent("portinel-mark-24.png"), width: 24, height: 27))
exports.append(Export(source: markSource, destination: markDirectory.appendingPathComponent("portinel-mark-48.png"), width: 48, height: 54))
exports.append(Export(source: darkMarkSource, destination: markDirectory.appendingPathComponent("portinel-mark-dark-24.png"), width: 24, height: 27))
exports.append(Export(source: darkMarkSource, destination: markDirectory.appendingPathComponent("portinel-mark-dark-48.png"), width: 48, height: 54))
for (name, filename) in brandVariants {
    exports.append(Export(
        source: brandDirectory.appendingPathComponent(filename),
        destination: previewDirectory.appendingPathComponent("\(name)-512.png"),
        width: 512,
        height: 576
    ))
}

for export in exports {
    try exportPNG(export)
    print("Exported \(export.destination.path)")
}
