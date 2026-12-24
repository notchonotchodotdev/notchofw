import AppKit
import NotchoHostKit
import SwiftUI

/// Reveal Logs: the log file in Finder, or Console, which has the system log, while there is none.
@MainActor func revealLogs(in folder: URL) {
    switch Logs.reveal(in: folder, exists: FileManager.default.fileExists(atPath:)) {
    case .file(let file): NSWorkspace.shared.activateFileViewerSelecting([file])
    case .console:
        NSWorkspace.shared.openApplication(
            at: URL(fileURLWithPath: "/System/Applications/Utilities/Console.app"), configuration: .init())
    }
}

/// Settings → Developer: raw SwiftUI, every decision in `DeveloperSettingsModel`.
struct DeveloperSettingsView: View {
    let model: DeveloperSettingsModel

    var body: some View {
        Form {
            Toggle("Developer connection", isOn: Binding(get: { model.on }, set: model.setOn))
            Text("Lets `notcho dev --app` side-load plugins from this Mac. It turns off when notcho quits.")
                .foregroundStyle(.secondary).font(.caption)
            Section("Approved sessions") {
                if model.approved.isEmpty { Text("None").foregroundStyle(.secondary) }
                ForEach(model.approved, id: \.self) { session in
                    HStack {
                        Text(verbatim: "\(session.name) (\(session.plugin))")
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
            "Allow \(model.asking?.name ?? "") (\(model.asking?.plugin ?? "")) to load?",
            isPresented: Binding(get: { model.asking != nil }, set: { _ in })
        ) {
            if let session = model.asking {
                Button("Allow") { model.answer(session, approved: true) }
                Button("Deny", role: .cancel) { model.answer(session, approved: false) }
            }
        } message: {
            Text("`notcho dev --app` wants to side-load it into notcho. It gets the storage and permissions of its id.")
        }
    }
}
