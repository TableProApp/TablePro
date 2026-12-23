import AppKit

enum DockIcon: String, CaseIterable, Codable, Sendable {
    case system, light, dark, gray, yellow
    case red, pink, purple, blue, green

    static let preferenceKey = "com.TablePro.settings.dockIcon"
    static let didChange = Notification.Name("com.TablePro.dockIconDidChange")

    var title: String {
        switch self {
        case .system: String(localized: "Default")
        case .light: String(localized: "Light")
        case .dark: String(localized: "Dark")
        case .gray: String(localized: "Gray")
        case .yellow: String(localized: "Yellow")
        case .red: String(localized: "Red")
        case .pink: String(localized: "Pink")
        case .purple: String(localized: "Purple")
        case .blue: String(localized: "Blue")
        case .green: String(localized: "Green")
        }
    }

    // AppKit restores the system icon on nil, including any appearance chosen in macOS.
    @MainActor func overrideImage(in bundle: Bundle) -> NSImage? {
        self == .system ? nil : bundle.image(forResource: "DockIcon-\(rawValue)")
    }
}
