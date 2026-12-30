//
//  EditorTabStripStyle.swift
//  TablePro
//

import AppKit

// The look the strip is given. `current` holds its one macOS check, so any system can draw the flat bar in a test.
@MainActor
internal struct EditorTabStripStyle {
    internal enum SlotPlacement {
        case besideTitle
        case atTabEdges
    }

    // How far the run sits inside its track, on every side.
    internal let trackInset: CGFloat
    // False leaves the + outside the track.
    internal let trackFillsBand: Bool
    internal let newTabButtonSpacing: CGFloat
    internal let slotPlacement: SlotPlacement
    internal let slotInset: CGFloat
    internal let tabCornerRadius: CGFloat
    internal let titleTextStyle: NSFont.TextStyle
    internal let closeGlyphWeight: NSFont.Weight
    internal let newTabGlyphWeight: NSFont.Weight
    internal let makeTrack: @MainActor () -> NSView
    internal let makeNewTabButton: @MainActor () -> NSButton
    // One surface that moves to the selected tab, and the view that holds it.
    internal let makeSelection: (@MainActor () -> (surface: NSView, container: NSView))?
    // Drawn by every tab for itself, under its content.
    internal let makeTabBackground: (@MainActor () -> EditorTabFlatBackground)?

    internal static var current: EditorTabStripStyle {
        if #available(macOS 26.0, *) { return .glass }
        return .flat
    }

    @available(macOS 26.0, *)
    internal static var glass: EditorTabStripStyle {
        EditorTabStripStyle(
            trackInset: 2,
            trackFillsBand: false,
            newTabButtonSpacing: 6,
            slotPlacement: .besideTitle,
            slotInset: EditorTabStripLayout.contentInset,
            tabCornerRadius: EditorTabStripLayout.tabHeight / 2,
            titleTextStyle: .body,
            closeGlyphWeight: .semibold,
            newTabGlyphWeight: .medium,
            makeTrack: { EditorTabTrack() },
            makeNewTabButton: {
                let button = NSButton()
                button.applyGlassBezel(.circle, fallback: .circular)
                return button
            },
            makeSelection: {
                let glass = EditorTabSelectionSurface.makeSelection()
                return (glass, EditorTabSelectionSurface.makeContainer(holding: glass))
            },
            makeTabBackground: nil
        )
    }

    // `NSWindow`'s own tab bar as macOS 13 to 15 draw it.
    internal static var flat: EditorTabStripStyle {
        EditorTabStripStyle(
            trackInset: 0,
            trackFillsBand: true,
            newTabButtonSpacing: 0,
            slotPlacement: .atTabEdges,
            slotInset: 5,
            tabCornerRadius: 0,
            titleTextStyle: .subheadline,
            closeGlyphWeight: .regular,
            newTabGlyphWeight: .regular,
            makeTrack: { EditorTabFlatBand() },
            makeNewTabButton: { EditorTabFlatButton() },
            makeSelection: nil,
            makeTabBackground: { EditorTabFlatBackground() }
        )
    }

    internal var bandHeight: CGFloat { EditorTabStripLayout.tabHeight + trackInset * 2 }

    internal var titleFont: NSFont { NSFont.preferredFont(forTextStyle: titleTextStyle) }

    internal var previewFont: NSFont {
        NSFontManager.shared.convert(titleFont, toHaveTrait: .italicFontMask)
    }
}
