//
//  DiscardDecision.swift
//  TablePro
//

import AppKit

// The answer to an action that would drop staged edits, in the order of NSDocument's close alert.
enum DiscardDecision: Equatable {
    case save
    case dontSave
    case cancel

    // The order of `makeAlert`: Save, Cancel, Don't Save; or Cancel, Don't Save when Save is blocked.
    static func choice(for response: NSApplication.ModalResponse, canSave: Bool) -> DiscardDecision {
        switch (response, canSave) {
        case (.alertFirstButtonReturn, true): return .save
        case (.alertThirdButtonReturn, true), (.alertSecondButtonReturn, false): return .dontSave
        default: return .cancel
        }
    }

    // With Save blocked Return picks nothing, since the only other answer discards.
    @MainActor
    static func makeAlert(_ prompt: DiscardPrompt) -> NSAlert {
        AlertHelper.makeAlert(AlertContent(title: prompt.title, message: prompt.message, kind: .unsaved(canSave: prompt.canSave)))
    }

    @MainActor
    static func ask(_ prompt: DiscardPrompt, window: NSWindow?) async -> DiscardDecision {
        let response = await AlertHelper.response(to: makeAlert(prompt), in: window)
        return choice(for: response, canSave: prompt.canSave)
    }
}

// What an answer to the prompt leaves the caller to do.
enum UnsavedChangesOutcome: Equatable {
    case saved
    case discard
    case keep

    var proceeds: Bool { self != .keep }
}

struct DiscardPrompt: Equatable {
    let subject: String
    let changeCount: Int
    var blockingIssue: String?
    // What goes ahead after Save or Don't Save, as "Sorting reloads the rows."
    var consequence: String?

    var canSave: Bool { blockingIssue == nil }

    var title: String {
        guard canSave else {
            return String(format: String(localized: "Can't Save Changes to %@"), subject)
        }
        return String(format: String(localized: "Save Changes to %@?"), subject)
    }

    var message: String {
        let unsaved = changeCount == 1
            ? String(localized: "1 change has not been saved.")
            : String.localizedStringWithFormat(String(localized: "%lld changes have not been saved."), Int64(changeCount))
        let lead = [consequence, unsaved].compactMap { $0 }.joined(separator: " ")
        guard let blockingIssue else { return lead }
        return "\(blockingIssue)\n\n\(lead) \(String(localized: "Don't Save discards them."))"
    }
}
