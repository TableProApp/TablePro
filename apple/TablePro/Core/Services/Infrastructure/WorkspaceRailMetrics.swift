//
//  WorkspaceRailMetrics.swift
//  TablePro
//

import AppKit

internal enum WorkspaceRailMetrics {
    internal struct Layout: Equatable {
        // The narrowest the strip goes, where it shows tiles.
        internal let minimumWidth: CGFloat
        // From here up the strip lists connections by name: a tile, a name and a state mark fit.
        internal let listWidth: CGFloat
        internal let iconSize: CGFloat
        // Above a tile's glyph and below its label. A source list draws the selection over the whole row, so this
        // padding is the only space between one tile and the next.
        internal let padding: CGFloat
        // The same, between tiles of one connection, so its stack reads as one group.
        internal let stackedPadding: CGFloat
        internal let tileTextStyle: NSFont.TextStyle
        internal let nameTextStyle: NSFont.TextStyle
        internal let detailTextStyle: NSFont.TextStyle

        internal var tileFont: NSFont { NSFont.preferredFont(forTextStyle: tileTextStyle) }
        internal var nameFont: NSFont { NSFont.preferredFont(forTextStyle: nameTextStyle) }
        internal var detailFont: NSFont { NSFont.preferredFont(forTextStyle: detailTextStyle) }
        internal var fontSize: CGFloat { tileFont.pointSize }

        internal func presentation(forWidth width: CGFloat) -> WorkspaceRailPresentation {
            width >= listWidth ? .list : .tiles
        }
    }

    // Glyph and label read as one item only while this is well under the space between tiles.
    internal static let iconLabelGap: CGFloat = 3

    // The text styles the object list beside the strip uses at each sidebar icon size (`SidebarRowSize.rowFont`).
    // A tile's label keeps the size it had before text styles: caption, subheadline and callout are 10, 11 and 12pt.
    internal static let small = Layout(
        minimumWidth: 80, listWidth: 150, iconSize: 20, padding: 5, stackedPadding: 3,
        tileTextStyle: .caption1, nameTextStyle: .subheadline, detailTextStyle: .caption1
    )
    internal static let medium = Layout(
        minimumWidth: 90, listWidth: 160, iconSize: 24, padding: 6, stackedPadding: 4,
        tileTextStyle: .subheadline, nameTextStyle: .body, detailTextStyle: .subheadline
    )
    internal static let large = Layout(
        minimumWidth: 100, listWidth: 180, iconSize: 28, padding: 7, stackedPadding: 5,
        tileTextStyle: .callout, nameTextStyle: .title3, detailTextStyle: .callout
    )

    // About 34 characters on a name line, while the object browser keeps its own range.
    internal static let maximumWidth: CGFloat = 240

    // The grouped list, the width the strip first opens at before the user drags it.
    internal static let defaultWidth: CGFloat = 206

    // System Settings > Appearance > Sidebar icon size, which AppKit exposes through `effectiveRowSizeStyle`.
    internal static func layout(for rowSizeStyle: NSTableView.RowSizeStyle) -> Layout {
        switch rowSizeStyle {
        case .small:
            return small
        case .large:
            return large
        case .medium:
            return medium
        default:
            return medium
        }
    }
}
