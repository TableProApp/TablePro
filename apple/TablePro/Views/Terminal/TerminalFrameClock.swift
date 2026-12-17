import AppKit
import QuartzCore

// One frame per display refresh while output arrives, none while it does not. macOS 14 paces with the view's display
// link, which stops while the view is hidden or off screen; macOS 13 coalesces requests into one main-queue redraw,
// since CVDisplayLink is deprecated and races display sleep.
@MainActor
final class TerminalFrameClock: NSObject {
    private weak var view: NSView?
    private let tick: @MainActor () -> Void
    private var link: AnyObject?
    private var pending = false

    init(view: NSView, tick: @escaping @MainActor () -> Void) {
        self.view = view
        self.tick = tick
        super.init()
    }

    func requestFrame() {
        if #available(macOS 14.0, *) {
            guard let view, view.window != nil else { return }
            let displayLink = (link as? CADisplayLink) ?? makeLink(on: view)
            displayLink.isPaused = false
        } else {
            guard !pending else { return }
            pending = true
            DispatchQueue.main.async { [weak self] in
                MainActor.assumeIsolated {
                    guard let self, self.pending else { return }
                    self.pending = false
                    self.tick()
                }
            }
        }
    }

    func stop() {
        if #available(macOS 14.0, *) {
            (link as? CADisplayLink)?.invalidate()
        }
        link = nil
        pending = false
    }

    @available(macOS 14.0, *)
    private func makeLink(on view: NSView) -> CADisplayLink {
        let displayLink = view.displayLink(target: self, selector: #selector(step(_:)))
        displayLink.add(to: .main, forMode: .common)
        link = displayLink
        return displayLink
    }

    @available(macOS 14.0, *)
    @objc private func step(_ displayLink: CADisplayLink) {
        displayLink.isPaused = true
        tick()
    }
}
