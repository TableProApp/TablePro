//
//  CodeTextZoom.swift
//  TablePro
//

import AppKit
import SwiftUI

// The one stored size for read-only code outside the SQL editor: DDL, object source, raw plans, triggers and
// Compare scripts.
enum CodeTextSize {
    static let key = "structureCodeFontSize"
    static let defaultSize = 13.0
    static let range: ClosedRange<Double> = 10 ... 24

    // Nil at either end of the range, so the menu item dims instead of falling through to the editor's size.
    static func zoomed(_ size: Double, by delta: Double) -> Double? {
        let target = min(max(size + delta, range.lowerBound), range.upperBound)
        return target == size ? nil : target
    }
}

// View > Zoom In and Zoom Out reach code the reader clicked into: this view sits between the text view and the
// window on the responder chain, the way a focused diagram's scroll view does.
struct CodeTextZoomContainer<Content: View>: NSViewRepresentable {
    @Binding var size: Double
    let content: Content

    init(size: Binding<Double>, @ViewBuilder content: () -> Content) {
        _size = size
        self.content = content()
    }

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeNSView(context: Context) -> CodeTextZoomView {
        let view = CodeTextZoomView()
        let host = NSHostingView(rootView: content)
        host.sizingOptions = []
        host.frame = view.bounds
        host.autoresizingMask = [.width, .height]
        view.addSubview(host)
        context.coordinator.host = host
        update(view)
        return view
    }

    func updateNSView(_ view: CodeTextZoomView, context: Context) {
        context.coordinator.host?.rootView = content
        update(view)
    }

    private func update(_ view: CodeTextZoomView) {
        let size = $size
        view.zoomedSize = { delta in CodeTextSize.zoomed(size.wrappedValue, by: delta) }
        view.applySize = { size.wrappedValue = $0 }
    }

    @MainActor
    final class Coordinator {
        var host: NSHostingView<Content>?
    }
}

final class CodeTextZoomView: NSView, ZoomCommandResponding, NSMenuItemValidation {
    var zoomedSize: ((Double) -> Double?)?
    var applySize: ((Double) -> Void)?

    @objc func zoomIn(_ sender: Any?) {
        zoom(by: 1)
    }

    @objc func zoomOut(_ sender: Any?) {
        zoom(by: -1)
    }

    private func zoom(by delta: Double) {
        guard let size = zoomedSize?(delta) else { return }
        applySize?(size)
    }

    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        switch menuItem.action {
        case #selector(zoomIn(_:)):
            return zoomedSize?(1) != nil
        case #selector(zoomOut(_:)):
            return zoomedSize?(-1) != nil
        default:
            return true
        }
    }
}
