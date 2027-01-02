//
//  LivePeopleColors.swift
//  TablePro
//

import AppKit

// The core gives each person a number from 0 to 7, the same on every device. No red, yellow or green here: they mean
// error, warning and success.
internal enum LivePeopleColors {
    static let onLight: [NSColor] = [
        NSColor(srgbRed: 0.04, green: 0.36, blue: 0.80, alpha: 1),
        NSColor(srgbRed: 0.69, green: 0.13, blue: 0.53, alpha: 1),
        NSColor(srgbRed: 0.00, green: 0.43, blue: 0.47, alpha: 1),
        NSColor(srgbRed: 0.55, green: 0.33, blue: 0.14, alpha: 1),
        NSColor(srgbRed: 0.46, green: 0.24, blue: 0.75, alpha: 1),
        NSColor(srgbRed: 0.30, green: 0.36, blue: 0.43, alpha: 1),
        NSColor(srgbRed: 0.25, green: 0.27, blue: 0.67, alpha: 1),
        NSColor(srgbRed: 0.60, green: 0.20, blue: 0.40, alpha: 1)
    ]
    static let onDark: [NSColor] = [
        NSColor(srgbRed: 0.45, green: 0.71, blue: 1.00, alpha: 1),
        NSColor(srgbRed: 1.00, green: 0.56, blue: 0.84, alpha: 1),
        NSColor(srgbRed: 0.36, green: 0.84, blue: 0.86, alpha: 1),
        NSColor(srgbRed: 0.89, green: 0.69, blue: 0.49, alpha: 1),
        NSColor(srgbRed: 0.79, green: 0.63, blue: 1.00, alpha: 1),
        NSColor(srgbRed: 0.73, green: 0.78, blue: 0.84, alpha: 1),
        NSColor(srgbRed: 0.66, green: 0.69, blue: 1.00, alpha: 1),
        NSColor(srgbRed: 0.95, green: 0.67, blue: 0.79, alpha: 1)
    ]
    // Black and white have the same contrast with a surface this bright.
    private static let middle: CGFloat = 0.179

    static func color(_ index: UInt8, on background: NSColor) -> NSColor {
        let colors = background.relativeLuminance > middle ? onLight : onDark
        return colors[Int(index) % colors.count]
    }
}
