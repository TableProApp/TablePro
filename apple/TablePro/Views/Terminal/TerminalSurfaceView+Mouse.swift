import AppKit
import TableProFFI

// A program that tracks the mouse gets clicks, drags and the wheel; otherwise they select and scroll. Shift selects
// even then, as terminals let a user copy from a full-screen program.
extension TerminalSurfaceView {
    private func forwardsMouse(_ event: NSEvent) -> Bool {
        session.isRunning && session.core.mouseTracking() && !event.modifierFlags.contains(.shift)
    }

    private func cellPoint(_ event: NSEvent) -> TerminalCellPoint {
        let cell = cell(at: convert(event.locationInWindow, from: nil))
        return TerminalCellPoint(x: UInt16(clamping: cell.x), y: UInt32(clamping: cell.y))
    }

    @discardableResult
    private func forward(_ action: TerminalMouseAction, button: TerminalMouseButton?, event: NSEvent) -> Bool {
        let point = convert(event.locationInWindow, from: nil)
        let mouse = TerminalMouseEvent(
            action: action,
            button: button,
            mods: TerminalKeyRouting.mods(event.modifierFlags),
            xPx: Float(point.x * metrics.scale),
            yPx: Float((bounds.height - point.y) * metrics.scale)
        )
        return session.core.mouse(event: mouse, surface: surfaceSize)
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        if openLink(at: event) {
            return
        }
        if forwardsMouse(event) {
            forwardedButtons.insert(event.buttonNumber)
            forward(.press, button: .left, event: event)
            return
        }
        let point = cellPoint(event)
        switch event.clickCount {
        case 2:
            _ = try? session.core.selectWord(at: point)
            dragAnchor = nil
            selectionChangePending = true
        case 3...:
            _ = try? session.core.selectLine(at: point)
            dragAnchor = nil
            selectionChangePending = true
        default:
            session.core.clearSelection()
            dragAnchor = (Int(point.x), Int(point.y))
        }
        requestFrame()
    }

    override func mouseDragged(with event: NSEvent) {
        if forwardedButtons.contains(event.buttonNumber) {
            forward(.motion, button: .left, event: event)
            return
        }
        guard let anchor = dragAnchor else { return }
        let end = cellPoint(event)
        let start = TerminalCellPoint(x: UInt16(clamping: anchor.x), y: UInt32(clamping: anchor.y))
        try? session.core.select(start: start, end: end, rectangle: event.modifierFlags.contains(.option))
        requestFrame()
    }

    // A button's release goes where its press went, whatever Shift does in between.
    override func mouseUp(with event: NSEvent) {
        if forwardedButtons.remove(event.buttonNumber) != nil {
            forward(.release, button: .left, event: event)
            return
        }
        if dragAnchor != nil {
            dragAnchor = nil
            selectionChangePending = true
            requestFrame()
        }
    }

    override func rightMouseDown(with event: NSEvent) {
        if forwardsMouse(event) {
            forwardedButtons.insert(event.buttonNumber)
            forward(.press, button: .right, event: event)
            return
        }
        super.rightMouseDown(with: event)
    }

    override func rightMouseDragged(with event: NSEvent) {
        guard forwardedButtons.contains(event.buttonNumber) else { return super.rightMouseDragged(with: event) }
        forward(.motion, button: .right, event: event)
    }

    override func rightMouseUp(with event: NSEvent) {
        if forwardedButtons.remove(event.buttonNumber) != nil {
            forward(.release, button: .right, event: event)
            return
        }
        super.rightMouseUp(with: event)
    }

    override func otherMouseDown(with event: NSEvent) {
        guard forwardsMouse(event), event.buttonNumber == 2 else { return super.otherMouseDown(with: event) }
        forwardedButtons.insert(event.buttonNumber)
        forward(.press, button: .middle, event: event)
    }

    override func otherMouseDragged(with event: NSEvent) {
        guard forwardedButtons.contains(event.buttonNumber) else { return super.otherMouseDragged(with: event) }
        forward(.motion, button: .middle, event: event)
    }

    override func otherMouseUp(with event: NSEvent) {
        guard forwardedButtons.remove(event.buttonNumber) != nil else { return super.otherMouseUp(with: event) }
        forward(.release, button: .middle, event: event)
    }

    override func mouseMoved(with event: NSEvent) {
        updateLinkCursor(for: event)
        if forwardsMouse(event) {
            forward(.motion, button: nil, event: event)
        }
    }

    override func scrollWheel(with event: NSEvent) {
        if event.phase == .began {
            scrollRemainder = 0
        }
        let delta = event.hasPreciseScrollingDeltas ? event.scrollingDeltaY / metrics.cellHeight : event.scrollingDeltaY
        scrollRemainder += delta
        let rows = Int(scrollRemainder.rounded(.towardZero))
        guard rows != 0 else { return }
        scrollRemainder -= CGFloat(rows)
        if forwardsMouse(event) {
            let button: TerminalMouseButton = rows > 0 ? .four : .five
            for _ in 0..<min(abs(rows), 10) {
                forward(.press, button: button, event: event)
            }
            return
        }
        try? session.core.scroll(target: .delta(rows: Int32(clamping: -rows)))
        requestFrame()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let linkTracking {
            removeTrackingArea(linkTracking)
        }
        let area = NSTrackingArea(
            rect: .zero,
            options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect, .cursorUpdate],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        linkTracking = area
    }

    override func cursorUpdate(with event: NSEvent) {
        updateLinkCursor(for: event)
    }
}
