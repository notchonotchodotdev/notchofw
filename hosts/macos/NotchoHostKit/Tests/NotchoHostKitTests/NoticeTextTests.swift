import Testing

@testable import NotchoHostKit

@Test func aNoticeIsTitledByItsSeverity() {
    let info = NoticeText(level: .info, plugin: nil, message: "m")
    #expect((info.title, info.subtitle, info.body) == ("Notcho", nil, "m"))
    #expect(NoticeText(level: .warning, plugin: nil, message: "m").title == "Notcho warning")
    #expect(NoticeText(level: .error, plugin: nil, message: "m").title == "Notcho error")
}

@Test func aNoticeAboutAPluginNamesIt() {
    #expect(NoticeText(level: .error, plugin: "com.example.a", message: "m").subtitle == "com.example.a")
}
