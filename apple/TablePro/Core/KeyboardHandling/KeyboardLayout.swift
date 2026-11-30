import AppKit
import Carbon.HIToolbox
import os

// Bindings store physical key codes, and what a key types follows the selected input source, so the tables are rebuilt when it changes.
enum KeyboardLayout {
    struct Snapshot: Sendable {
        let id: String
        private let characters: [UInt16: Character]
        private let keyCodes: [Character: UInt16]
        // Some layouts type another layout while Command is held (Dvorak - QWERTY ⌘ types QWERTY), and AppKit matches that one.
        private let commandCharacters: [UInt16: Character]
        private let commandKeyCodes: [Character: UInt16]

        init(source: TISInputSource?) {
            id = source.flatMap(KeyboardLayout.identifier(of:)) ?? ""
            let plain = source.flatMap { KeyboardLayout.tables(of: $0, modifiers: 0) } ?? (characters: [:], keyCodes: [:])
            let command = source.flatMap { KeyboardLayout.tables(of: $0, modifiers: UInt32((cmdKey >> 8) & 0xFF)) } ?? plain
            characters = plain.characters
            keyCodes = plain.keyCodes
            commandCharacters = command.characters
            commandKeyCodes = command.keyCodes
        }

        func character(for keyCode: UInt16, command: Bool = false) -> Character? {
            (command ? commandCharacters : characters)[keyCode] ?? KeyCode(rawValue: keyCode)?.usBaseCharacter
        }

        // A character the layout lacks takes its US key position.
        func keyCode(for character: Character, command: Bool = false) -> UInt16? {
            let lowered = Character(character.lowercased())
            return (command ? commandKeyCodes : keyCodes)[lowered] ?? KeyboardLayout.usFallback[lowered]
        }
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "KeyboardLayout")

    // Read from any thread, since Swift Testing resolves bindings from parallel tasks; a layout switch writes it on the main thread.
    private static let state = OSAllocatedUnfairLock(initialState: Snapshot(source: selectedInputSource()))

    static var current: Snapshot {
        state.withLock { $0 }
    }

    static var currentID: String {
        state.withLock { $0.id }
    }

    static func keyCode(for character: Character, command: Bool = false) -> UInt16? {
        current.keyCode(for: character, command: command)
    }

    // The layout key translation uses when no input method overrides it.
    static func selectedInputSource() -> TISInputSource? {
        TISCopyCurrentASCIICapableKeyboardLayoutInputSource()?.takeRetainedValue()
    }

    // False when the layout stays the same, as when an input method changes mode, so nothing needs a refresh.
    @discardableResult
    static func select(_ source: TISInputSource) -> Bool {
        guard (identifier(of: source) ?? "") != currentID else { return false }
        let next = Snapshot(source: source)
        let changed = state.withLock { snapshot in
            guard snapshot.id != next.id else { return false }
            snapshot = next
            return true
        }
        if changed {
            logger.info("Keyboard layout is now \(next.id, privacy: .public)")
        }
        return changed
    }

    private static let usFallback: [Character: UInt16] = {
        var result: [Character: UInt16] = [:]
        for raw in UInt16(0)...127 {
            guard let character = KeyCode(rawValue: raw)?.usBaseCharacter else { continue }
            if result[character] == nil { result[character] = raw }
        }
        return result
    }()

    private static func identifier(of source: TISInputSource) -> String? {
        guard let property = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return nil }
        return Unmanaged<CFString>.fromOpaque(property).takeUnretainedValue() as String
    }

    private static func tables(
        of source: TISInputSource,
        modifiers: UInt32
    ) -> (characters: [UInt16: Character], keyCodes: [Character: UInt16])? {
        guard let property = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) else { return nil }
        let data = Unmanaged<CFData>.fromOpaque(property).takeUnretainedValue()
        // The layout pointer points into the data, so the data has to outlive the loop.
        defer { withExtendedLifetime(data) {} }
        guard let bytes = CFDataGetBytePtr(data) else { return nil }
        let layout = UnsafeRawPointer(bytes).assumingMemoryBound(to: UCKeyboardLayout.self)
        let keyboardType = UInt32(LMGetKbdType())
        var characters: [UInt16: Character] = [:]
        var keyCodes: [Character: UInt16] = [:]
        for keyCode in UInt16(0)...127 {
            var deadKeyState: UInt32 = 0
            var length = 0
            var units = [UniChar](repeating: 0, count: 4)
            let status = UCKeyTranslate(
                layout,
                keyCode,
                UInt16(kUCKeyActionDisplay),
                modifiers,
                keyboardType,
                OptionBits(kUCKeyTranslateNoDeadKeysMask),
                &deadKeyState,
                units.count,
                &length,
                &units
            )
            guard status == noErr, length == 1,
                  let character = String(utf16CodeUnits: units, count: length).first,
                  !character.isWhitespace,
                  !character.isNewline
            else { continue }
            characters[keyCode] = character
            if keyCodes[character] == nil { keyCodes[character] = keyCode }
        }
        return (characters, keyCodes)
    }
}
