//
//  KeyRepeatFilter.swift
//  TablePro
//

import AppKit

// AppKit sends a held menu key equivalent again on every auto-repeat. These act once per press: closing a connection
// selects the next one, so a held Close Connection would close them all.
@MainActor
final class KeyRepeatFilter {
    static let shared = KeyRepeatFilter()

    private static let nonRepeatingActions: [ShortcutAction] = [.refresh, .disconnect, .closeConnection]

    private var monitor: Any?

    private init() {}

    static func suppresses(_ event: NSEvent, keyboard: KeyboardSettings) -> Bool {
        guard event.isARepeat else { return false }
        return nonRepeatingActions.contains { keyboard.shortcut(for: $0)?.matches(event) == true }
    }

    func install() {
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { nsEvent in
            nonisolated(unsafe) let event = nsEvent
            let suppress = MainActor.assumeIsolated {
                Self.suppresses(event, keyboard: AppSettingsManager.shared.keyboard)
            }
            return suppress ? nil : nsEvent
        }
    }
}
