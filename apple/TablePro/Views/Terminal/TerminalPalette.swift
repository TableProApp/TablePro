import AppKit
import TableProFFI
import TableProTheme

// A terminal tab's colors from the theme the editor draws with, resolved for one appearance. The 16 ANSI colors stay
// the library's own on a dark background; a light one gets darker variants, so yellow and white text stay readable.
@MainActor
struct TerminalPalette: Equatable {
    let foreground: NSColor
    let background: NSColor
    let cursor: NSColor?
    let selection: NSColor
    let searchMatch: NSColor
    let searchCurrent: NSColor
    let isDark: Bool

    static func current(for appearance: NSAppearance, scope: ThemeScope = .live) -> TerminalPalette {
        var palette: TerminalPalette?
        appearance.performAsCurrentDrawingAppearance {
            let resolved = scope.resolved
            let background = srgb(resolved[.editorBackground])
            palette = TerminalPalette(
                foreground: srgb(resolved[.editorText]),
                background: background,
                cursor: resolved.isOverridden(.editorCursor) ? srgb(resolved[.editorCursor]) : nil,
                selection: srgb(resolved[.editorSelection]),
                searchMatch: srgb(NSColor.findHighlightColor.withAlphaComponent(0.45)),
                searchCurrent: srgb(NSColor.findHighlightColor),
                isDark: luminance(background) < 0.5
            )
        }
        return palette ?? TerminalPalette(
            foreground: .textColor, background: .textBackgroundColor, cursor: nil, selection: .selectedTextBackgroundColor,
            searchMatch: .findHighlightColor, searchCurrent: .findHighlightColor, isDark: false
        )
    }

    var theme: TerminalTheme {
        TerminalTheme(
            foreground: Self.color(foreground),
            background: Self.color(background),
            cursor: cursor.map(Self.color),
            palette: isDark ? [] : Self.lightANSI
        )
    }

    // 0xRRGGBBAA, as the frame carries colors.
    static func rgba(_ color: NSColor) -> UInt32 {
        let color = srgb(color)
        let channel = { (value: CGFloat) in UInt32((min(max(value, 0), 1) * 255).rounded()) }
        return channel(color.redComponent) << 24 | channel(color.greenComponent) << 16 | channel(color.blueComponent) << 8
            | channel(color.alphaComponent)
    }

    private static func color(_ color: NSColor) -> TerminalColor {
        let value = rgba(color)
        return TerminalColor(red: UInt8(value >> 24 & 0xFF), green: UInt8(value >> 16 & 0xFF), blue: UInt8(value >> 8 & 0xFF))
    }

    private static func srgb(_ color: NSColor) -> NSColor {
        color.usingColorSpace(.sRGB) ?? color
    }

    private static func luminance(_ color: NSColor) -> CGFloat {
        0.2126 * color.redComponent + 0.7152 * color.greenComponent + 0.0722 * color.blueComponent
    }

    private static let lightANSI: [TerminalColor] = [
        (0x00, 0x00, 0x00), (0xB2, 0x18, 0x18), (0x18, 0x80, 0x18), (0x8A, 0x6A, 0x00),
        (0x18, 0x40, 0xB2), (0x8A, 0x18, 0x8A), (0x10, 0x7A, 0x8A), (0x6E, 0x6E, 0x6E),
        (0x55, 0x55, 0x55), (0xD0, 0x30, 0x30), (0x22, 0x9A, 0x22), (0xA0, 0x7C, 0x00),
        (0x30, 0x5C, 0xD0), (0xA8, 0x30, 0xA8), (0x18, 0x90, 0xA0), (0x3A, 0x3A, 0x3A),
    ].map { TerminalColor(red: $0.0, green: $0.1, blue: $0.2) }
}
