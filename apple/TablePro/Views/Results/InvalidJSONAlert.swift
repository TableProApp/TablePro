//
//  InvalidJSONAlert.swift
//  TablePro
//

import AppKit

// The one question for JSON that does not parse, asked by the popover's Done and the window's Save and close. Discard
// Changes is offered only when the editor is closing, where it is the loss the person did not choose.
enum InvalidJSONAlert {
    enum Answer: Equatable {
        case keepAsText
        case discard
        case cancel
    }

    static func content(closing: Bool) -> AlertContent {
        var choices = [AlertChoice(String(localized: "Keep as Text"), isDefault: true)]
        if closing {
            choices.append(AlertChoice(String(localized: "Discard Changes"), isDestructive: true))
        }
        return AlertContent(
            title: String(localized: "Keep Text That Isn't Valid JSON?"),
            message: String(localized: "The database can refuse it when you save."),
            kind: .choice(choices)
        )
    }

    static func answer(to result: AlertResult) -> Answer {
        switch result.answer {
        case 0: return .keepAsText
        case 1: return .discard
        default: return .cancel
        }
    }
}
