//
//  UserTypeDropAlert.swift
//  TablePro
//

import AppKit

struct UserTypeDropPrompt: Equatable {
    let qualifiedName: String
    let offersCascade: Bool

    var messageText: String {
        String(format: String(localized: "Drop the Type “%@”?"), qualifiedName)
    }

    var informativeText: String {
        let failure = offersCascade
            ? String(localized: "Without Cascade, the drop fails while a column, function or other type still uses it.")
            : String(localized: "The drop fails while a column or other object still uses it.")
        return String(localized: "Nothing is dropped until you save your changes.") + " " + failure
    }

    var cascadeTitle: String { String(localized: "Cascade") }

    var cascadeDescription: String {
        String(localized: "Also drop the columns, functions and other objects that use this type")
    }
}

// The type drop's one confirmation. It asks the Cascade question the gate cannot, so the Save that
// runs the staged drop tells the gate it was confirmed rather than asking twice.
@MainActor
enum UserTypeDropAlert {
    // Completion gets nil when cancelled, otherwise whether to cascade.
    static func present(
        prompt: UserTypeDropPrompt,
        window: NSWindow?,
        completion: @escaping @MainActor (Bool?) -> Void
    ) {
        let alert = AlertHelper.makeAlert(AlertContent(
            title: prompt.messageText,
            message: prompt.informativeText,
            kind: .command(String(localized: "Drop"))
        ))
        let cascade = prompt.offersCascade ? cascadeCheckbox(prompt) : nil
        if let cascade {
            alert.accessoryView = AlertHelper.optionsAccessory([(cascade, prompt.cascadeDescription)], for: alert)
        }

        AlertHelper.present(alert, in: window) { response in
            guard response == .alertFirstButtonReturn else {
                completion(nil)
                return
            }
            completion(cascade?.state == .on)
        }
    }

    private static func cascadeCheckbox(_ prompt: UserTypeDropPrompt) -> NSButton {
        let button = NSButton(checkboxWithTitle: prompt.cascadeTitle, target: nil, action: nil)
        button.state = .off
        button.setAccessibilityIdentifier("drop-type-cascade")
        return button
    }
}
