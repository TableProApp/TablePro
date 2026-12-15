import AppKit
import TableProFFI

// How far a selection drag past the top or bottom row scrolls each tick: a row at the edge, more the further out, up to
// a cap. Negative scrolls up into history.
enum TerminalDragAutoscroll {
    static let interval: TimeInterval = 0.05
    static let maxRows = 8

    // `top` and `bottom` are the grid's edges in a view whose y grows upward.
    static func rows(pointerY: CGFloat, top: CGFloat, bottom: CGFloat, cellHeight: CGFloat) -> Int {
        guard cellHeight > 0 else { return 0 }
        let step = { (overflow: CGFloat) in min(maxRows, Int(overflow / cellHeight) + 1) }
        if pointerY > top {
            return -step(pointerY - top)
        }
        if pointerY < bottom {
            return step(bottom - pointerY)
        }
        return 0
    }
}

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
            endSelectionDrag()
            _ = try? session.core.selectWord(at: point)
            selectionChangePending = true
        case 3...:
            endSelectionDrag()
            _ = try? session.core.selectLine(at: point)
            selectionChangePending = true
        default:
            endSelectionDrag()
            do {
                try session.core.beginSelection(at: point)
                selectionDragLocation = convert(event.locationInWindow, from: nil)
            } catch {
                session.core.clearSelection()
            }
        }
        requestFrame()
    }

    override func mouseDragged(with event: NSEvent) {
        if forwardedButtons.contains(event.buttonNumber) {
            forward(.motion, button: .left, event: event)
            return
        }
        guard selectionDragLocation != nil else { return }
        selectionDragLocation = convert(event.locationInWindow, from: nil)
        extendSelectionDrag()
        followDragPastEdges()
    }

    // A button's release goes where its press went, whatever Shift does in between.
    override func mouseUp(with event: NSEvent) {
        if forwardedButtons.remove(event.buttonNumber) != nil {
            forward(.release, button: .left, event: event)
            return
        }
        if selectionDragLocation != nil {
            endSelectionDrag()
            selectionChangePending = true
            requestFrame()
        }
    }

    // From the drag's first cell, wherever the scroll took it, to the cell under the pointer, clamped to the grid.
    private func extendSelectionDrag() {
        guard let location = selectionDragLocation else { return }
        let cell = cell(at: location)
        let end = TerminalCellPoint(x: UInt16(clamping: cell.x), y: UInt32(clamping: cell.y))
        do {
            if try !session.core.extendSelection(to: end, rectangle: NSEvent.modifierFlags.contains(.option)) {
                // The core cleared the selection, and mouseUp no longer sees a drag to report.
                endSelectionDrag()
                selectionChangePending = true
            }
        } catch {
            // A cell a resize took before the frame showed it; the drag goes on from the next event.
        }
        requestFrame()
    }

    private var dragAutoscrollRows: Int {
        guard let location = selectionDragLocation, rows > 0 else { return 0 }
        let top = bounds.height - TerminalMetrics.padding
        return TerminalDragAutoscroll.rows(
            pointerY: location.y,
            top: top,
            bottom: top - CGFloat(rows) * metrics.cellHeight,
            cellHeight: metrics.cellHeight
        )
    }

    // The surface is no scroll view's document, so autoscroll(with:) has nothing to move: a timer scrolls the core
    // while the pointer stays past an edge, moved or not.
    private func followDragPastEdges() {
        guard dragAutoscrollRows != 0 else {
            stopDragAutoscroll()
            return
        }
        guard dragAutoscroll == nil else { return }
        let timer = Timer(timeInterval: TerminalDragAutoscroll.interval, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.autoscrollTick() }
        }
        RunLoop.main.add(timer, forMode: .common)
        dragAutoscroll = timer
    }

    // The drag is checked before the scroll, so one a program's screen change ended moves no screen. Output can still
    // change screens between the two calls, a window of a moment that is kept.
    private func autoscrollTick() {
        let rows = dragAutoscrollRows
        guard rows != 0, window != nil else {
            stopDragAutoscroll()
            return
        }
        extendSelectionDrag()
        guard selectionDragLocation != nil else { return }
        try? session.core.scroll(target: .delta(rows: Int32(rows)))
        extendSelectionDrag()
    }

    private func stopDragAutoscroll() {
        dragAutoscroll?.invalidate()
        dragAutoscroll = nil
    }

    // The selection stays as the drag left it, unless output trimmed its first cell since the pointer last moved.
    func endSelectionDrag() {
        stopDragAutoscroll()
        guard selectionDragLocation != nil else { return }
        selectionDragLocation = nil
        if !session.core.endSelection() {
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
        if selectionDragLocation != nil {
            extendSelectionDrag()
        }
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
