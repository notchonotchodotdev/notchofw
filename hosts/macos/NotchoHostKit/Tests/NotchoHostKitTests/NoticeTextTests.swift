import Testing

@testable import NotchoHostKit

@Test func aNoticeIsTitledByItsSeverity() {
    #expect(NoticeText(level: .info, plugin: nil, message: "m") == NoticeText(title: "Notcho", subtitle: nil, body: "m"))
    #expect(NoticeText(level: .warning, plugin: nil, message: "m").title == "Notcho warning")
    #expect(NoticeText(level: .error, plugin: nil, message: "m").title == "Notcho error")
}

@Test func aNoticeAboutAPluginNamesIt() {
    #expect(NoticeText(level: .error, plugin: "com.example.a", message: "m").subtitle == "com.example.a")
}
