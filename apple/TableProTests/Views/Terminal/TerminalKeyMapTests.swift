import AppKit
import Carbon.HIToolbox
@testable import TablePro
import TableProFFI
import Testing

struct TerminalKeyMapTests {
    // The GhosttyKey values of libghostty-vt 1.1.0's key/event.h.
    private static let keyA: UInt32 = 20
    private static let quote: UInt32 = 48

    @Test("Every Mac key code libghostty-vt names is mapped, Lang1 and Lang2 aside")
    func coversTheMacColumn() {
        #expect(terminalKeyCodes.count == 117)
    }

    @Test("0x27 is Quote, the key the removed terminal sent as Tab")
    func quoteIsQuote() {
        #expect(terminalKeyCodes[UInt16(kVK_ANSI_Quote)] == Self.quote)
        #expect(terminalKeyCodes[0x27] == Self.quote)
    }

    @Test("A is the physical key, whatever the layout types")
    func physicalKeys() {
        #expect(terminalKeyCodes[UInt16(kVK_ANSI_A)] == Self.keyA)
        #expect(terminalKeyCodes[UInt16(kVK_Tab)] != nil)
        #expect(terminalKeyCodes[UInt16(kVK_Return)] != nil)
        #expect(terminalKeyCodes[UInt16(kVK_Shift)] != nil)
    }
}

struct TerminalKeyRoutingTests {
    @Test("An enabled menu item wins a chord; any other Control or Command chord goes to the program")
    func chords() {
        #expect(TerminalKeyRouting.keyEquivalentRoute(modifiers: [.command], menuClaims: true) == .menu)
        #expect(TerminalKeyRouting.keyEquivalentRoute(modifiers: [.command], menuClaims: false) == .terminal)
        #expect(TerminalKeyRouting.keyEquivalentRoute(modifiers: [.control], menuClaims: false) == .terminal)
        #expect(TerminalKeyRouting.keyEquivalentRoute(modifiers: [.control], menuClaims: true) == .menu)
        #expect(TerminalKeyRouting.keyEquivalentRoute(modifiers: [.option], menuClaims: false) == nil)
        #expect(TerminalKeyRouting.keyEquivalentRoute(modifiers: [], menuClaims: false) == nil)
    }

    @Test("Modifier bits follow tablepro_terminal::Mods, right-hand keys included")
    func modifierBits() {
        #expect(TerminalKeyRouting.mods([.shift]) == 1)
        #expect(TerminalKeyRouting.mods([.control]) == 2)
        #expect(TerminalKeyRouting.mods([.option]) == 4)
        #expect(TerminalKeyRouting.mods([.command]) == 8)
        #expect(TerminalKeyRouting.mods([.capsLock]) == 16)
        let rightOption = NSEvent.ModifierFlags(rawValue: NSEvent.ModifierFlags.option.rawValue | UInt(NX_DEVICERALTKEYMASK))
        #expect(TerminalKeyRouting.mods(rightOption) == 4 | 256)
    }

    @Test("A modifier key reads as pressed while its own device bit is set")
    func modifierKeys() {
        let leftShift = NSEvent.ModifierFlags(rawValue: NSEvent.ModifierFlags.shift.rawValue | UInt(NX_DEVICELSHIFTKEYMASK))
        #expect(TerminalKeyRouting.modifierAction(keyCode: UInt16(kVK_Shift), flags: leftShift) == .press)
        #expect(TerminalKeyRouting.modifierAction(keyCode: UInt16(kVK_RightShift), flags: leftShift) == .release)
        #expect(TerminalKeyRouting.modifierAction(keyCode: UInt16(kVK_Shift), flags: []) == .release)
        #expect(TerminalKeyRouting.modifierAction(keyCode: UInt16(kVK_ANSI_A), flags: []) == nil)
    }

    @Test("A control character typed while composing stays with the input method")
    func composingControls() {
        #expect(TerminalKeyRouting.suppressesComposingControl("\r", composing: true))
        #expect(!TerminalKeyRouting.suppressesComposingControl("\r", composing: false))
        #expect(!TerminalKeyRouting.suppressesComposingControl("a", composing: true))
    }

    @Test("A Command chord the main menu holds is found once its item validates")
    @MainActor
    func menuLookup() throws {
        let menu = NSMenu()
        let item = NSMenuItem(title: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        item.target = ValidatingTarget.shared
        menu.addItem(item)
        let copy = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.command], timestamp: 0, windowNumber: 0, context: nil,
            characters: "c", charactersIgnoringModifiers: "c", isARepeat: false, keyCode: UInt16(kVK_ANSI_C)
        ))
        let other = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.control], timestamp: 0, windowNumber: 0, context: nil,
            characters: "\u{3}", charactersIgnoringModifiers: "c", isARepeat: false, keyCode: UInt16(kVK_ANSI_C)
        ))
        #expect(TerminalKeyRouting.enabledMenuItem(for: copy, in: menu) === item)
        #expect(TerminalKeyRouting.enabledMenuItem(for: other, in: menu) == nil)
    }

    @Test("A shifted punctuation chord matches the unshifted key the menu stores")
    @MainActor
    func shiftedPunctuation() throws {
        let menu = NSMenu()
        let item = NSMenuItem(title: "Show Next Tab", action: #selector(NSText.copy(_:)), keyEquivalent: "]")
        item.keyEquivalentModifierMask = [.command, .shift]
        item.target = ValidatingTarget.shared
        menu.addItem(item)
        let next = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.command, .shift], timestamp: 0, windowNumber: 0, context: nil,
            characters: "}", charactersIgnoringModifiers: "}", isARepeat: false, keyCode: UInt16(kVK_ANSI_RightBracket)
        ))
        #expect(TerminalKeyRouting.enabledMenuItem(for: next, in: menu) === item)
    }
}

@MainActor
private final class ValidatingTarget: NSObject, NSMenuItemValidation {
    static let shared = ValidatingTarget()

    @objc func copy(_ sender: Any?) {}

    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        true
    }
}
