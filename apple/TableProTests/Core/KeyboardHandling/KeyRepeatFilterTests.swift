import AppKit
@testable import TablePro
import Testing

@MainActor
struct KeyRepeatFilterTests {
    private func press(_ key: BoundKey, isARepeat: Bool) throws -> NSEvent {
        try #require(NSEvent.keyEvent(
            with: .keyDown,
            location: .zero,
            modifierFlags: key.modifierFlags,
            timestamp: 0,
            windowNumber: 0,
            context: nil,
            characters: "",
            charactersIgnoringModifiers: "",
            isARepeat: isARepeat,
            keyCode: key.keyCode
        ))
    }

    @Test("A held key runs a session command once", arguments: [
        ShortcutAction.refresh, .disconnect, .closeConnection,
    ])
    func heldKeyRunsOnce(action: ShortcutAction) throws {
        let keyboard = KeyboardSettings.default
        let key = try #require(keyboard.shortcut(for: action))
        #expect(try !KeyRepeatFilter.suppresses(press(key, isARepeat: false), keyboard: keyboard))
        #expect(try KeyRepeatFilter.suppresses(press(key, isARepeat: true), keyboard: keyboard))
    }

    @Test("The filter follows a rebound Close Connection and lets its old key repeat")
    func followsARebinding() throws {
        let old = try #require(KeyboardSettings.default.shortcut(for: .closeConnection))
        let new = BoundKey.character("k", command: true, option: true, control: true)
        var keyboard = KeyboardSettings()
        keyboard.setShortcut(new, for: .closeConnection)
        #expect(try KeyRepeatFilter.suppresses(press(new, isARepeat: true), keyboard: keyboard))
        #expect(try !KeyRepeatFilter.suppresses(press(old, isARepeat: true), keyboard: keyboard))
    }

    // AppKit matches a menu equivalent by character, and keypad Enter types a different one from Return.
    @Test("Keypad Enter and Return reach the menu as different keys")
    func keypadEnterIsNotReturn() {
        #expect(BoundKey.special(.enter, command: true).menuKeyEquivalent == "\u{3}")
        #expect(BoundKey.special(.return, command: true).menuKeyEquivalent == "\r")
    }

    @Test("Other commands keep repeating while held")
    func otherCommandsRepeat() throws {
        let keyboard = KeyboardSettings.default
        let key = try #require(keyboard.shortcut(for: .showNextTab))
        #expect(try !KeyRepeatFilter.suppresses(press(key, isARepeat: true), keyboard: keyboard))
    }
}
