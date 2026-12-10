//
//  TextView+FindIndicator.swift
//  TableProTextEngine
//

import AppKit

public extension TextView {
    // Draws the text of a range where it lies and nothing behind it, the way the drag image is drawn. AppKit's find
    // indicator copies a match from here; a copy of the view's layers comes out blank.
    func drawText(in range: NSRange) {
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        let selection = TextSelectionManager.TextSelection(range: range)
        for fillRect in selectionManager.fillRects(in: bounds, for: selection) {
            context.saveGState()
            context.clip(to: fillRect.rect)
            context.translateBy(x: fillRect.fragmentOrigin.x, y: fillRect.fragmentOrigin.y)
            layoutManager.lineFragmentRenderer.draw(lineFragment: fillRect.fragment, in: context, yPos: 0)
            context.restoreGState()
        }
    }
}
