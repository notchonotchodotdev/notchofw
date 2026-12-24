import Foundation
import Testing

@testable import NotchoHostKit

private let folder = URL(fileURLWithPath: "/Users/me/Library/Logs/dev notcho", isDirectory: true)

@Test func revealLogsSelectsTheLogFileOnceItExists() {
    var asked: [String] = []
    let reveal = Logs.reveal(in: folder) {
        asked.append($0)
        return true
    }
    #expect(reveal == .file(folder.appendingPathComponent("notcho.log")))
    #expect(asked == ["/Users/me/Library/Logs/dev notcho/notcho.log"])
}

@Test func revealLogsOpensConsoleWhileThereIsNoLogFile() {
    #expect(Logs.reveal(in: folder) { _ in false } == .console)
}
