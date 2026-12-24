import Testing

@testable import NotchoHostKit

@Test func aNoticeIsTitledByItsSeverity() {
    let info = NoticeText(level: .info, plugin: nil, message: "m")
    #expect((info.title, info.subtitle, info.body) == ("notcho", nil, "m"))
    #expect(NoticeText(level: .warning, plugin: nil, message: "m").title == "notcho warning")
    #expect(NoticeText(level: .error, plugin: nil, message: "m").title == "notcho error")
}

@Test func aNoticeAboutAPluginNamesIt() {
    #expect(NoticeText(level: .error, plugin: "com.example.a", message: "m").subtitle == "com.example.a")
}
