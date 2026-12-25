//
//  AlertKind.swift
//  TablePro
//

import AppKit

internal struct AlertChoice: Equatable, Sendable {
    internal let title: String
    internal var isDefault = false
    internal var isDestructive = false
    // NSAlert's Command-D for a Don't Save or Discard Changes that is not the first button.
    internal var takesCommandD = false

    internal init(_ title: String, isDefault: Bool = false, isDestructive: Bool = false, takesCommandD: Bool = false) {
        self.title = title
        self.isDefault = isDefault
        self.isDestructive = isDestructive
        self.takesCommandD = takesCommandD
    }
}

// The shapes an alert takes (HIG Alerts > Buttons). The kind decides which button takes Return, which takes Escape and
// which is red, so no caller sets a key equivalent. A failure is the fifth kind, built by `ErrorAlert`.
internal enum AlertKind: Equatable, Sendable {
    // A command the person chose keeps Return and stays plain: the Empty Trash rule. `cancel` words the way out where
    // "Cancel" could be read as the command itself.
    case command(String, cancel: String? = nil)
    // A loss the person did not choose and cannot save their way out of: red, and Return does nothing.
    case loss(String, keep: String? = nil)
    // Edits an action would drop, in NSDocument's order: Save, Cancel, Don't Save on Command-D.
    case unsaved(canSave: Bool)
    // Outcomes to pick from: the kept ones, Cancel, then the one that loses something, as NSDocument orders them.
    case choice([AlertChoice], cancel: String? = nil)
    // A request someone else made: Return approves nothing and the refusal takes Escape.
    case approval(allow: String, decline: String, allowIsDestructive: Bool = false)
    // Only acknowledged, never decided: one button, OK unless it does something the person should read first.
    case acknowledge(String? = nil)

    internal enum Role: Equatable {
        case answer(Int)
        case cancel
    }

    internal struct Button: Equatable {
        let title: String
        let role: Role
        let keyEquivalent: String
        let modifiers: NSEvent.ModifierFlags
        let isDestructive: Bool
    }

    private static let returnKey = "\r"
    private static let escapeKey = "\u{1B}"

    internal var buttons: [Button] {
        switch self {
        case let .command(verb, cancel):
            return [Self.answer(0, verb, key: Self.returnKey), Self.wayOut(cancel)]
        case let .loss(verb, keep):
            return [Self.answer(0, verb, destructive: true), Self.wayOut(keep)]
        case .unsaved(let canSave):
            let dontSave = Button(
                title: String(localized: "Don't Save"),
                role: .answer(1),
                keyEquivalent: "d",
                modifiers: .command,
                isDestructive: true
            )
            guard canSave else { return [Self.wayOut(), dontSave] }
            return [Self.answer(0, String(localized: "Save"), key: Self.returnKey), Self.wayOut(), dontSave]
        case let .choice(choices, cancel):
            let indexed = Array(choices.enumerated())
            let kept = indexed.filter { !$0.element.isDestructive }.map { index, choice in
                Self.answer(index, choice.title, key: choice.isDefault ? Self.returnKey : "")
            }
            let lost = indexed.filter { $0.element.isDestructive }.map { index, choice in
                choice.takesCommandD
                    ? Button(title: choice.title, role: .answer(index), keyEquivalent: "d", modifiers: .command, isDestructive: true)
                    : Self.answer(index, choice.title, destructive: true)
            }
            return kept + [Self.wayOut(cancel)] + lost
        case let .approval(allow, decline, allowIsDestructive):
            return [Self.answer(0, allow, destructive: allowIsDestructive), Self.wayOut(decline)]
        case .acknowledge(let title):
            let ok = title ?? String(localized: "OK")
            return [Button(title: ok, role: .cancel, keyEquivalent: Self.returnKey, modifiers: [], isDestructive: false)]
        }
    }

    private static func wayOut(_ title: String? = nil) -> Button {
        Button(
            title: title ?? String(localized: "Cancel"),
            role: .cancel,
            keyEquivalent: escapeKey,
            modifiers: [],
            isDestructive: false
        )
    }

    private static func answer(_ index: Int, _ title: String, key: String = "", destructive: Bool = false) -> Button {
        Button(title: title, role: .answer(index), keyEquivalent: destructive ? "" : key, modifiers: [], isDestructive: destructive)
    }

    // Anything but a listed button (a withdrawn prompt, a closed sheet) reads as Cancel.
    internal func role(for response: NSApplication.ModalResponse) -> Role {
        let index = response.rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
        guard buttons.indices.contains(index) else { return .cancel }
        return buttons[index].role
    }
}

internal struct AlertContent {
    internal var title: String
    internal var message: String = ""
    internal var kind: AlertKind
    internal var accessory: NSView?
    // NSAlert's own checkbox for "don't ask again" (NSAlert.h, showsSuppressionButton).
    internal var suppression: String?
    internal var style: NSAlert.Style = .warning
}

internal struct AlertResult: Equatable {
    internal let role: AlertKind.Role
    internal let suppressed: Bool
    internal let withdrawn: Bool

    internal var answer: Int? {
        guard case .answer(let index) = role else { return nil }
        return index
    }
}
