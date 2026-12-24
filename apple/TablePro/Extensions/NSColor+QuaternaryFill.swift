//
//  NSColor+QuaternaryFill.swift
//  TablePro
//

import AppKit

internal extension NSColor {
    // The system fills are macOS 14.
    static var quaternaryFill: NSColor {
        if #available(macOS 14.0, *) {
            return .quaternarySystemFill
        }
        return labelFill(alpha: 0.05)
    }

    static var tertiaryFill: NSColor {
        if #available(macOS 14.0, *) {
            return .tertiarySystemFill
        }
        return labelFill(alpha: 0.08)
    }

    static var secondaryFill: NSColor {
        if #available(macOS 14.0, *) {
            return .secondarySystemFill
        }
        return labelFill(alpha: 0.12)
    }

    // `withAlphaComponent` freezes the label color in the appearance it is called in, so a view drawn in the other one
    // got a black fill on a dark background. This asks again for each appearance, as a system fill does.
    static func labelFill(alpha: CGFloat) -> NSColor {
        NSColor(name: nil) { appearance in
            var fill = NSColor.clear
            appearance.performAsCurrentDrawingAppearance {
                fill = .labelColor.withAlphaComponent(alpha)
            }
            return fill
        }
    }
}
