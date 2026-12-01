//
//  CellEditorMovement.swift
//  TablePro
//

import Foundation

// NSTableView never moves editing between view-based cells itself (probe P1c), so the grid does, in these steps.
enum CellEditorMovement: Equatable {
    case tab
    case backtab
    case up
    case down
}

// Up and Down belong to a value's own lines first and leave the cell only from the line at that end (#2569).
// Hard breaks decide between paragraphs; `placement` decides inside a wrapped one, and is asked only when a break does not settle it.
struct CellEditorArrowExit {
    struct LinePlacement: Equatable {
        let isFirst: Bool
        let isLast: Bool

        static let only = LinePlacement(isFirst: true, isLast: true)
    }

    let canExitUp: Bool
    let canExitDown: Bool

    init(
        text: NSString,
        selection: NSRange,
        isUpstream: Bool = false,
        placement: (_ location: Int, _ isUpstream: Bool) -> LinePlacement = { _, _ in .only }
    ) {
        let length = text.length
        let start = min(max(selection.location, 0), length)
        let end = start + min(max(selection.length, 0), length - start)
        let breakAbove = Self.containsLineBreak(text, NSRange(location: 0, length: start))
        let breakBelow = Self.containsLineBreak(text, NSRange(location: end, length: length - end))

        guard start != end else {
            let line = breakAbove && breakBelow ? nil : placement(start, isUpstream)
            canExitUp = !breakAbove && line?.isFirst == true
            canExitDown = !breakBelow && line?.isLast == true
            return
        }

        // A selection inside hard lines collapses first; across one paragraph it leaves from the visual line at that end,
        // so a fully selected wrapped value still leaves on the first press.
        let isOneParagraph = !breakAbove && !breakBelow
            && !Self.containsLineBreak(text, NSRange(location: start, length: end - start))
        canExitUp = isOneParagraph && placement(start, false).isFirst
        canExitDown = isOneParagraph && placement(end, true).isLast
    }

    private static func containsLineBreak(_ text: NSString, _ range: NSRange) -> Bool {
        guard range.length > 0 else { return false }
        return text.rangeOfCharacter(from: .newlines, range: range).location != NSNotFound
    }
}
