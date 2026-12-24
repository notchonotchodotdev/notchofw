import AppKit
import NotchoHostKit
import SwiftUI

/// The developer connection's listener.
/// shortcut: listens nowhere, so no session ever asks; the listener and `developer.json` are NOT-321.
final class NoDeveloperListener: DeveloperConnection {
    func start() {}
    func stop() {}
    func answer(session _: String, approved _: Bool) {}
    func disconnect(session _: String) {}
}

/// Reveal Logs: the logs are in the system log, under the app's subsystem, so Console shows them.
@MainActor func openConsole() {
    NSWorkspace.shared.openApplication(
        at: URL(fileURLWithPath: "/System/Applications/Utilities/Console.app"), configuration: .init())
}

/// Settings → Developer: raw SwiftUI, every decision in `DeveloperSettingsModel`.
struct DeveloperSettingsView: View {
    let model: DeveloperSettingsModel

    var body: some View {
        Form {
            Toggle("Developer connection", isOn: Binding(get: { model.on }, set: model.setOn))
            Text("Lets `notcho dev --app` side-load plugins from this Mac. It turns off when Notcho quits.")
                .foregroundStyle(.secondary).font(.caption)
            Section("Approved sessions") {
                if model.approved.isEmpty { Text("None").foregroundStyle(.secondary) }
                ForEach(model.approved) { session in
                    HStack {
                        Text(session.name)
                        Spacer()
                        Button("Disconnect") { model.disconnect(session) }
                    }
                }
            }
            Button("Reveal Logs", action: model.revealLogs)
        }
        .formStyle(.grouped)
        .frame(width: 460)
        .alert(
            "Allow \(model.asking?.name ?? "") to connect?",
            isPresented: Binding(get: { model.asking != nil }, set: { _ in })
        ) {
            if let session = model.asking {
                Button("Allow") { model.answer(session, approved: true) }
                Button("Deny", role: .cancel) { model.answer(session, approved: false) }
            }
        } message: {
            Text("`notcho dev --app` wants to side-load it into Notcho.")
        }
    }
}
