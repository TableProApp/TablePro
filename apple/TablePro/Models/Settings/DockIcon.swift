import AppKit

enum DockIcon: String, CaseIterable, Codable, Sendable {
    case system, light, dark, gray, yellow
    case pink, purple, blue, green, cyan
    // The picker follows declaration order. Keep each background below its matching database color.
    case pinkBackground, purpleBackground, blueBackground, greenBackground, cyanBackground

    static let preferenceKey = "com.TablePro.settings.dockIcon"
    static let didChange = Notification.Name("com.TablePro.dockIconDidChange")

    var title: String {
        switch self {
        case .system: String(localized: "Default")
        case .light: String(localized: "Light")
        case .dark: String(localized: "Dark")
        case .gray: String(localized: "Gray")
        case .yellow: String(localized: "Yellow")
        case .pink: String(localized: "Pink")
        case .purple: String(localized: "Purple")
        case .blue: String(localized: "Blue")
        case .green: String(localized: "Green")
        case .cyan: String(localized: "Cyan")
        case .pinkBackground: String(localized: "Pink background")
        case .purpleBackground: String(localized: "Purple background")
        case .blueBackground: String(localized: "Blue background")
        case .greenBackground: String(localized: "Green background")
        case .cyanBackground: String(localized: "Cyan background")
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
