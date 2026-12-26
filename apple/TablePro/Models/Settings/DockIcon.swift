import AppKit

// Raw values name the .icns files, are saved on people's Macs, and reach a Dock plug-in that can be older than the app.
// Add cases, but never rename or reuse one that shipped.
enum DockIcon: String, CaseIterable, Codable, Sendable {
    case system, white, black

    static let preferenceKey = "com.TablePro.settings.dockIcon"
    static let didChange = Notification.Name("com.TablePro.dockIconDidChange")

    var title: String {
        switch self {
        case .system: String(localized: "Default")
        case .white: String(localized: "White")
        case .black: String(localized: "Black")
        }
    }

    static func savedChoice(in defaults: UserDefaults?) -> DockIcon {
        defaults?.string(forKey: preferenceKey).flatMap(DockIcon.init(rawValue:)) ?? .system
    }

    // AppKit restores the system icon on nil, including any appearance chosen in macOS.
    @MainActor func overrideImage(in bundle: Bundle) -> NSImage? {
        self == .system ? nil : bundle.image(forResource: "DockIcon-\(rawValue)")
    }
}
