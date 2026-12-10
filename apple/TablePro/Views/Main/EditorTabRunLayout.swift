//
//  EditorTabRunLayout.swift
//  TablePro
//

import CoreGraphics
import Foundation

// Equal shares down to the minimum width, then a plain horizontal scroll with nothing drawn at the clipped edges.
internal struct EditorTabRunLayout: Equatable {
    internal let viewportWidth: CGFloat
    internal let count: Int
    internal let tabWidth: CGFloat

    internal init(viewportWidth: CGFloat, count: Int) {
        self.viewportWidth = max(viewportWidth, 0)
        self.count = max(count, 0)
        tabWidth = EditorTabStripLayout.tabWidth(forViewport: self.viewportWidth, count: self.count)
    }

    internal var contentWidth: CGFloat {
        tabWidth * CGFloat(count)
    }

    internal var maximumOffset: CGFloat {
        max(contentWidth - viewportWidth, 0)
    }

    internal func clamped(offset: CGFloat) -> CGFloat {
        min(max(offset, 0), maximumOffset)
    }

    // In content coordinates, the space the scroll view's document is laid out in. Edges land on whole points.
    internal var frames: [CGRect] {
        (0 ..< count).map { index in
            let minX = (CGFloat(index) * tabWidth).rounded()
            let maxX = (CGFloat(index + 1) * tabWidth).rounded()
            return CGRect(x: minX, y: 0, width: maxX - minX, height: EditorTabStripLayout.tabHeight)
        }
    }

    internal func slotLocation(ofContentX x: CGFloat) -> CGFloat {
        min(max(x, 0), contentWidth)
    }

    // The nearest offset that shows the whole tab, or the current one when it already does.
    internal func revealOffset(forTabAt index: Int, from offset: CGFloat) -> CGFloat {
        guard (0 ..< count).contains(index), maximumOffset > 0 else { return 0 }
        let origin = clamped(offset: offset)
        let minX = CGFloat(index) * tabWidth
        let maxX = minX + tabWidth
        if minX < origin {
            return clamped(offset: minX)
        }
        if maxX > origin + viewportWidth {
            return clamped(offset: maxX - viewportWidth)
        }
        return origin
    }
}
