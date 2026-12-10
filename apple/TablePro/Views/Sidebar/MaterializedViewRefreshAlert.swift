//
//  MaterializedViewRefreshAlert.swift
//  TablePro
//

import AppKit

// A refresh the person chose loses nothing, so the verb keeps Return.
@MainActor
internal enum MaterializedViewRefreshAlert {
    // Completion gets nil when cancelled, otherwise whether to refresh concurrently.
    internal static func present(
        prompt: MaterializedViewRefreshPrompt,
        window: NSWindow?,
        completion: @escaping @MainActor (Bool?) -> Void
    ) {
        let alert = AlertHelper.makeAlert(AlertContent(
            title: prompt.messageText,
            message: prompt.informativeText,
            kind: .command(prompt.confirmButtonTitle),
            style: .informational
        ))
        let checkbox = prompt.showsConcurrentOption ? concurrentCheckbox(prompt: prompt) : nil
        if let checkbox {
            alert.accessoryView = AlertHelper.optionsAccessory(
                [(checkbox, prompt.isConcurrentOptionEnabled ? nil : prompt.concurrentOptionDescription)],
                for: alert
            )
        }

        AlertHelper.present(alert, in: window) { response in
            guard response == .alertFirstButtonReturn else {
                completion(nil)
                return
            }
            completion(prompt.refreshesConcurrently(checkboxIsOn: checkbox?.state == .on))
        }
    }

    private static func concurrentCheckbox(prompt: MaterializedViewRefreshPrompt) -> NSButton {
        let button = NSButton(checkboxWithTitle: prompt.concurrentOptionTitle, target: nil, action: nil)
        button.state = .off
        button.isEnabled = prompt.isConcurrentOptionEnabled
        button.setAccessibilityIdentifier("refresh-materialized-view-concurrently")
        if !prompt.isConcurrentOptionEnabled {
            button.setAccessibilityHelp(prompt.concurrentOptionDescription)
        }
        return button
    }
}
