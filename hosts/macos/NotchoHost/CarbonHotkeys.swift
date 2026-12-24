import Carbon.HIToolbox
import NotchoHostKit

// The global hotkey of ADR 0007: the raw Carbon calls only; `Hotkeys` decides. Covered by the
// manual QA checklist, not by tests.

/// `RegisterEventHotKey` on the application target, with one `kEventHotKeyPressed` handler for the
/// app's lifetime. No Accessibility permission is needed, in or out of the App Sandbox.
final class CarbonHotkeys: HotkeyRegistering {
    /// Called on each press.
    var pressed: @MainActor () -> Void = {}
    private var registered: EventHotKeyRef?

    init() {
        var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        // The handler lives as long as the app, as this adapter does: never removed.
        InstallEventHandler(
            GetApplicationEventTarget(),
            { _, _, context in
                guard let context else { return OSStatus(eventNotHandledErr) }
                let hotkeys = Unmanaged<CarbonHotkeys>.fromOpaque(context).takeUnretainedValue()
                // Carbon events are dispatched on the main thread.
                MainActor.assumeIsolated { hotkeys.pressed() }
                return noErr
            }, 1, &type, Unmanaged.passUnretained(self).toOpaque(), nil)
    }

    func systemShortcuts() -> [SystemShortcut] {
        var list: Unmanaged<CFArray>?
        guard CopySymbolicHotKeys(&list) == noErr, let entries = list?.takeRetainedValue() as? [[String: Any]] else { return [] }
        return entries.compactMap { entry in
            guard let code = entry[kHISymbolicHotKeyCode] as? Int, let modifiers = entry[kHISymbolicHotKeyModifiers] as? Int,
                let enabled = entry[kHISymbolicHotKeyEnabled] as? Bool
            else { return nil }
            return SystemShortcut(
                keyCode: UInt32(truncatingIfNeeded: code), modifiers: UInt32(truncatingIfNeeded: modifiers), enabled: enabled)
        }
    }

    func register(_ hotkey: Hotkey) -> Int32 {
        // 'NTCH': ours; one hotkey, so one id.
        let id = EventHotKeyID(signature: 0x4E54_4348, id: 1)
        return RegisterEventHotKey(hotkey.keyCode, hotkey.modifiers.rawValue, id, GetApplicationEventTarget(), 0, &registered)
    }

    func unregister() {
        guard let registered else { return }
        UnregisterEventHotKey(registered)
        self.registered = nil
    }
}
