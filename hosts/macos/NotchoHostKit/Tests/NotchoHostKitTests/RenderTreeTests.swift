import Foundation
import Testing

@testable import NotchoHostKit

/// The protocol's generated icon map, as the app bundles it.
let generatedIcons: IconMap = {
    let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appendingPathComponent("../../../../../crates/notcho-protocol/generated/icons.json").standardized
    return IconMap(json: try! Data(contentsOf: url))!
}()

/// A render frame of plugin `p` at revision 7 with `slots` (JSON object members).
private func frame(_ slots: String) -> RenderFrame? {
    RenderFrame(json: #"{"seq":3,"plugin":"p","revision":7,"slots":{\#(slots)}}"#, icons: generatedIcons)
}

/// `node` (JSON) as the expanded slot's tree.
private func tree(_ node: String) -> RenderNode? {
    frame(#""expanded":\#(node)"#)?.slots[.expanded] ?? nil
}

/// The component of a node of `type` with `props` (JSON object members).
private func component(_ type: String, _ props: String = "") -> Component? {
    tree(#"{"type":"\#(type)","props":{\#(props)}}"#)?.component
}

@Test func aFrameNamesItsPluginRevisionAndSlots() throws {
    let read = try #require(frame(#""compactLeading":{"type":"Divider","props":{}},"expanded":null,"later":{"type":"Divider","props":{}}"#))
    #expect(read.plugin == "p")
    #expect(read.revision == 7)
    #expect(read.slots.count == 2, "a left-out slot is unchanged, an unknown one dropped")
    #expect(read.slots[.compactLeading]??.component == .divider)
    #expect(read.slots[.expanded] == .some(nil), "null empties the slot")
    #expect(read.slots[.compactTrailing] == nil)
}

@Test(arguments: [
    "not json", #"{"seq":1,"plugin":"p","slots":{}}"#,
    #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":{"type":"Marquee","props":{}}}}"#,
    #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":{"type":"Text","props":{}}}}"#,
    #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":{"type":"Stack"}}}"#,
    #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":{"type":"Stack","props":{"spacing":"wide"}}}}"#,
])
func aFrameThatDoesNotParseIsDropped(json: String) {
    #expect(RenderFrame(json: json, icons: generatedIcons) == nil)
}

@Test func everyComponentTakesItsDefaults() {
    let defaults: [(String, String, Component)] = [
        ("Stack", "", .stack(.init())), ("Overlay", "", .overlay(.init())), ("Spacer", "", .spacer(.init())),
        ("Divider", "", .divider), ("List", "", .list),
        ("Text", #""value":"Hi""#, .text(.init(content: .value("Hi"), tabularDigits: false))),
        ("DateText", #""style":"clock""#, .dateText(.init(style: .clock, textStyle: .body, weight: .regular, tabularDigits: true))),
        ("Icon", #""name":"play""#, .icon(.init(symbol: "play.fill"))),
        ("Image", #""src":"assets/a.png""#, .image(.init(src: "assets/a.png"))),
        ("Button", "", .button(.init())),
        ("Toggle", #""value":true,"label":"On""#, .toggle(.init(value: true, label: "On"))),
        ("Slider", #""value":2,"min":0,"max":10"#, .slider(.init(value: 2, min: 0, max: 10))),
        ("ProgressBar", "", .progressBar(.init())), ("ProgressRing", "", .progressRing(.init())),
        ("TextField", #""value":"""#, .textField(.init(value: ""))),
    ]
    for (type, props, expected) in defaults {
        #expect(component(type, props) == expected, "\(type)")
    }
}

@Test func everyComponentReadsEveryProp() {
    let set: [(String, String, Component)] = [
        (
            "Stack", #""direction":"row","spacing":4,"align":"stretch","justify":"between""#,
            .stack(.init(direction: .row, spacing: 4, align: .stretch, justify: .between))
        ),
        ("Overlay", #""align":"bottomEnd""#, .overlay(.init(align: .bottomEnd))),
        ("Spacer", #""minLength":8"#, .spacer(.init(minLength: 8))),
        (
            "Text", ##""value":"Hi","style":"caption","color":"#FF000080","lines":2,"weight":"bold","tabularDigits":true"##,
            .text(
                .init(
                    content: .value("Hi"), style: .caption, color: .rgba(red: 1, green: 0, blue: 0, alpha: 128.0 / 255), lines: 2,
                    weight: .bold, tabularDigits: true))
        ),
        (
            "DateText",
            #""date":1000,"style":"timer","countsDown":true,"textStyle":"largeTitle","weight":"semibold","color":"mint","tabularDigits":false"#,
            .dateText(
                .init(
                    date: 1000, style: .timer, countsDown: true, textStyle: .largeTitle, weight: .semibold, color: .named("mint"),
                    tabularDigits: false))
        ),
        ("Icon", #""name":"pause","size":24,"color":"accent""#, .icon(.init(symbol: "pause.fill", size: 24, color: .named("accent")))),
        (
            "Image", #""src":"https://a.example/i.png","fit":"cover","radius":6"#,
            .image(.init(src: "https://a.example/i.png", fit: .cover, radius: 6))
        ),
        (
            "Button", #""label":"Go","icon":"play","variant":"destructive","color":"orange""#,
            .button(.init(label: "Go", symbol: "play.fill", variant: .destructive, color: .named("orange")))
        ),
        (
            "Slider", ##""value":0.5,"min":0,"max":1,"step":0.1,"color":"#FFB547""##,
            .slider(.init(value: 0.5, min: 0, max: 1, step: 0.1, color: .rgba(red: 1, green: 181.0 / 255, blue: 71.0 / 255, alpha: 1)))
        ),
        ("ProgressBar", #""value":0.25,"color":"green""#, .progressBar(.init(value: 0.25, color: .named("green")))),
        (
            "ProgressRing", ##""value":1,"size":30,"lineWidth":4,"color":"#0F0""##,
            .progressRing(.init(value: 1, size: 30, lineWidth: 4, color: .rgba(red: 0, green: 1, blue: 0, alpha: 1)))
        ),
        ("TextField", #""value":"a","placeholder":"Name""#, .textField(.init(value: "a", placeholder: "Name"))),
    ]
    for (type, props, expected) in set {
        #expect(component(type, props) == expected, "\(type)")
    }
}

/// Every value of every enumerated prop (spec §10.5).
@Test func everyEnumeratedValueParses() {
    for value in ["row", "column"] {
        #expect(component("Stack", #""direction":"\#(value)""#) != nil, "\(value)")
    }
    for value in ["start", "center", "end", "stretch"] {
        #expect(component("Stack", #""align":"\#(value)""#) != nil, "\(value)")
    }
    for value in ["start", "center", "end", "between"] {
        #expect(component("Stack", #""justify":"\#(value)""#) != nil, "\(value)")
    }
    for value in ["topStart", "top", "topEnd", "start", "center", "end", "bottomStart", "bottom", "bottomEnd"] {
        #expect(component("Overlay", #""align":"\#(value)""#) != nil, "\(value)")
    }
    for value in ["largeTitle", "title", "headline", "body", "callout", "subheadline", "footnote", "caption"] {
        #expect(component("Text", #""value":"","style":"\#(value)""#) != nil, "\(value)")
    }
    for value in ["regular", "medium", "semibold", "bold"] {
        #expect(component("Text", #""value":"","weight":"\#(value)""#) != nil, "\(value)")
    }
    for value in ["clock", "time", "timer", "relative"] {
        #expect(component("DateText", #""style":"\#(value)""#) != nil, "\(value)")
    }
    for value in ["contain", "cover"] {
        #expect(component("Image", #""src":"a","fit":"\#(value)""#) != nil, "\(value)")
    }
    for value in ["primary", "secondary", "plain", "destructive"] {
        #expect(component("Button", #""variant":"\#(value)""#) != nil, "\(value)")
    }
    #expect(component("Stack", #""direction":"diagonal""#) == nil, "an unknown value doesn't parse")
}

@Test func textFormatsParse() {
    let formats: [(String, Component.TextFormat)] = [
        (#"{"number":{"value":3}}"#, .number(.init(value: 3))),
        (
            #"{"number":{"value":3.5,"style":"currency","currency":"EUR","minimumFractionDigits":1,"maximumFractionDigits":2,"notation":"compact"}}"#,
            .number(
                .init(value: 3.5, style: .currency, currency: "EUR", minimumFractionDigits: 1, maximumFractionDigits: 2, notation: .compact)
            )
        ),
        (#"{"number":{"value":0.5,"style":"percent","notation":"standard"}}"#, .number(.init(value: 0.5, style: .percent))),
        (#"{"date":{"value":0}}"#, .date(.init(value: 0))),
        (#"{"date":{"value":-5,"dateStyle":"full","timeStyle":"short"}}"#, .date(.init(value: -5, dateStyle: .full, timeStyle: .short))),
        (#"{"date":{"value":1,"dateStyle":"long","timeStyle":"medium"}}"#, .date(.init(value: 1, dateStyle: .long, timeStyle: .medium))),
    ]
    for (json, expected) in formats {
        #expect(component("Text", #""format":\#(json)"#) == .text(.init(content: .format(expected))), "\(json)")
    }
    for unit in ["second", "minute", "hour", "day", "week", "month", "year"] {
        let expected = Component.TextFormat.relative(value: -3, unit: .init(rawValue: unit)!)
        #expect(component("Text", #""format":{"relative":{"value":-3,"unit":"\#(unit)"}}"#) == .text(.init(content: .format(expected))))
    }
    #expect(component("Text", #""format":{"sparkle":{}}"#) == nil)
}

@Test func layoutAndAccessibilityPropsAreRead() throws {
    let node = try #require(
        tree(
            #"{"type":"Button","props":{"label":"Go","padding":4,"width":40,"height":20,"minWidth":10,"maxWidth":80,"grow":2,"#
                + #""accessibilityLabel":"Start","accessibilityHidden":true},"handlers":{"onPress":"1.2"}}"#))
    #expect(node.layout == Layout(padding: 4, width: 40, height: 20, minWidth: 10, maxWidth: 80, grow: 2))
    #expect(node.accessibilityLabel == "Start")
    #expect(node.accessibilityHidden)
    #expect(node.handlers == ["onPress": "1.2"])
    let plain = try #require(tree(#"{"type":"Divider","props":{}}"#))
    #expect(plain.type == "Divider")
    #expect(plain.layout == Layout())
    #expect(plain.accessibilityLabel == nil)
    #expect(!plain.accessibilityHidden)
    #expect(plain.handlers.isEmpty)
    #expect(plain.children.isEmpty)
}

/// A container's box style and every component's opacity (spec §10.5), defaults applied.
@Test func boxStyleIsRead() throws {
    let card = try #require(
        tree(
            ##"{"type":"Stack","props":{"background":"#2C2C2E","radius":12,"borderColor":"orange","borderWidth":2,"opacity":0.9}}"##))
    #expect(
        card.style
            == BoxStyle(
                background: NotchColor("#2C2C2E"), radius: 12, border: .init(width: 2, color: .named("orange")), opacity: 0.9))
    #expect(card.style.clips, "a rounded box clips its children to its corners")
    let plain = try #require(tree(#"{"type":"Overlay","props":{}}"#))
    #expect(plain.style == BoxStyle())
    #expect(plain.style == BoxStyle(background: nil, radius: 0, border: nil, opacity: 1))
    #expect(!plain.style.clips, "a square box clips nothing, as before")
    let leaf = try #require(tree(#"{"type":"Text","props":{"value":"a","opacity":0}}"#))
    #expect(leaf.style == BoxStyle(opacity: 0))
}

@Test(arguments: [
    (#""borderWidth":3"#, BoxStyle.Border(width: 3, color: BoxStyle.defaultBorderColor)),
    (#""borderColor":"white""#, BoxStyle.Border(width: 1, color: .named("white"))),
    (#""borderColor":"white","borderWidth":0"#, nil),
    (#""radius":4"#, nil),
])
func aBorderTakesTheDefaultColourOrWidth(props: String, border: BoxStyle.Border?) throws {
    let node = try #require(tree(#"{"type":"Stack","props":{\#(props)}}"#))
    #expect(node.style.border == border)
    #expect(BoxStyle.defaultBorderColor == .named("tertiary"))
}

@Test func siblingsAreKnownByKeyElsePosition() throws {
    let node = try #require(
        tree(
            #"{"type":"Stack","key":"root","props":{},"children":[{"type":"Divider","props":{}},{"type":"Divider","key":"a","props":{}},"#
                + #"{"type":"Divider","key":"b","props":{}},{"type":"Divider","key":"b","props":{}}]}"#))
    #expect(node.id == .key("root"))
    #expect(node.children.map(\.id) == [.position(0), .key("a"), .position(2), .position(3)], "duplicate keys fall back to positions")
    #expect(tree(#"{"type":"Divider","props":{}}"#)?.id == .position(0))
}

@Test func iconsMapToSFSymbolsAndUnknownOnesToThePlaceholder() {
    #expect(generatedIcons.symbol("pause") == "pause.fill")
    #expect(generatedIcons.symbol("no-such-icon") == IconMap.placeholder)
    #expect(component("Icon", #""name":"no-such-icon""#) == .icon(.init(symbol: IconMap.placeholder)))
    #expect(IconMap().symbol("play") == IconMap.placeholder)
    #expect(IconMap(json: Data("[]".utf8)) == nil)
    let bare = RenderFrame(
        json: #"{"plugin":"p","revision":1,"slots":{"expanded":{"type":"Icon","props":{"name":"play"}}}}"#, icons: IconMap())
    #expect(bare?.slots[.expanded]??.component == .icon(.init(symbol: IconMap.placeholder)))
}

@Test func theNotchIsDarkAndHighContrastUnderIncreaseContrast() {
    #expect(PanelAppearance(increaseContrast: false) == .dark)
    #expect(PanelAppearance(increaseContrast: true) == .highContrastDark)
    #expect(PanelAppearance.dark.rawValue == "NSAppearanceNameDarkAqua")
    #expect(PanelAppearance.highContrastDark.rawValue == "NSAppearanceNameAccessibilityHighContrastDarkAqua")
}

@Test(arguments: [("ar", true), ("he-IL", true), ("fa", true), ("en-US", false), ("ja", false)])
func rowsRunRightToLeftInRightToLeftLanguages(language: String, expected: Bool) {
    #expect(rightToLeft(language: language) == expected)
}

@Test func noLanguageRunsLeftToRight() {
    #expect(!rightToLeft(language: nil))
}

/// The core loads each `Image` the frame shows (spec §10.5); the host marks the same ones shown.
@Test func aTreeListsItsImageSourcesDepthFirst() throws {
    let image = { (src: String) in #"{"type":"Image","props":{"src":"\#(src)"}}"# }
    let root = try #require(
        tree(
            #"{"type":"Stack","props":{},"children":[\#(image("a")),{"type":"Overlay","props":{},"children":[\#(image("b"))]},\#(image("a"))]}"#
        ))
    #expect(root.imageSources == ["a", "b", "a"])
    #expect(try #require(tree(#"{"type":"Divider","props":{}}"#)).imageSources.isEmpty)
}

/// Dots and status (T-1714): the outlined and the filled circle.
@Test func circlesMapToTheirSFSymbols() {
    #expect(component("Icon", #""name":"circle","size":8"#) == .icon(.init(symbol: "circle", size: 8)))
    #expect(component("Icon", #""name":"circle-filled","size":8"#) == .icon(.init(symbol: "circle.fill", size: 8)))
}
