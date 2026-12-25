//
//  GhostTextRenderer.swift
//  TablePro
//

@preconcurrency import AppKit
import Combine
import os
import TableProEditorKit
import TableProTextEngine

@MainActor
final class GhostTextRenderer {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "GhostTextRenderer")

    private weak var controller: TextViewController?
    private var ghostLayer: CATextLayer?
    private var currentText: String?
    private var currentOffset: Int = 0
    private var themeCancellable: AnyCancellable?
    private let _scrollObserver = OSAllocatedUnfairLock<Any?>(uncheckedState: nil)

    deinit {
        if let observer = _scrollObserver.withLockUnchecked({ $0 }) { NotificationCenter.default.removeObserver(observer) }
    }

    func install(controller: TextViewController) {
        self.controller = controller
        themeCancellable = AppEvents.shared.themeChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in self?.redrawForThemeChange() }
    }

    func show(_ text: String, at offset: Int) {
        guard let textView = controller?.textView else { return }
        guard let rect = textView.layoutManager.rectForOffset(offset) else { return }

        ghostLayer?.removeFromSuperlayer()
        ghostLayer = nil

        currentText = text
        currentOffset = offset

        let layer = CATextLayer()
        layer.contentsScale = textView.window?.backingScaleFactor ?? 2.0
        layer.allowsFontSubpixelQuantization = true

        let font = ThemeEngine.shared.editorFonts.font
        let attrs: [NSAttributedString.Key: Any] = [
            .font: font,
            .foregroundColor: NSColor.secondaryLabelColor.resolved(in: textView.effectiveAppearance)
        ]
        layer.string = NSAttributedString(string: text, attributes: attrs)

        let maxWidth = max(textView.bounds.width - rect.origin.x - 8, 200)
        let boundingRect = (text as NSString).boundingRect(
            with: NSSize(width: maxWidth, height: .greatestFiniteMagnitude),
            options: [.usesLineFragmentOrigin, .usesFontLeading],
            attributes: attrs
        )

        // isFlipped = true in TableProTextEngine, so y=0 is top — coords match layoutManager directly
        layer.frame = CGRect(
            x: rect.origin.x,
            y: rect.origin.y,
            width: ceil(boundingRect.width) + 4,
            height: ceil(boundingRect.height) + 2
        )
        layer.isWrapped = true

        textView.layer?.addSublayer(layer)
        ghostLayer = layer
        installScrollObserver()
    }

    func hide() {
        ghostLayer?.removeFromSuperlayer()
        ghostLayer = nil
        currentText = nil
        removeScrollObserver()
    }

    func uninstall() {
        hide()
        removeScrollObserver()
        themeCancellable = nil
        controller = nil
    }

    /// A `CATextLayer` draws outside AppKit's drawing pass and keeps the color it was built with, so a visible
    /// suggestion is rebuilt for the new appearance and font.
    private func redrawForThemeChange() {
        guard let currentText else { return }
        show(currentText, at: currentOffset)
    }

    // MARK: - Scroll Observer

    private func installScrollObserver() {
        guard _scrollObserver.withLockUnchecked({ $0 }) == nil else { return }
        guard let scrollView = controller?.scrollView else { return }
        let contentView = scrollView.contentView

        _scrollObserver.withLockUnchecked {
            $0 = NotificationCenter.default.addObserver(
                forName: NSView.boundsDidChangeNotification,
                object: contentView,
                queue: .main
            ) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.repositionGhostLayer()
                }
            }
        }
    }

    private func removeScrollObserver() {
        _scrollObserver.withLockUnchecked {
            if let observer = $0 {
                NotificationCenter.default.removeObserver(observer)
            }
            $0 = nil
        }
    }

    private func repositionGhostLayer() {
        guard let ghostLayer, let controller, let textView = controller.textView else { return }
        guard let rect = textView.layoutManager.rectForOffset(currentOffset) else { return }
        var frame = ghostLayer.frame
        frame.origin = rect.origin
        ghostLayer.frame = frame
    }
}
