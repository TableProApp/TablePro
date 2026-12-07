//
//  StatefulToolbarItem.swift
//  TablePro
//

import AppKit

// `image` is set once when the item is vended and `autovalidates` drives only `isEnabled`, so whatever follows live
// state re-reads it in `validate()`, which AppKit already calls on every pass.
@MainActor
internal final class StatefulToolbarItem: NSToolbarItem {
    internal var symbolAccessibilityDescription: String?

    internal var symbolProvider: (@MainActor () -> String)? {
        didSet { applySymbol() }
    }

    internal var prominenceProvider: (@MainActor () -> Bool)? {
        didSet { applyProminence() }
    }

    // Save carries its words while prominent; an icon-only toolbar still draws a title. Run stays a glyph, as Xcode's.
    internal var titlesWhenProminent = true

    // The prominent title when it says more than the label, as "Save 3 Changes" does. The label stays put.
    internal var prominentTitleProvider: (@MainActor () -> String)? {
        didSet { refreshTitle() }
    }

    // A dim item says why, so the tooltip follows the state each pass reads.
    internal var toolTipProvider: (@MainActor () -> String)? {
        didSet { applyToolTip() }
    }

    private var appliedSymbol: String?
    private var appliedProminence: Bool?

    override internal func validate() {
        super.validate()
        applySymbol()
        applyProminence()
        refreshTitle()
        applyToolTip()
    }

    internal func refreshTitle() {
        guard let isProminent = appliedProminence else { return }
        let wanted = isProminent && titlesWhenProminent ? prominentTitleProvider?() ?? label : ""
        guard title != wanted else { return }
        title = wanted
    }

    // Also after the shortcut binding writes its plain hint, which would otherwise stand until the next pass.
    internal func applyToolTip() {
        guard let text = toolTipProvider?(), text != toolTip else { return }
        toolTip = text
    }

    private func applySymbol() {
        guard let symbol = symbolProvider?(), symbol != appliedSymbol else { return }
        appliedSymbol = symbol
        image = NSImage(systemSymbolName: symbol, accessibilityDescription: symbolAccessibilityDescription)
    }

    private func applyProminence() {
        guard let isProminent = prominenceProvider?(), isProminent != appliedProminence else { return }
        appliedProminence = isProminent
        applyProminentStyle(isProminent)
        visibilityPriority = isProminent ? .prominent : .high
        refreshTitle()
    }
}

// Carries no action on purpose: given one, AppKit splits the control into a body that sends it and a chevron that
// opens the menu. `NSToolbarItem.validate()` asks the validator only for an item with an action, so this asks itself.
@MainActor
internal class StatefulMenuToolbarItem: NSMenuToolbarItem {
    internal var isEnabledProvider: (@MainActor () -> Bool)?

    override internal func validate() {
        super.validate()
        guard let isEnabledProvider else { return }
        isEnabled = isEnabledProvider()
    }
}

internal extension NSToolbarItem.VisibilityPriority {
    // Above every other command and below `.user` (`NSToolbarItem.h`), so the prominent action overflows last.
    static let prominent = NSToolbarItem.VisibilityPriority(
        rawValue: (NSToolbarItem.VisibilityPriority.high.rawValue + NSToolbarItem.VisibilityPriority.user.rawValue) / 2
    )
}
