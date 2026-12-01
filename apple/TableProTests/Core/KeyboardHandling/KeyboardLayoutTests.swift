import AppKit
import Carbon.HIToolbox
@testable import TablePro
import Testing

// Layouts read from the Mac's installed bundles, so no fake table and no change to the selected input source.
// On the main actor: TIS reads off the main thread are measured safe only on macOS 27.
enum InstalledKeyboardLayout {
    static let us = "com.apple.keylayout.US"
    static let german = "com.apple.keylayout.German"
    static let dvorakQwertyCommand = "com.apple.keylayout.DVORAK-QWERTYCMD"

    @MainActor
    static func source(_ id: String) -> TISInputSource? {
        let filter = [kTISPropertyInputSourceID as String: id] as CFDictionary
        let sources = TISCreateInputSourceList(filter, true)?.takeRetainedValue() as? [TISInputSource]
        return sources?.first
    }

    @MainActor
    static func isInstalled(_ ids: String...) -> Bool {
        ids.allSatisfy { source($0) != nil }
    }

    @MainActor
    static func snapshot(_ id: String) throws -> KeyboardLayout.Snapshot {
        let installed = try #require(source(id))
        return KeyboardLayout.Snapshot(source: installed)
    }
}

@MainActor
struct KeyboardLayoutTests {
    @Test(
        "German types Y on the key US calls Z, and Z on the key US calls Y",
        .enabled("Needs the German layout installed") {
            await InstalledKeyboardLayout.isInstalled(InstalledKeyboardLayout.german)
        }
    )
    func germanSwapsYAndZ() throws {
        let german = try InstalledKeyboardLayout.snapshot(InstalledKeyboardLayout.german)
        #expect(german.id == InstalledKeyboardLayout.german)
        #expect(german.character(for: KeyCode.z.rawValue) == "y")
        #expect(german.character(for: KeyCode.y.rawValue) == "z")
        #expect(german.keyCode(for: "y") == KeyCode.z.rawValue)
        #expect(german.keyCode(for: "Z") == KeyCode.y.rawValue)
    }

    @Test(
        "A recorded key reads as the character it types on the layout in use",
        .enabled("Needs the US and German layouts installed") {
            await InstalledKeyboardLayout.isInstalled(InstalledKeyboardLayout.us, InstalledKeyboardLayout.german)
        }
    )
    func recordedKeyFollowsTheLayout() throws {
        let us = try InstalledKeyboardLayout.snapshot(InstalledKeyboardLayout.us)
        let german = try InstalledKeyboardLayout.snapshot(InstalledKeyboardLayout.german)
        let key = BoundKey(keyCode: KeyCode.z.rawValue, command: true, option: true, control: true)

        #expect(key.displayString(on: german) == "⌃⌥⌘Y")
        #expect(key.menuKeyEquivalent(on: german) == "y")
        #expect(key.displayString(on: us) == "⌃⌥⌘Z")
        #expect(key.menuKeyEquivalent(on: us) == "z")
    }

    @Test(
        "Defaults take the key that types their character on the layout they are built for",
        .enabled("Needs the US and German layouts installed") {
            await InstalledKeyboardLayout.isInstalled(InstalledKeyboardLayout.us, InstalledKeyboardLayout.german)
        }
    )
    func defaultsFollowTheLayout() throws {
        let us = try InstalledKeyboardLayout.snapshot(InstalledKeyboardLayout.us)
        let german = try InstalledKeyboardLayout.snapshot(InstalledKeyboardLayout.german)
        let onUS = ShortcutLayoutTables(layout: us)
        let onGerman = ShortcutLayoutTables(layout: german)

        #expect(onUS.defaults[.undo] == BoundKey(keyCode: KeyCode.z.rawValue, command: true))
        #expect(onGerman.defaults[.undo] == BoundKey(keyCode: KeyCode.y.rawValue, command: true))
        #expect(onGerman.defaults[.undo]?.displayString(on: german) == "⌘Z")
        #expect(onGerman.defaults[.toggleHistory] == BoundKey(keyCode: KeyCode.z.rawValue, command: true))

        let zoomOut = String(localized: "Zoom Out")
        #expect(onUS.reserved.first { $0.name == zoomOut }?.key == BoundKey(keyCode: KeyCode.minus.rawValue, command: true))
        #expect(onGerman.reserved.first { $0.name == zoomOut }?.key == BoundKey(keyCode: KeyCode.slash.rawValue, command: true))
    }

    // Rebuilding the key map alone would leave the three tables on the old layout's key codes, and a letter default would read as another letter.
    @Test(
        "Every lettered default, reserved and editor key types the same letter on German as on US",
        .enabled("Needs the US and German layouts installed") {
            await InstalledKeyboardLayout.isInstalled(InstalledKeyboardLayout.us, InstalledKeyboardLayout.german)
        }
    )
    func letteredKeysKeepTheirLetters() throws {
        let us = try InstalledKeyboardLayout.snapshot(InstalledKeyboardLayout.us)
        let german = try InstalledKeyboardLayout.snapshot(InstalledKeyboardLayout.german)
        let onUS = ShortcutLayoutTables(layout: us)
        let onGerman = ShortcutLayoutTables(layout: german)

        func letter(_ key: BoundKey?, on layout: KeyboardLayout.Snapshot) -> String? {
            guard let typed = key?.menuKeyEquivalent(on: layout), typed.count == 1,
                  typed.first?.isASCII == true, typed.first?.isLetter == true else { return nil }
            return typed
        }

        var compared = 0
        for (action, key) in onUS.defaults {
            guard let expected = letter(key, on: us) else { continue }
            #expect(letter(onGerman.defaults[action], on: german) == expected, "\(action.rawValue)")
            compared += 1
        }
        for (onUSEntry, onGermanEntry) in zip(onUS.reserved, onGerman.reserved) {
            guard let expected = letter(onUSEntry.key, on: us) else { continue }
            #expect(letter(onGermanEntry.key, on: german) == expected, "\(onUSEntry.name)")
            compared += 1
        }
        for (onUSEntry, onGermanEntry) in zip(onUS.editorBuiltIns, onGerman.editorBuiltIns) {
            guard let expected = letter(onUSEntry.key, on: us) else { continue }
            #expect(letter(onGermanEntry.key, on: german) == expected, "\(onUSEntry.name)")
            compared += 1
        }
        #expect(compared > 30, "Compared only \(compared) keys, so this guard would pass with the tables empty")
    }

    @Test(
        "Dvorak - QWERTY ⌘ names a Command chord by the QWERTY key Command types",
        .enabled("Needs the Dvorak - QWERTY ⌘ layout installed") {
            await InstalledKeyboardLayout.isInstalled(InstalledKeyboardLayout.dvorakQwertyCommand)
        }
    )
    func commandChordsUseTheCommandTable() throws {
        let layout = try InstalledKeyboardLayout.snapshot(InstalledKeyboardLayout.dvorakQwertyCommand)
        #expect(layout.character(for: KeyCode.c.rawValue) == "j")
        #expect(layout.character(for: KeyCode.c.rawValue, command: true) == "c")

        let commandC = BoundKey(keyCode: KeyCode.c.rawValue, command: true)
        #expect(commandC.displayString(on: layout) == "⌘C")
        #expect(commandC.menuKeyEquivalent(on: layout) == "c")
        #expect(BoundKey(keyCode: KeyCode.c.rawValue, control: true).displayString(on: layout) == "⌃J")

        let tables = ShortcutLayoutTables(layout: layout)
        #expect(tables.defaults[.copy] == commandC)
        #expect(tables.defaults[.undo] == BoundKey(keyCode: KeyCode.z.rawValue, command: true))
        // Set NULL holds no Command, so it takes the Dvorak key that types N.
        let setNull = tables.reserved.first { $0.name == String(localized: "Set NULL") }?.key
        #expect(setNull == BoundKey(keyCode: KeyCode.l.rawValue, option: true, control: true))
        #expect(setNull?.displayString(on: layout) == "⌃⌥N")
    }
}
