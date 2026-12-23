import AppKit
import NotchoCoreFFI
import NotchoHostKit

/// The app's entry point: a menu bar app (`LSUIElement`) with no window yet.
@main
enum NotchoApp {
    private static let delegate = AppDelegate()

    static func main() {
        let app = NSApplication.shared
        app.delegate = delegate
        app.run()
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        let core = versions()
        let line =
            "Notcho launched: host kit \(NotchoHostKit.version), core \(core.core), "
            + "protocol \(core.protocol), bridge ABI \(core.bridgeAbi)\n"
        // The smoke test (hosts/macos/smoke.sh) waits for this line; stderr isn't buffered.
        FileHandle.standardError.write(Data(line.utf8))
    }
}
