//
//  FieldDrivenListSizing.swift
//  TablePro
//

import Foundation

// How tall a `FieldDrivenList` is with every row showing, for a popover that fits its rows. Measured on an inset
// `NSTableView`: a group row keeps its own height whatever the row height, and every one after the first has space above.
internal enum FieldDrivenListSizing {
    internal static let rowSpacing: CGFloat = 2
    private static let edgeInsets: CGFloat = 20
    private static let headerHeight: CGFloat = 28
    private static let spaceAboveHeader: CGFloat = 20

    internal static func contentHeight<Item: Identifiable>(
        of sections: [FieldDrivenListSection<Item>],
        rowHeight: CGFloat
    ) -> CGFloat {
        FieldDrivenListEntry.flatten(sections).enumerated().reduce(edgeInsets) { height, row in
            guard row.element.isHeader else { return height + rowHeight + rowSpacing }
            return height + headerHeight + rowSpacing + (row.offset == 0 ? 0 : spaceAboveHeader)
        }
    }
}
