//
//  DiagramZoomToolbar.swift
//  TablePro
//
//  The floating zoom cluster both diagrams share. Extra controls are supplied per diagram.
//

import SwiftUI

struct DiagramZoomToolbar<Extras: View>: View {
    /// Observed here rather than trusted to a parent. The percentage and both buttons' enabled
    /// state are read from it in this body, and the plan diagram holds its viewport as a plain
    /// property, so on a plan every zoom changed the canvas and left the readout on the old
    /// percentage with Zoom In and Zoom Out dimmed as they were. The ER diagram hid it only because
    /// its own toolbar happens to observe the same object and redraws this one along with it.
    @ObservedObject var viewport: DiagramViewportController
    @ViewBuilder let extras: () -> Extras

    init(viewport: DiagramViewportController, @ViewBuilder extras: @escaping () -> Extras = { EmptyView() }) {
        self.viewport = viewport
        self.extras = extras
    }

    var body: some View {
        HStack(spacing: 4) {
            Button(action: viewport.zoomOut) {
                Image(systemName: "minus.magnifyingglass")
                    .iconControlArea()
            }
            .disabled(!viewport.canZoomOut)
            .accessibilityLabel(String(localized: "Zoom Out"))
            .help(String(localized: "Zoom Out"))

            Button(action: viewport.resetZoom) {
                Text(verbatim: zoomPercentage)
                    .font(.system(.caption, design: .monospaced))
                    .frame(width: 40)
                    .foregroundStyle(.secondary)
                    .iconControlArea()
            }
            .buttonStyle(.plain)
            .accessibilityLabel(String(localized: "Reset Zoom"))
            .accessibilityValue(Text(verbatim: zoomPercentage))
            .help(String(localized: "Reset Zoom"))

            Button(action: viewport.zoomIn) {
                Image(systemName: "plus.magnifyingglass")
                    .iconControlArea()
            }
            .disabled(!viewport.canZoomIn)
            .accessibilityLabel(String(localized: "Zoom In"))
            .help(String(localized: "Zoom In"))

            Button(action: viewport.fitToWindow) {
                Image(systemName: "arrow.up.left.and.arrow.down.right")
                    .iconControlArea()
            }
            .accessibilityLabel(String(localized: "Fit to Window"))
            .help(String(localized: "Fit to Window"))

            extras()
        }
        .buttonStyle(.borderless)
        .padding(.horizontal, 10)
        .padding(.vertical, 4)
        .floatingControlsSurface()
    }

    private var zoomPercentage: String {
        "\(Int((viewport.magnification * 100).rounded()))%"
    }
}
