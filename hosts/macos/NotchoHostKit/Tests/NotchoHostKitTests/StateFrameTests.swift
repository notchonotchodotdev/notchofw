import CoreGraphics
import Testing

@testable import NotchoHostKit

/// A state frame with `appearance` as the core resolves it (spec §9.1) and `extra` fields of its own.
private func frame(_ type: String, _ rect: CGRect, animation: String = #"{"type":"none"}"#, appearance: String = "") -> StateFrame? {
    StateFrame(
        json: """
            {"seq":1,"state":{"type":"\(type)"},"display":"D",\
            "frame":{"x":\(rect.minX),"y":\(rect.minY),"width":\(rect.width),"height":\(rect.height)},\
            "animation":\(animation),\
            "appearance":{"cornerRadius":{"compact":{"top":0,"bottom":14},"expanded":{"top":0,"bottom":32}}\(appearance)}}
            """)
}

/// The defaults a 14" MacBook Pro shows (notch 206 × 32 at x 653) and a 1512 pt wide display
/// without one (the 200 × 32 island at x 656), each with an 80 pt slot either side when compact.
private let displays: [(name: String, compact: CGRect, peek: CGRect, expanded: CGRect)] = [
    (
        "notch", CGRect(x: 573, y: 0, width: 366, height: 32), CGRect(x: 569, y: 0, width: 374, height: 36),
        CGRect(x: 516, y: 0, width: 480, height: 200)
    ),
    (
        "island", CGRect(x: 576, y: 0, width: 360, height: 32), CGRect(x: 572, y: 0, width: 368, height: 36),
        CGRect(x: 516, y: 0, width: 480, height: 200)
    ),
]

/// The path drawn at each state, notch and island (in place of snapshot images): its bounds and,
/// inside them, the corners cut off by the bottom radius.
@Test(arguments: displays)
func eachStateDrawsItsFrameWithItsRadii(display: (name: String, compact: CGRect, peek: CGRect, expanded: CGRect)) throws {
    for (state, rect, bottom) in [("idle", display.compact, 14.0), ("peek", display.peek, 14), ("expanded", display.expanded, 32)] {
        let look = try #require(frame(state, rect)?.look(on: .zero), "\(display.name) \(state)")
        #expect(look.shape == NotchShape(frame: rect, top: 0, bottom: bottom), "\(display.name) \(state)")
        let outline = look.shape.outline
        #expect(roughly(outline.boundingBoxOfPath, rect), "\(display.name) \(state)")
        #expect(outline.contains(CGPoint(x: rect.minX + 0.5, y: rect.minY + 0.5)), "square top corners")
        #expect(!outline.contains(CGPoint(x: rect.minX + 1, y: rect.maxY - 1)), "rounded bottom-left")
        #expect(!outline.contains(CGPoint(x: rect.maxX - 1, y: rect.maxY - 1)), "rounded bottom-right")
        #expect(outline.contains(CGPoint(x: rect.midX, y: rect.maxY - 0.5)))
    }
}

@Test func theShapeIsDrawnLocalToItsDisplay() {
    let look = frame("idle", CGRect(x: 2085, y: -98, width: 360, height: 32))?.look(on: CGRect(x: 1512, y: -98, width: 1920, height: 1080))
    #expect(look?.shape.frame == CGRect(x: 573, y: 0, width: 360, height: 32))
}

/// The compact slots are placed beside the display's notch, or the island where it has none.
@Test func theCompactSlotsAreBesideTheDisplaysNotch() {
    let state = frame("idle", CGRect(x: 533, y: 0, width: 446, height: 32))
    let notched = state?.look(on: CGRect(x: 0, y: 0, width: 1512, height: 982), notch: CGRect(x: 653, y: 0, width: 206, height: 32))
    #expect(
        notched?.compactSlots
            == CompactSlots(shape: CGRect(x: 533, y: 0, width: 446, height: 32), notch: CGRect(x: 653, y: 0, width: 206, height: 32)))
    #expect(notched?.compactSlots.leading.width == 108)
    let island = state?.look(on: CGRect(x: 0, y: 0, width: 1512, height: 982))
    #expect(island?.compactSlots.leading.width == 111, "the island is centred in the shape")
}

@Test func aHiddenNotchDrawsNothing() {
    #expect(frame("hidden", CGRect(x: 0, y: 0, width: 200, height: 32))?.look(on: .zero) == nil)
}

/// The core always sets these; without them a frame draws black, with no border or shadow.
@Test func theLookComesFromTheAppearance() {
    let rect = CGRect(x: 0, y: 0, width: 480, height: 200)
    let styled = frame(
        "expanding", rect,
        appearance: ##","background":"#1C1C1E","border":{"width":1,"color":"accent"},"shadow":{"radius":20,"opacity":0.5}"##)
    let grey: Double = 0x1C / 255
    let blue: Double = 0x1E / 255
    #expect(styled?.look(on: .zero)?.background == .rgba(red: grey, green: grey, blue: blue, alpha: 1))
    #expect(styled?.look(on: .zero)?.border == NotchLook.Border(width: 1, color: .named("accent")))
    #expect(styled?.look(on: .zero)?.shadow == NotchLook.Shadow(radius: 20, opacity: 0.5))
    let plain = frame("expanded", rect)?.look(on: .zero)
    #expect(plain?.background == .rgba(red: 0, green: 0, blue: 0, alpha: 1))
    #expect(plain?.border == nil)
    #expect(plain?.shadow == nil)
}

/// The appearance's shadow is for the expanded panel only.
@Test(arguments: ["idle", "peek", "collapsing"])
func theCompactShapesCastNoShadow(state: String) {
    let look = frame(state, CGRect(x: 0, y: 0, width: 200, height: 32), appearance: #","shadow":{"radius":20,"opacity":0.5}"#)
    #expect(look?.look(on: .zero)?.shadow == nil)
}

@Test(arguments: [
    (#"{"type":"none"}"#, NotchLook.Motion.jump),
    (#"{"type":"spring","value":{"response":0.38,"dampingFraction":0.82}}"#, .spring(response: 0.38, dampingFraction: 0.82)),
    (#"{"type":"crossFade"}"#, .crossFade),
])
func theFrameSaysHowToMoveThere(animation: String, motion: NotchLook.Motion) {
    #expect(frame("idle", CGRect(x: 0, y: 0, width: 200, height: 32), animation: animation)?.look(on: .zero)?.motion == motion)
}

@Test func anAnimationItDoesntKnowIsAJump() {
    #expect(frame("idle", CGRect(x: 0, y: 0, width: 200, height: 32), animation: #"{"type":"bounce"}"#)?.look(on: .zero)?.motion == .jump)
}

@Test(arguments: [
    ("#FFF", NotchColor.rgba(red: 1, green: 1, blue: 1, alpha: 1)),
    ("#ff000080", .rgba(red: 1, green: 0, blue: 0, alpha: 128.0 / 255)),
    ("#00Ff00", .rgba(red: 0, green: 1, blue: 0, alpha: 1)),
    ("#0f08", .named("#0f08")),
    ("#GG0000", .named("#GG0000")),
    ("accent", .named("accent")),
])
func coloursAreHexOrNamed(text: String, colour: NotchColor) {
    #expect(NotchColor(text) == colour)
}
