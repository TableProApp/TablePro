//
//  EditorTabStripLayout.swift
//  TablePro
//

import Foundation
import QuartzCore

// What every look of the bar shares; the rest is in `EditorTabStripStyle`.
internal enum EditorTabStripLayout {
    internal static let tabHeight: CGFloat = 28
    internal static let newTabButtonSize: CGFloat = 28
    internal static let minimumTabWidth: CGFloat = 120
    internal static let separatorWidth: CGFloat = 1

    // A tab is [close or dot][symbol][title][spinner, outcome or pin].
    internal static let slotSize: CGFloat = 16
    internal static let slotSpacing: CGFloat = 4
    // The close button reaches past its 16 pt slot, so there are 20 pt to hit around the same glyph.
    internal static let closeButtonOutset: CGFloat = 2
    internal static let contentInset: CGFloat = 8
    internal static let closeGlyphSize: CGFloat = 9
    internal static let pendingDotSize: CGFloat = 7
    internal static let statusGlyphSize: CGFloat = 11
    internal static let pinGlyphSize: CGFloat = 10
    internal static let newTabGlyphSize: CGFloat = 12

    // Below this a tab has no room for its title, only its selection.
    internal static let minimumContentWidth: CGFloat = 44

    // Keeps the name field and its focus ring inside the tab.
    internal static let renameFieldInset: CGFloat = 10

    // The HIG's distance for showing a drag image.
    internal static let dragThreshold: CGFloat = 3

    internal static let autoscrollMargin: CGFloat = 24
    internal static let autoscrollStep: CGFloat = 12

    internal static let motionDuration: TimeInterval = 0.32
    internal static var motionTiming: CAMediaTimingFunction {
        CAMediaTimingFunction(controlPoints: 0.22, 0.9, 0.3, 1)
    }

    internal static func tabWidth(forViewport width: CGFloat, count: Int) -> CGFloat {
        guard count > 0 else { return minimumTabWidth }
        return max(width / CGFloat(count), minimumTabWidth)
    }
}
