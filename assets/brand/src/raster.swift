import AppKit

// Usage: raster <svg> <png> <width> [height] — draws the SVG scaled to fill the size.
let a = CommandLine.arguments
func render(_ svg: String, _ png: String, _ w: Int, _ h: Int) {
    guard let img = NSImage(contentsOfFile: svg) else { fatalError("cannot read \(svg)") }
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: w, pixelsHigh: h, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = NSSize(width: w, height: h)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSGraphicsContext.current?.imageInterpolation = .high
    img.draw(in: NSRect(x: 0, y: 0, width: w, height: h))
    NSGraphicsContext.restoreGraphicsState()
    try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: png))
}
render(a[1], a[2], Int(a[3])!, Int(a.count > 4 ? a[4] : a[3])!)
