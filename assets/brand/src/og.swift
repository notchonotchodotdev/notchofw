import AppKit

// 1280×640 social preview: the notch, expanded with a sample plugin, above the logo and tagline.
let out = CommandLine.arguments[1]
let dir = CommandLine.arguments[2]
let canvasWidth = 1280.0
let canvasHeight = 640.0
let rep = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: Int(canvasWidth), pixelsHigh: Int(canvasHeight), bitsPerSample: 8, samplesPerPixel: 4,
    hasAlpha: true, isPlanar: false,
    colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
NSGraphicsContext.current!.imageInterpolation = .high
func hex(_ s: String, _ a: CGFloat = 1) -> NSColor {
    let v = UInt32(s.dropFirst(), radix: 16)!
    return NSColor(srgbRed: CGFloat((v >> 16) & 255) / 255, green: CGFloat((v >> 8) & 255) / 255, blue: CGFloat(v & 255) / 255, alpha: a)
}
func rect(_ x: Double, _ y: Double, _ w: Double, _ h: Double) -> NSRect { NSRect(x: x, y: canvasHeight - y - h, width: w, height: h) }
func round(_ r: NSRect, _ rad: Double, _ c: NSColor) {
    c.setFill()
    NSBezierPath(roundedRect: r, xRadius: rad, yRadius: rad).fill()
}
func label(_ s: String, _ size: CGFloat, _ weight: NSFont.Weight, _ color: NSColor, mono: Bool = false) -> NSAttributedString {
    let f = mono ? NSFont.monospacedDigitSystemFont(ofSize: size, weight: weight) : NSFont.systemFont(ofSize: size, weight: weight)
    return NSAttributedString(string: s, attributes: [.font: f, .foregroundColor: color])
}
func put(_ a: NSAttributedString, x: Double, y: Double) { a.draw(at: NSPoint(x: x, y: canvasHeight - y - a.size().height)) }
func centre(_ a: NSAttributedString, y: Double) { put(a, x: (canvasWidth - a.size().width) / 2, y: y) }
hex("#0B0B0C").setFill()
rect(0, 0, canvasWidth, canvasHeight).fill()
hex("#18181B").setFill()
NSBezierPath(roundedRect: rect(40, -40, canvasWidth - 80, 640), xRadius: 36, yRadius: 36).fill()  // the screen
// The notch, expanded: a black panel hanging from the top edge.
let px = (canvasWidth - 560) / 2
let pw = 560.0
let ph = 232.0
// Concave "shoulders" where the notch meets the top edge, then rounded bottom corners.
func p(_ x: Double, _ y: Double) -> NSPoint { NSPoint(x: x, y: canvasHeight - y) }
let s = 32.0
let br = 44.0
let panel = NSBezierPath()
panel.move(to: p(px - s, 0))
panel.curve(to: p(px, s), controlPoint1: p(px - s * 0.45, 0), controlPoint2: p(px, s * 0.45))
panel.line(to: p(px, ph - br))
panel.curve(to: p(px + br, ph), controlPoint1: p(px, ph - br * 0.45), controlPoint2: p(px + br * 0.45, ph))
panel.line(to: p(px + pw - br, ph))
panel.curve(to: p(px + pw, ph - br), controlPoint1: p(px + pw - br * 0.45, ph), controlPoint2: p(px + pw, ph - br * 0.45))
panel.line(to: p(px + pw, s))
panel.curve(to: p(px + pw + s, 0), controlPoint1: p(px + pw, s * 0.45), controlPoint2: p(px + pw + s * 0.45, 0))
panel.close()
NSColor.black.setFill()
panel.fill()
// Sample plugin UI inside it: a ring with the countdown, a title, progress dots and buttons.
let amber = hex("#FFB547")
let cream = hex("#F4F1EA")
let cx = px + 112
let cy = 112.0
let r = 66.0
let track = NSBezierPath()
track.appendArc(withCenter: NSPoint(x: cx, y: canvasHeight - cy), radius: r, startAngle: 0, endAngle: 360)
track.lineWidth = 12
hex("#2A2A2C").setStroke()
track.stroke()
let arc = NSBezierPath()
arc.appendArc(withCenter: NSPoint(x: cx, y: canvasHeight - cy), radius: r, startAngle: 90, endAngle: 90 - 270, clockwise: true)
arc.lineWidth = 12
arc.lineCapStyle = .round
amber.setStroke()
arc.stroke()
let t = label("18:42", 34, .bold, cream, mono: true)
put(t, x: cx - t.size().width / 2, y: cy - 26)
let l = label("left", 15, .regular, hex("#A1A1A6"))
put(l, x: cx - l.size().width / 2, y: cy + 14)
let rx = px + 224
put(label("Focus", 28, .bold, amber), x: rx, y: 40)
for i in 0..<4 {
    let d = NSBezierPath(ovalIn: rect(rx + Double(i) * 20, 92, 12, 12))
    if i < 2 {
        amber.setFill()
        d.fill()
    } else {
        d.lineWidth = 2
        amber.setStroke()
        d.stroke()
    }
}
put(label("2 of 4 before the long break", 15, .regular, hex("#A1A1A6")), x: rx + 88, y: 89)
var bx = rx
for (text, fill, fg) in [
    ("Pause", amber, NSColor.black), ("Skip", hex("#1F1F21"), hex("#E5E5EA")), ("Reset", hex("#1F1F21"), hex("#E5E5EA")),
] {
    let a = label(text, 17, .semibold, fg)
    let w = a.size().width + 40
    round(rect(bx, 132, w, 44), 22, fill)
    put(a, x: bx + 20, y: 154 - a.size().height / 2)
    bx += w + 10
}
// Logo and tagline, centred below.
let markSize = 84.0
let wmH = 50.0
let wmW = wmH * 3448.0 / 749.0
let gap = 22.0
let lx = (canvasWidth - (markSize + gap + wmW)) / 2
NSImage(contentsOfFile: "\(dir)/notcho-mark.svg")!.draw(in: rect(lx, 278, markSize, markSize))
NSImage(contentsOfFile: "\(dir)/notcho-wordmark-light.svg")!.draw(in: rect(lx + markSize + gap, 278 + (markSize - wmH) / 2 + 2, wmW, wmH))
centre(label("Little apps for the top of your screen.", 44, .semibold, cream), y: 396)
centre(label("Write them in TypeScript and JSX. notcho runs them sandboxed and draws them natively.", 22, .regular, hex("#B8B3A9")), y: 460)
centre(label("github.com/notchonotchodotdev/notchofw", 20, .regular, hex("#8A857C")), y: 534)
NSGraphicsContext.restoreGraphicsState()
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: out))
