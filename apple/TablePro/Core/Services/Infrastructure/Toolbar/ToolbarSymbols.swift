//
//  ToolbarSymbols.swift
//  TablePro
//

import Foundation

// From macOS 26 and iOS 26 an item sits in its own glass container, which is the border, so a circled glyph draws two.
// Earlier releases give it none, and their own toolbars use the circled form.
nonisolated internal enum ToolbarSymbols {
    internal static let commit = "checkmark"

    internal static var itemsHaveContainer: Bool {
        if #available(macOS 26.0, iOS 26.0, *) {
            return true
        }
        return false
    }

    internal static func more(itemsHaveContainer: Bool = ToolbarSymbols.itemsHaveContainer) -> String {
        itemsHaveContainer ? "ellipsis" : "ellipsis.circle"
    }

    // The filled disc is state, a filter narrowing the list, so it stays where the idle border goes.
    internal static func filter(
        isActive: Bool = false,
        itemsHaveContainer: Bool = ToolbarSymbols.itemsHaveContainer
    ) -> String {
        if isActive {
            return "line.3.horizontal.decrease.circle.fill"
        }
        return itemsHaveContainer ? "line.3.horizontal.decrease" : "line.3.horizontal.decrease.circle"
    }

    // The filled disc is state, a sort in effect.
    internal static func sort(
        isActive: Bool = false,
        itemsHaveContainer: Bool = ToolbarSymbols.itemsHaveContainer
    ) -> String {
        if isActive {
            return "arrow.up.arrow.down.circle.fill"
        }
        return itemsHaveContainer ? "arrow.up.arrow.down" : "arrow.up.arrow.down.circle"
    }

    internal static func disconnect(itemsHaveContainer: Bool = ToolbarSymbols.itemsHaveContainer) -> String {
        itemsHaveContainer ? "xmark" : "xmark.circle"
    }
}
