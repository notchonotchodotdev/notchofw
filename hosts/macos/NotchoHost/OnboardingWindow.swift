import AppKit
import SwiftUI

/// The one-screen onboarding (spec §15.6): when to show it is `NotchoHostKit.Onboarding`'s.
final class OnboardingWindow {
    private var window: NSWindow?

    /// Shows the window; "Got it" closes it and calls `gotIt`.
    func show(gotIt: @escaping () -> Void) {
        let view = OnboardingView { [weak self] in
            gotIt()
            self?.window?.close()
        }
        let window = NSWindow(contentViewController: NSHostingController(rootView: view))
        window.title = String(localized: "Welcome to notcho")
        window.styleMask = [.titled]
        window.isReleasedWhenClosed = false
        self.window = window
        NSApp.activate()
        window.center()
        window.makeKeyAndOrderFront(nil)
    }
}

/// What notcho is, that it comes with Focus, and "Got it".
struct OnboardingView: View {
    let gotIt: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Welcome to notcho").font(.title2.bold())
            Text("notcho puts small plugins in your Mac's notch. Hover over the notch, or press the hotkey, to open it.")
            Text(
                "notcho comes with Focus, a Pomodoro timer, which asks for its permissions before it installs. Turn plugins on or off, or install more, from the notcho menu in the menu bar."
            )
            HStack {
                Spacer()
                Button("Got it", action: gotIt).keyboardShortcut(.defaultAction)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(20)
        .frame(width: 400)
    }
}
