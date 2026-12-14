import AppKit
import TableProFFI

// The surface with a scroller over the core's scrollback: the scrollback lives in the core, so the knob follows the
// frame's scrollbar and a drag scrolls the core's viewport rather than a document view.
@MainActor
final class TerminalScrollView: NSView {
    let surface: TerminalSurfaceView
    private let scroller = NSScroller()
    private var scrollbar: TerminalScrollbar?

    init(surface: TerminalSurfaceView) {
        self.surface = surface
        super.init(frame: .zero)
        addSubview(surface)
        scroller.scrollerStyle = NSScroller.preferredScrollerStyle
        scroller.controlSize = .regular
        scroller.target = self
        scroller.action = #selector(scrolled(_:))
        scroller.isEnabled = false
        scroller.isHidden = true
        addSubview(scroller)
        surface.onScrollbar = { [weak self] scrollbar in
            self?.show(scrollbar)
        }
        setAccessibilityIdentifier("terminal.scrollArea")
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        nil
    }

    override func layout() {
        super.layout()
        surface.frame = bounds
        let width = NSScroller.scrollerWidth(for: .regular, scrollerStyle: scroller.scrollerStyle)
        scroller.frame = CGRect(x: bounds.maxX - width, y: bounds.minY, width: width, height: bounds.height)
    }

    private func show(_ scrollbar: TerminalScrollbar) {
        guard scrollbar != self.scrollbar else { return }
        self.scrollbar = scrollbar
        let scrollable = scrollbar.total > scrollbar.length && scrollbar.length > 0
        scroller.isHidden = !scrollable
        scroller.isEnabled = scrollable
        guard scrollable else { return }
        let range = Double(scrollbar.total - scrollbar.length)
        scroller.knobProportion = CGFloat(Double(scrollbar.length) / Double(scrollbar.total))
        scroller.doubleValue = range > 0 ? Double(scrollbar.offset) / range : 1
    }

    @objc private func scrolled(_ sender: NSScroller) {
        guard let scrollbar else { return }
        let page = Int32(clamping: Int64(scrollbar.length))
        let target: TerminalScroll
        switch sender.hitPart {
        case .decrementPage:
            target = .delta(rows: -page)
        case .incrementPage:
            target = .delta(rows: page)
        default:
            let range = Double(scrollbar.total - scrollbar.length)
            target = .row(index: UInt64((sender.doubleValue * range).rounded()))
        }
        try? surface.session.core.scroll(target: target)
        surface.requestFrame()
    }

    override func isAccessibilityElement() -> Bool {
        true
    }

    override func accessibilityRole() -> NSAccessibility.Role? {
        .scrollArea
    }

    override func accessibilityLabel() -> String? {
        String(localized: "Terminal")
    }
}
