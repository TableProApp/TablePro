import AppKit
import Foundation
import TableProFFI

// Per Mac, in the local defaults suite: no sync payload carries a terminal setting.
@MainActor
enum TerminalPreferences {
    static let optionAsMetaKey = "com.TablePro.terminal.optionAsMeta"
    static let scrollbackLines: UInt32 = 10_000

    static func usesOptionAsMeta(in defaults: UserDefaults = AppStorageEnvironment.shared.defaults) -> Bool {
        defaults.bool(forKey: optionAsMetaKey)
    }

    static func setUsesOptionAsMeta(_ enabled: Bool, in defaults: UserDefaults = AppStorageEnvironment.shared.defaults) {
        guard usesOptionAsMeta(in: defaults) != enabled else { return }
        defaults.set(enabled, forKey: optionAsMetaKey)
        NotificationCenter.default.post(name: .terminalPreferencesDidChange, object: nil)
    }

    // Reset All Settings promises every section, this one included.
    static func resetToDefaults(in defaults: UserDefaults = AppStorageEnvironment.shared.defaults) {
        guard defaults.object(forKey: optionAsMetaKey) != nil else { return }
        defaults.removeObject(forKey: optionAsMetaKey)
        NotificationCenter.default.post(name: .terminalPreferencesDidChange, object: nil)
    }

    static func optionAsAlt(in defaults: UserDefaults = AppStorageEnvironment.shared.defaults) -> TerminalOptionAsAlt {
        usesOptionAsMeta(in: defaults) ? .both : .off
    }

    // The editor's font, so a terminal tab reads like the query tab beside it.
    static var font: NSFont {
        ThemeEngine.shared.editorFonts.font
    }
}

extension Notification.Name {
    static let terminalPreferencesDidChange = Notification.Name("TerminalPreferencesDidChange")
}
