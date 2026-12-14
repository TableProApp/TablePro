import AppKit
import QuartzCore

// One viewport row's drawing. Its contents change only when its shaped row does, and it draws off the main thread.
final class TerminalRowLayer: CALayer {
    nonisolated(unsafe) var shaped: TerminalShapedRow?
    nonisolated(unsafe) var metrics: TerminalMetrics?

    override init() {
        super.init()
        isOpaque = true
        anchorPoint = .zero
        needsDisplayOnBoundsChange = false
        drawsAsynchronously = true
        actions = ["position": NSNull(), "bounds": NSNull(), "contents": NSNull(), "hidden": NSNull(), "frame": NSNull()]
    }

    override init(layer: Any) {
        super.init(layer: layer)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        nil
    }

    override func draw(in context: CGContext) {
        guard let shaped, let metrics else { return }
        TerminalGlyphRenderer.draw(shaped, metrics: metrics, in: context, bounds: bounds)
    }
}
