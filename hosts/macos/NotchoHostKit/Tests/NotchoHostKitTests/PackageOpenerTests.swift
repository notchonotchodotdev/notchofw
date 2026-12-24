import Foundation
import Testing

@testable import NotchoHostKit

private struct Refused: Error, CustomStringConvertible {
    var description: String { "invalid command: no such file" }
}

@MainActor
private final class Harness {
    var installed: [String] = []
    var notices: [NoticeText] = []
    var refuse: Set<String> = []
    lazy var opener = PackageOpener(describe: { "described: \($0)" }, failed: { [unowned self] in notices.append($0) })

    func ready() {
        opener.install = { [unowned self] path in
            if refuse.contains(path) { throw Refused() }
            installed.append(path)
        }
    }
}

private func file(_ name: String) -> URL { URL(fileURLWithPath: "/tmp/My Plugins/\(name)") }

@Test func aPackageIsAFileNamedNotchoplugin() {
    #expect(PackageOpener.isPackage(file("weather.notchoplugin")))
    #expect(PackageOpener.isPackage(file("Weather.NotchoPlugin")))
    #expect(!PackageOpener.isPackage(file("weather.zip")))
    #expect(!PackageOpener.isPackage(file("notchoplugin")))
    #expect(!PackageOpener.isPackage(URL(string: "https://example.com/weather.notchoplugin")!))
}

@Test func aDragIsAcceptedWhenItCarriesAPackage() {
    #expect(PackageOpener.accepts([file("a.txt"), file("b.notchoplugin")]))
    #expect(!PackageOpener.accepts([file("a.txt")]))
    #expect(!PackageOpener.accepts([]))
}

@MainActor
@Test func openingInstallsEachPackageInOrder() {
    let h = Harness()
    h.ready()
    h.opener.open([file("a.notchoplugin"), file("b.notchoplugin")])
    #expect(h.installed == ["/tmp/My Plugins/a.notchoplugin", "/tmp/My Plugins/b.notchoplugin"])
    #expect(h.notices.isEmpty)
}

/// A file opened at launch arrives before the core is built: it waits for it.
@MainActor
@Test func aPackageOpenedBeforeTheCoreIsReadyWaitsForIt() {
    let h = Harness()
    h.opener.open([file("a.notchoplugin")])
    #expect(h.installed.isEmpty)
    h.ready()
    #expect(h.installed == ["/tmp/My Plugins/a.notchoplugin"])
    h.opener.open([file("b.notchoplugin")])
    #expect(h.installed.count == 2, "installed once each")
}

@MainActor
@Test func anotherFileIsRefusedWithANotice() {
    let h = Harness()
    h.ready()
    h.opener.open([file("photo.png"), file("a.notchoplugin")])
    #expect(h.installed == ["/tmp/My Plugins/a.notchoplugin"])
    #expect(
        h.notices == [
            NoticeText(
                level: .error, plugin: nil,
                message: "“photo.png” couldn't be installed: it isn't a notcho plugin (.notchoplugin).")
        ])
}

/// A file the core can't open is refused at once; a corrupt one is refused by the core later, as
/// an error notice of its own. Either way the rest still install.
@MainActor
@Test func aPackageTheCoreRefusesIsANoticeAndTheRestStillInstall() {
    let h = Harness()
    h.refuse = ["/tmp/My Plugins/a.notchoplugin"]
    h.ready()
    h.opener.open([file("a.notchoplugin"), file("b.notchoplugin")])
    #expect(h.installed == ["/tmp/My Plugins/b.notchoplugin"])
    #expect(
        h.notices == [
            NoticeText(
                level: .error, plugin: nil,
                message: "“a.notchoplugin” couldn't be installed: described: invalid command: no such file")
        ])
}
