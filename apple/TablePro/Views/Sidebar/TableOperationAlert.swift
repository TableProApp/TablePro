//
//  TableOperationAlert.swift
//  TablePro
//

import AppKit

// A drop or Delete All Rows the person chose from the sidebar: the verb keeps Return (HIG Alerts, the Empty Trash rule),
// and only the options this engine can use are offered.
@MainActor
internal enum TableOperationAlert {
    internal static func present(
        prompt: TableOperationPrompt,
        window: NSWindow?,
        completion: @escaping @MainActor (TableOperationOptions?) -> Void
    ) {
        let alert = AlertHelper.makeAlert(AlertContent(
            title: prompt.messageText,
            message: prompt.informativeText,
            kind: .command(prompt.confirmButtonTitle)
        ))
        let ignoreForeignKeys = checkbox(prompt.ignoreForeignKeysTitle)
        let cascade = checkbox(prompt.cascadeTitle)
        var options: [(checkbox: NSButton, detail: String?)] = []
        if prompt.isIgnoreForeignKeysEnabled {
            options.append((ignoreForeignKeys, nil))
        }
        if prompt.isCascadeEnabled {
            options.append((cascade, prompt.cascadeDescription))
        }
        if !options.isEmpty {
            alert.accessoryView = AlertHelper.optionsAccessory(options, for: alert)
        }

        AlertHelper.present(alert, in: window) { response in
            guard response == .alertFirstButtonReturn else {
                completion(nil)
                return
            }
            completion(
                prompt.options(
                    ignoreForeignKeys: ignoreForeignKeys.state == .on,
                    cascade: cascade.state == .on
                )
            )
        }
    }

    private static func checkbox(_ title: String) -> NSButton {
        let button = NSButton(checkboxWithTitle: title, target: nil, action: nil)
        button.state = .off
        return button
    }
}
