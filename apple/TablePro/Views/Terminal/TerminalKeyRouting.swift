import AppKit
import Carbon.HIToolbox
import TableProFFI

// Which chords the app keeps and which the program gets, and the modifier bits TerminalKeyEvent carries.
enum TerminalKeyRouting {
    enum Route: Equatable {
        case menu
        case terminal
    }

    // Nil for a chord with neither Command nor Control, which takes the ordinary key path. An enabled menu item wins,
    // so Copy, Paste, Select All, Find, Close Tab and Clear to Start stay the app's; any other chord goes to the program.
    static func keyEquivalentRoute(modifiers: NSEvent.ModifierFlags, menuClaims: Bool) -> Route? {
        guard !modifiers.intersection([.command, .control]).isEmpty else { return nil }
        return menuClaims ? .menu : .terminal
    }

    // tablepro_terminal::Mods: Shift, Ctrl, Alt, Super, Caps Lock, Num Lock, then the right-hand Shift, Ctrl, Alt, Super.
    static func mods(_ flags: NSEvent.ModifierFlags) -> UInt16 {
        var mods: UInt16 = 0
        let device = flags.rawValue
        if flags.contains(.shift) {
            mods |= 1
            if device & UInt(NX_DEVICERSHIFTKEYMASK) != 0 { mods |= 64 }
        }
        if flags.contains(.control) {
            mods |= 2
            if device & UInt(NX_DEVICERCTLKEYMASK) != 0 { mods |= 128 }
        }
        if flags.contains(.option) {
            mods |= 4
            if device & UInt(NX_DEVICERALTKEYMASK) != 0 { mods |= 256 }
        }
        if flags.contains(.command) {
            mods |= 8
            if device & UInt(NX_DEVICERCMDKEYMASK) != 0 { mods |= 512 }
        }
        // AppKit's numericPad names where a key sits, arrows included, not Num Lock, so bit 32 stays clear.
        if flags.contains(.capsLock) { mods |= 16 }
        return mods
    }

    // A modifier key's own press or release, read from whether its device bit is now set.
    static func modifierAction(keyCode: UInt16, flags: NSEvent.ModifierFlags) -> TerminalKeyAction? {
        let device = flags.rawValue
        let bit: UInt32
        switch Int(keyCode) {
        case kVK_Shift: bit = UInt32(NX_DEVICELSHIFTKEYMASK)
        case kVK_RightShift: bit = UInt32(NX_DEVICERSHIFTKEYMASK)
        case kVK_Control: bit = UInt32(NX_DEVICELCTLKEYMASK)
        case kVK_RightControl: bit = UInt32(NX_DEVICERCTLKEYMASK)
        case kVK_Option: bit = UInt32(NX_DEVICELALTKEYMASK)
        case kVK_RightOption: bit = UInt32(NX_DEVICERALTKEYMASK)
        case kVK_Command: bit = UInt32(NX_DEVICELCMDKEYMASK)
        case kVK_RightCommand: bit = UInt32(NX_DEVICERCMDKEYMASK)
        case kVK_CapsLock: return flags.contains(.capsLock) ? .press : .release
        default: return nil
        }
        return device & UInt(bit) != 0 ? .press : .release
    }

    // A control character typed while an input method composes belongs to it, never to the program.
    static func suppressesComposingControl(_ text: String?, composing: Bool) -> Bool {
        guard composing, let text, text.unicodeScalars.count == 1, let scalar = text.unicodeScalars.first else { return false }
        return scalar.value < 0x20
    }

    // Arrows an input method commits on still move the cursor after the commit.
    static func replaysAfterCommit(keyCode: UInt16, flags: NSEvent.ModifierFlags) -> Bool {
        switch Int(keyCode) {
        case kVK_DownArrow, kVK_RightArrow, kVK_UpArrow: true
        case kVK_LeftArrow: !flags.isDisjoint(with: [.shift, .control, .option, .command])
        default: false
        }
    }

    // The enabled main-menu item this chord would run. Only the matching items' own menus validate, so no other menu
    // rebuilds its items for a chord it does not hold, and a disabled match leaves the search to the next one.
    @MainActor
    static func enabledMenuItem(for event: NSEvent, in menu: NSMenu?) -> NSMenuItem? {
        guard let menu else { return nil }
        var validated: Set<ObjectIdentifier> = []
        for item in matchingItems(for: event, in: menu) {
            if let owner = item.menu, validated.insert(ObjectIdentifier(owner)).inserted {
                owner.update()
            }
            if item.isEnabled, !item.isHidden {
                return item
            }
        }
        return nil
    }

    // A menu stores a key unshifted with Shift in its mask, so the layout's Command-table character is matched under
    // the exact modifiers: Command-Shift-] is `]`, and on a layout that types QWERTY under Command, Command-C is `c`.
    // An item whose key is itself a shifted character (`?`) matches what the key types with Shift.
    @MainActor
    private static func matchingItems(for event: NSEvent, in menu: NSMenu) -> [NSMenuItem] {
        let relevant: NSEvent.ModifierFlags = [.command, .control, .option, .shift]
        let pressed = event.modifierFlags.intersection(relevant)
        let command = !pressed.intersection([.command, .control]).isEmpty
        // The layout translates an arrow or a function key to a control character; the menu stores AppKit's own.
        let functionKey = event.charactersIgnoringModifiers?.first.flatMap { $0.isFunctionKey ? $0 : nil }
        let unshifted = (functionKey ?? KeyboardLayout.current.character(for: event.keyCode, command: command)
            ?? event.charactersIgnoringModifiers?.first).map { String($0).lowercased() }
        let shifted = event.charactersIgnoringModifiers?.lowercased()
        var found: [NSMenuItem] = []
        for item in menu.items {
            if let submenu = item.submenu {
                found += matchingItems(for: event, in: submenu)
                continue
            }
            guard !item.keyEquivalent.isEmpty else { continue }
            let equivalent = item.keyEquivalent.lowercased()
            var mask = item.keyEquivalentModifierMask.intersection(relevant)
            if item.keyEquivalent != equivalent {
                mask.insert(.shift)
            }
            if mask == pressed, equivalent == unshifted {
                found.append(item)
            } else if pressed.contains(.shift), !mask.contains(.shift), mask == pressed.subtracting(.shift),
                      equivalent == shifted, equivalent != unshifted {
                found.append(item)
            }
        }
        return found
    }
}

private extension Character {
    // NSUpArrowFunctionKey through NSModeSwitchFunctionKey, in the range AppKit reserves for them.
    var isFunctionKey: Bool {
        guard let scalar = unicodeScalars.first, unicodeScalars.count == 1 else { return false }
        return (0xF700...0xF8FF).contains(scalar.value)
    }
}
