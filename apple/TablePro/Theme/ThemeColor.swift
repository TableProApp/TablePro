import AppKit
import TableProTheme

internal extension ThemeColor {
    var nsColor: NSColor {
        NSColor(
            srgbRed: CGFloat(red) / 255,
            green: CGFloat(green) / 255,
            blue: CGFloat(blue) / 255,
            alpha: CGFloat(alpha) / 255
        )
    }

    // A color with no sRGB form, a pattern for one, becomes mid grey rather than failing.
    init(_ color: NSColor) {
        guard let converted = color.usingColorSpace(.sRGB) else {
            self.init(red: 0x80, green: 0x80, blue: 0x80)
            return
        }
        var red: CGFloat = 0
        var green: CGFloat = 0
        var blue: CGFloat = 0
        var alpha: CGFloat = 0
        converted.getRed(&red, green: &green, blue: &blue, alpha: &alpha)
        self.init(red: Self.byte(red), green: Self.byte(green), blue: Self.byte(blue), alpha: Self.byte(alpha))
    }

    private static func byte(_ component: CGFloat) -> UInt8 {
        UInt8(min(max((component * 255).rounded(), 0), 255))
    }
}

internal enum HexColor {
    internal static func string(from color: NSColor) -> String {
        ThemeColor(color).hex
    }

    internal static func color(_ hex: String) -> NSColor {
        ThemeColor(hex: hex)?.nsColor ?? .labelColor
    }
}

internal extension ThemeSlot {
    // A tint is built inside a provider: `withAlphaComponent` on a system color outside one freezes it.
    var nativeColor: NSColor {
        switch self {
        case .windowBackdrop: return .windowBackgroundColor

        case .editorBackground: return .textBackgroundColor
        case .editorText, .syntaxOperator: return .textColor
        case .editorCursor: return NativeThemeColors.insertionPoint
        case .editorSelection: return .selectedTextBackgroundColor
        case .editorCurrentLine: return NativeThemeColors.currentLine
        case .editorCurrentStatement: return .quinaryLabel
        case .editorLineNumber: return .secondaryLabelColor
        case .editorInvisibles: return .tertiaryLabelColor

        case .syntaxKeyword, .syntaxString, .syntaxNumber, .syntaxComment,
             .syntaxNull, .syntaxFunction, .syntaxType:
            return .textColor

        case .gridBackground: return .controlBackgroundColor
        case .gridText, .gridBoolTrue, .gridBoolFalse,
             .gridString, .gridNumber, .gridDateTime, .gridBinary, .gridJSON, .gridUUID, .gridEnum:
            return .labelColor
        case .gridAlternateRow: return NativeThemeColors.alternateRow
        case .gridHeaderBackground: return .controlBackgroundColor
        case .gridHeaderText: return .headerTextColor
        case .gridLine: return .separatorColor
        case .gridSelection: return .selectedContentBackgroundColor
        case .gridSelectionText: return .alternateSelectedControlTextColor
        case .gridInactiveSelection: return .unemphasizedSelectedContentBackgroundColor
        case .gridFocusBorder: return .keyboardFocusIndicatorColor
        case .gridNullValue: return .secondaryLabelColor
        case .gridRowNumber: return .secondaryLabelColor
        case .gridModified: return NativeThemeColors.modifiedRow
        case .gridInserted: return NativeThemeColors.insertedRow
        case .gridDeleted: return NativeThemeColors.deletedRow
        case .gridDeletedText: return NativeThemeColors.deletedText
        }
    }
}

internal enum NativeThemeColors {
    // macOS 14 draws the caret in the Highlight color; earlier releases in the text color.
    static let insertionPoint: NSColor = {
        if #available(macOS 14.0, *) {
            return .textInsertionPointColor
        }
        return .textColor
    }()

    // No system color exists for a current-line band; a faint accent follows Accent like the selection.
    static let currentLine = NSColor(name: NSColor.Name("tablepro.native.currentLine")) { appearance in
        NSColor.controlAccentColor.withAlphaComponent(appearance.isDarkTheme ? 0.14 : 0.08)
    }

    static let alternateRow = NSColor(name: NSColor.Name("tablepro.native.alternateRow")) { _ in
        let colors = NSColor.alternatingContentBackgroundColors
        return colors.count > 1 ? colors[1] : .controlBackgroundColor
    }

    static let modifiedRow = NSColor(name: NSColor.Name("tablepro.native.modifiedRow")) { appearance in
        NSColor.systemYellow.withAlphaComponent(appearance.isDarkTheme ? 0.15 : 0.3)
    }

    static let insertedRow = NSColor(name: NSColor.Name("tablepro.native.insertedRow")) { appearance in
        NSColor.systemGreen.withAlphaComponent(appearance.isDarkTheme ? 0.15 : 0.3)
    }

    static let deletedRow = NSColor(name: NSColor.Name("tablepro.native.deletedRow")) { appearance in
        NSColor.systemRed.withAlphaComponent(appearance.isDarkTheme ? 0.15 : 0.3)
    }

    // The strike already says deleted, so the text stays readable on its own red wash instead of fading.
    static let deletedText = textHue(.systemRed, named: "deletedText", light: 0.42, dark: 0.25)

    // A system hue is made for symbols: as text it reaches 2:1 to 3.6:1 on a white row. These stay readable on every
    // row and on the inserted and modified washes, and `ThemeContrastTests` holds them there.
    static let redText = textHue(.systemRed, named: "redText", light: 0.34, dark: 0.42)
    static let orangeText = textHue(.systemOrange, named: "orangeText", light: 0.51, dark: 0.04)
    static let greenText = textHue(.systemGreen, named: "greenText", light: 0.52, dark: 0)
    static let blueText = textHue(.systemBlue, named: "blueText", light: 0.35, dark: 0.41)

    // A symbol needs 3:1, and yellow is 1.4:1 on a white row.
    static let keySymbol = textHue(.systemYellow, named: "keySymbol", light: 0.5, dark: 0)

    // Mixes the hue with black in a light appearance and with white in a dark one, by the fraction given.
    private static func textHue(_ hue: NSColor, named name: String, light: CGFloat, dark: CGFloat) -> NSColor {
        NSColor(name: NSColor.Name("tablepro.native.\(name)")) { appearance in
            let isDark = appearance.isDarkTheme
            return hue.blended(withFraction: isDark ? dark : light, of: isDark ? .white : .black) ?? hue
        }
    }
}

internal extension NSAppearance {
    var isDarkTheme: Bool {
        bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
    }

    var isHighContrast: Bool {
        let match = bestMatch(from: [
            .aqua, .darkAqua, .accessibilityHighContrastAqua, .accessibilityHighContrastDarkAqua,
        ])
        return match == .accessibilityHighContrastAqua || match == .accessibilityHighContrastDarkAqua
    }
}
