//
//  EditorTabFlatSurfaces.swift
//  TablePro
//

import AppKit

// The bar's surfaces before macOS 26: the titlebar material a shade darker than the toolbar, bare on the selected tab
// and darkened again on every other one. A system fill can't do that, because it lightens in dark mode. The amounts
// are sampled from `NSWindow`'s own tab bar.
internal enum EditorTabFlatPalette {
    internal static let band = color(light: shade(0.04), dark: shade(0.42))
    internal static let tab = color(light: shade(0.054), dark: shade(0.467), highContrastLight: shade(0.15))
    internal static let hoveredTab = color(light: shade(0.105), dark: shade(0.133), highContrastLight: shade(0.22))
    internal static let hoveredButton = color(light: shade(0.054), dark: highlight(0.09))
    internal static let pressedButton = color(light: shade(0.16), dark: highlight(0.12))
    internal static let bandEdge = color(light: shade(0.15), dark: shade(1))

    private static func shade(_ alpha: CGFloat) -> NSColor { NSColor(white: 0, alpha: alpha) }
    private static func highlight(_ alpha: CGFloat) -> NSColor { NSColor(white: 1, alpha: alpha) }

    private static func color(light: NSColor, dark: NSColor, highContrastLight: NSColor? = nil) -> NSColor {
        NSColor(name: nil) { appearance in
            if appearance.isDarkTheme { return dark }
            return appearance.isHighContrast ? highContrastLight ?? light : light
        }
    }

    // `separatorColor` twice: in the system bar both neighbours draw the edge they share.
    internal static func drawSeparator(in bounds: NSRect) {
        let line = NSRect(x: bounds.minX, y: bounds.minY, width: EditorTabStripLayout.separatorWidth, height: bounds.height)
        NSColor.separatorColor.setFill()
        line.fill(using: .sourceOver)
        line.fill(using: .sourceOver)
    }
}

// The titlebar's own material, blended as AppKit blends it over full-size content, so the bar matches the toolbar.
@MainActor
internal final class EditorTabFlatBand: NSVisualEffectView {
    override internal init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        material = .titlebar
        blendingMode = .withinWindow
        state = .followsWindowActiveState
        let shade = EditorTabFlatBandShade(frame: bounds)
        shade.autoresizingMask = [.width, .height]
        addSubview(shade)
    }

    @available(*, unavailable)
    internal required init?(coder: NSCoder) {
        fatalError("EditorTabFlatBand does not support NSCoder init")
    }
}

@MainActor
private final class EditorTabFlatBandShade: NSView {
    override func draw(_ dirtyRect: NSRect) {
        EditorTabFlatPalette.band.setFill()
        bounds.fill(using: .sourceOver)
        let hairline = 1 / (window?.backingScaleFactor ?? 1)
        EditorTabFlatPalette.bandEdge.setFill()
        for y in [bounds.minY, bounds.maxY - hairline] {
            NSRect(x: bounds.minX, y: y, width: bounds.width, height: hairline).fill(using: .sourceOver)
        }
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        needsDisplay = true
    }
}

@MainActor
internal final class EditorTabFlatBackground: NSView {
    internal var isSelected = false {
        didSet { if isSelected != oldValue { needsDisplay = true } }
    }

    internal var isHovered = false {
        didSet { if isHovered != oldValue { needsDisplay = true } }
    }

    internal var showsLeadingSeparator = false {
        didSet { if showsLeadingSeparator != oldValue { needsDisplay = true } }
    }

    override internal func draw(_ dirtyRect: NSRect) {
        var fill = bounds
        if showsLeadingSeparator {
            EditorTabFlatPalette.drawSeparator(in: bounds)
            fill.origin.x += EditorTabStripLayout.separatorWidth
            fill.size.width = max(fill.width - EditorTabStripLayout.separatorWidth, 0)
        }
        guard !isSelected else { return }
        (isHovered ? EditorTabFlatPalette.hoveredTab : EditorTabFlatPalette.tab).setFill()
        fill.fill(using: .sourceOver)
    }
}

// No bezel AppKit offers is square and flush with the bar, so the button draws its own hover and press.
@MainActor
internal final class EditorTabFlatButton: NSButton {
    internal private(set) var isHovered = false {
        didSet { if isHovered != oldValue { needsDisplay = true } }
    }

    internal var isWindowActive = true {
        didSet { contentTintColor = isWindowActive ? .secondaryLabelColor : .tertiaryLabelColor }
    }

    override internal init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        isBordered = false
        contentTintColor = .secondaryLabelColor
        addTrackingArea(NSTrackingArea(
            rect: .zero,
            options: [.activeInKeyWindow, .mouseEnteredAndExited, .inVisibleRect],
            owner: self
        ))
    }

    @available(*, unavailable)
    internal required init?(coder: NSCoder) {
        fatalError("EditorTabFlatButton does not support NSCoder init")
    }

    override internal var wantsUpdateLayer: Bool { false }
    override internal var mouseDownCanMoveWindow: Bool { false }

    override internal func mouseEntered(with event: NSEvent) { isHovered = true }
    override internal func mouseExited(with event: NSEvent) { isHovered = false }

    override internal func draw(_ dirtyRect: NSRect) {
        if isHighlighted || isHovered {
            (isHighlighted ? EditorTabFlatPalette.pressedButton : EditorTabFlatPalette.hoveredButton).setFill()
            bounds.fill(using: .sourceOver)
        }
        EditorTabFlatPalette.drawSeparator(in: bounds)
        super.draw(dirtyRect)
    }
}
