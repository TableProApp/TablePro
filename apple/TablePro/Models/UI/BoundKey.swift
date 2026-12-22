import AppKit
import SwiftUI

// Stored as the physical key code, so matching ignores the layout and "[" and "{" are one key.
struct BoundKey: Codable, Equatable, Hashable {
    let keyCode: UInt16
    let command: Bool
    let shift: Bool
    let option: Bool
    let control: Bool

    init(keyCode: UInt16, command: Bool = false, shift: Bool = false, option: Bool = false, control: Bool = false) {
        self.keyCode = keyCode
        self.command = command
        self.shift = shift
        self.option = option
        self.control = control
    }

    // Requires Command or Control, or a bare key the grid can read (Escape, Delete, Forward Delete, Space, F-keys).
    init?(from event: NSEvent) {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let hasCommand = flags.contains(.command)
        let hasControl = flags.contains(.control)
        guard hasCommand || hasControl || Self.isBareRecordable(event.keyCode) else {
            return nil
        }
        self.keyCode = event.keyCode
        self.command = hasCommand
        self.shift = flags.contains(.shift)
        self.option = flags.contains(.option)
        self.control = hasControl
    }

    // The raw chord with no gate; ShortcutAction.accepts(_:) decides whether it can be bound.
    init(capturing event: NSEvent) {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        self.init(
            keyCode: event.keyCode,
            command: flags.contains(.command),
            shift: flags.contains(.shift),
            option: flags.contains(.option),
            control: flags.contains(.control)
        )
    }

    // A character the layout lacks takes its US key position; only one with no US key either yields .cleared.
    static func character(
        _ character: Character,
        command: Bool = false,
        shift: Bool = false,
        option: Bool = false,
        control: Bool = false,
        on layout: KeyboardLayout.Snapshot = KeyboardLayout.current
    ) -> BoundKey {
        guard let keyCode = layout.keyCode(for: character, command: command) else {
            assertionFailure("No key code for '\(character)' on the active keyboard layout")
            return .cleared
        }
        return BoundKey(keyCode: keyCode, command: command, shift: shift, option: option, control: control)
    }

    static func special(
        _ key: KeyCode,
        command: Bool = false,
        shift: Bool = false,
        option: Bool = false,
        control: Bool = false
    ) -> BoundKey {
        BoundKey(keyCode: key.rawValue, command: command, shift: shift, option: option, control: control)
    }

    init?(legacyKey: String, isSpecialKey: Bool, command: Bool, shift: Bool, option: Bool, control: Bool) {
        if legacyKey.isEmpty, !command, !shift, !option, !control {
            self = .cleared
            return
        }
        let resolvedKeyCode: UInt16?
        if isSpecialKey {
            resolvedKeyCode = Self.specialKeyByLegacyName[legacyKey]?.rawValue
        } else if legacyKey.count == 1, let character = legacyKey.first {
            resolvedKeyCode = KeyboardLayout.keyCode(for: character, command: command)
        } else {
            resolvedKeyCode = nil
        }
        guard let keyCode = resolvedKeyCode else { return nil }
        self.init(keyCode: keyCode, command: command, shift: shift, option: option, control: control)
    }

    func matches(_ event: NSEvent) -> Bool {
        guard !isCleared else { return false }
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        return event.keyCode == keyCode
            && flags.contains(.command) == command
            && flags.contains(.shift) == shift
            && flags.contains(.option) == option
            && flags.contains(.control) == control
    }

    var hasModifier: Bool {
        command || shift || option || control
    }

    // F-keys reach the menu as bare key equivalents and never collide with typing.
    var isFunctionKey: Bool {
        KeyCode(rawValue: keyCode)?.functionKeyIndex != nil
    }

    var isBareRecordable: Bool {
        Self.isBareRecordable(keyCode)
    }

    var swiftUIKeyEquivalent: KeyEquivalent? {
        swiftUIKeyEquivalent(on: KeyboardLayout.current)
    }

    func swiftUIKeyEquivalent(on layout: KeyboardLayout.Snapshot) -> KeyEquivalent? {
        if let special = Self.specialKeyEquivalent(for: keyCode) {
            return special
        }
        if let scalar = Self.functionKeyScalar(for: keyCode) {
            return KeyEquivalent(Character(scalar))
        }
        guard let character = layout.character(for: keyCode, command: command) else { return nil }
        return KeyEquivalent(character)
    }

    var menuKeyEquivalent: String? {
        menuKeyEquivalent(on: KeyboardLayout.current)
    }

    // Always the unshifted character: AppKit infers Shift from an uppercase equivalent, and Shift belongs in modifierFlags.
    func menuKeyEquivalent(on layout: KeyboardLayout.Snapshot) -> String? {
        swiftUIKeyEquivalent(on: layout).map { String($0.character) }
    }

    var eventModifiers: EventModifiers {
        var modifiers: EventModifiers = []
        if command { modifiers.insert(.command) }
        if shift { modifiers.insert(.shift) }
        if option { modifiers.insert(.option) }
        if control { modifiers.insert(.control) }
        return modifiers
    }

    var modifierFlags: NSEvent.ModifierFlags {
        var flags: NSEvent.ModifierFlags = []
        if command { flags.insert(.command) }
        if shift { flags.insert(.shift) }
        if option { flags.insert(.option) }
        if control { flags.insert(.control) }
        return flags
    }

    var displayString: String {
        displayString(on: KeyboardLayout.current)
    }

    func displayString(on layout: KeyboardLayout.Snapshot) -> String {
        guard !isCleared else { return "" }
        var parts: [String] = []
        if control { parts.append("⌃") }
        if option { parts.append("⌥") }
        if shift { parts.append("⇧") }
        if command { parts.append("⌘") }
        parts.append(displayKey(on: layout))
        return parts.joined()
    }

    private func displayKey(on layout: KeyboardLayout.Snapshot) -> String {
        if let glyph = Self.specialKeyGlyph(for: keyCode) {
            return glyph
        }
        if let index = KeyCode(rawValue: keyCode)?.functionKeyIndex {
            return "F\(index)"
        }
        if let character = layout.character(for: keyCode, command: command) {
            return String(character).uppercased()
        }
        return "?"
    }

    static let cleared = BoundKey(keyCode: 0xFFFF)

    var isCleared: Bool {
        keyCode == 0xFFFF
    }

    private static let bareRecordableKeyCodes: Set<UInt16> = [
        KeyCode.escape.rawValue,
        KeyCode.delete.rawValue,
        KeyCode.forwardDelete.rawValue,
        KeyCode.space.rawValue
    ]

    private static func isBareRecordable(_ keyCode: UInt16) -> Bool {
        bareRecordableKeyCodes.contains(keyCode) || KeyCode(rawValue: keyCode)?.functionKeyIndex != nil
    }

    private static func functionKeyScalar(for keyCode: UInt16) -> Unicode.Scalar? {
        guard let index = KeyCode(rawValue: keyCode)?.functionKeyIndex else { return nil }
        return Unicode.Scalar(0xF704 + index - 1)
    }

    private static let specialKeyByLegacyName: [String: KeyCode] = [
        "delete": .delete,
        "forwardDelete": .forwardDelete,
        "escape": .escape,
        "return": .return,
        "tab": .tab,
        "space": .space,
        "upArrow": .upArrow,
        "downArrow": .downArrow,
        "leftArrow": .leftArrow,
        "rightArrow": .rightArrow,
        "home": .home,
        "end": .end,
        "pageUp": .pageUp,
        "pageDown": .pageDown
    ]

    private static func specialKeyEquivalent(for keyCode: UInt16) -> KeyEquivalent? {
        switch KeyCode(rawValue: keyCode) {
        case .delete: return .delete
        case .forwardDelete: return .deleteForward
        case .escape: return .escape
        case .return: return .return
        // AppKit never matches keypad Enter to a Return equivalent, nor Return to this one.
        case .enter: return KeyEquivalent("\u{3}")
        case .tab: return .tab
        case .space: return .space
        case .upArrow: return .upArrow
        case .downArrow: return .downArrow
        case .leftArrow: return .leftArrow
        case .rightArrow: return .rightArrow
        case .home: return .home
        case .end: return .end
        case .pageUp: return .pageUp
        case .pageDown: return .pageDown
        default: return nil
        }
    }

    private static func specialKeyGlyph(for keyCode: UInt16) -> String? {
        switch KeyCode(rawValue: keyCode) {
        case .delete: return "⌫"
        case .forwardDelete: return "⌦"
        case .escape: return "⎋"
        case .return: return "↩"
        case .enter: return "⌅"
        case .tab: return "⇥"
        case .space: return "␣"
        case .upArrow: return "↑"
        case .downArrow: return "↓"
        case .leftArrow: return "←"
        case .rightArrow: return "→"
        case .home: return "↖"
        case .end: return "↘"
        case .pageUp: return "⇞"
        case .pageDown: return "⇟"
        default: return nil
        }
    }
}

extension BoundKey {
    // A default names the character it types, not a key code, so each layout resolves it again.
    struct Spec: Sendable {
        private enum Key: Sendable {
            case character(Character)
            case special(KeyCode)
        }

        private let key: Key
        private let command: Bool
        private let shift: Bool
        private let option: Bool
        private let control: Bool

        static func character(
            _ character: Character,
            command: Bool = false,
            shift: Bool = false,
            option: Bool = false,
            control: Bool = false
        ) -> Spec {
            Spec(key: .character(character), command: command, shift: shift, option: option, control: control)
        }

        static func special(
            _ key: KeyCode,
            command: Bool = false,
            shift: Bool = false,
            option: Bool = false,
            control: Bool = false
        ) -> Spec {
            Spec(key: .special(key), command: command, shift: shift, option: option, control: control)
        }

        func resolved(on layout: KeyboardLayout.Snapshot) -> BoundKey {
            switch key {
            case .character(let character):
                return BoundKey.character(
                    character,
                    command: command,
                    shift: shift,
                    option: option,
                    control: control,
                    on: layout
                )
            case .special(let special):
                return BoundKey.special(special, command: command, shift: shift, option: option, control: control)
            }
        }
    }
}
