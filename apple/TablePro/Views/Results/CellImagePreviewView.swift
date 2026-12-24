//
//  CellImagePreviewView.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI

internal enum ImageZoomCommand: Equatable {
    case zoomIn
    case zoomOut
    case actualSize
    case zoomToFit
    case copy
}

// The value window's toolbar drives the picture; the popover and the inspector show it fitted, with Copy in the footer.
internal typealias ImageZoomCommands = PassthroughSubject<ImageZoomCommand, Never>

// The rendered face of a cell that holds an image, shared by the grid popover, the row inspector
// and the value window.
internal struct CellImagePreviewView: View {
    let data: Data
    let format: CellImageFormat
    var zoom: ImageZoomCommands?

    @State private var render: CellImageRender?

    var body: some View {
        VStack(spacing: 0) {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            footer
        }
        .onReceive(zoom ?? ImageZoomCommands()) { command in
            if command == .copy { copyImage() }
        }
        .task(id: data) {
            render = nil
            render = await CellImageRenderer.render(data, format: format)
        }
    }

    @ViewBuilder
    private var content: some View {
        switch render {
        case .none:
            ProgressView()
                .controlSize(.small)
        case .rendered(let image, _) where zoom != nil:
            ZoomableImageView(image: image, commands: zoom ?? ImageZoomCommands())
                .accessibilityElement()
                .accessibilityLabel(String(localized: "Image preview"))
        case .rendered(let image, _):
            CheckerboardBackground()
                .overlay {
                    Image(nsImage: image)
                        .resizable()
                        .interpolation(.high)
                        .antialiased(true)
                        .scaledToFit()
                        .padding(8)
                }
                .accessibilityElement()
                .accessibilityLabel(String(localized: "Image preview"))
        case .tooLarge(let byteCount):
            UnavailableStateView {
                Label(String(localized: "Too Large to Preview"), systemImage: "photo")
            } description: {
                Text(String(
                    format: String(localized: "This value is %@. The source is still readable."),
                    byteCount.formatted(.byteCount(style: .file))
                ))
            }
        case .failed:
            UnavailableStateView {
                Label(String(localized: "Couldn't Show This Image"), systemImage: "exclamationmark.triangle")
            } description: {
                Text(String(
                    format: String(localized: "The value reads as %@, but drawing it did not finish."),
                    format.displayName
                ))
            }
        }
    }

    private var footer: some View {
        HStack(spacing: 6) {
            Text(format.displayName)
                .font(.caption)
                .foregroundStyle(.secondary)

            if case .rendered(_, let pixelSize) = render, let pixelSize {
                Text("\(Int(pixelSize.width)) × \(Int(pixelSize.height))")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            Spacer()

            if zoom == nil {
                Button(String(localized: "Copy Image")) { copyImage() }
                    .disabled(renderedImage == nil)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    private var renderedImage: NSImage? {
        guard case .rendered(let image, _) = render else { return nil }
        return image
    }

    private func copyImage() {
        guard let image = renderedImage else { return }
        ClipboardService.shared.writeImage(image)
    }
}

// Transparency has to be visible rather than guessed at, and a flat backing turns a transparent
// logo into whichever colour the theme happens to use.
private struct CheckerboardBackground: View {
    private let squareSize: CGFloat = 8

    var body: some View {
        Canvas { context, size in
            context.fill(Path(CGRect(origin: .zero, size: size)), with: .color(Color(nsColor: .textBackgroundColor)))
            let columns = Int((size.width / squareSize).rounded(.up))
            let rows = Int((size.height / squareSize).rounded(.up))
            for row in 0..<max(rows, 0) {
                for column in 0..<max(columns, 0) where (row + column).isMultiple(of: 2) {
                    let rect = CGRect(
                        x: CGFloat(column) * squareSize,
                        y: CGFloat(row) * squareSize,
                        width: squareSize,
                        height: squareSize
                    )
                    context.fill(Path(rect), with: .color(Color(nsColor: .quaternaryLabelColor)))
                }
            }
        }
        .drawingGroup()
    }
}

// AppKit's magnifying scroll view, the zoom Preview has: pinch, the toolbar's zoom commands, and a picture that opens
// fitted to the window.
private struct ZoomableImageView: NSViewRepresentable {
    let image: NSImage
    let commands: ImageZoomCommands

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = FittingScrollView()
        scrollView.contentView = CenteringClipView()
        scrollView.allowsMagnification = true
        scrollView.minMagnification = 0.05
        scrollView.maxMagnification = 16
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.drawsBackground = false
        let imageView = NSImageView(image: image)
        imageView.imageScaling = .scaleNone
        imageView.frame = NSRect(origin: .zero, size: image.size)
        scrollView.documentView = imageView
        context.coordinator.scrollView = scrollView
        context.coordinator.subscription = commands.sink { [weak coordinator = context.coordinator] command in
            coordinator?.perform(command)
        }
        // Fitted once the view has a size: before its first layout the scroll view is zero by zero.
        scrollView.onFirstLayout = { [weak coordinator = context.coordinator] in
            coordinator?.perform(.zoomToFit)
        }
        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let imageView = scrollView.documentView as? NSImageView, imageView.image !== image else { return }
        imageView.image = image
        imageView.frame = NSRect(origin: .zero, size: image.size)
        context.coordinator.perform(.zoomToFit)
    }

    @MainActor
    final class Coordinator {
        weak var scrollView: NSScrollView?
        var subscription: AnyCancellable?

        func perform(_ command: ImageZoomCommand) {
            guard let scrollView, let document = scrollView.documentView else { return }
            let center = NSPoint(x: document.bounds.midX, y: document.bounds.midY)
            switch command {
            case .zoomIn:
                scrollView.setMagnification(scrollView.magnification * 1.5, centeredAt: center)
            case .zoomOut:
                scrollView.setMagnification(scrollView.magnification / 1.5, centeredAt: center)
            case .actualSize:
                scrollView.setMagnification(1, centeredAt: center)
            case .zoomToFit:
                // Never past actual size: a small icon stays sharp instead of filling the window.
                let fitted = min(1, Self.fit(document.bounds.size, in: scrollView.contentSize))
                scrollView.setMagnification(max(scrollView.minMagnification, fitted), centeredAt: center)
            case .copy:
                break
            }
        }

        static func fit(_ size: NSSize, in bounds: NSSize) -> CGFloat {
            guard size.width > 0, size.height > 0 else { return 1 }
            return min(bounds.width / size.width, bounds.height / size.height)
        }
    }
}

private final class FittingScrollView: NSScrollView {
    var onFirstLayout: (() -> Void)?

    override func layout() {
        super.layout()
        guard let onFirstLayout, contentSize.width > 0, contentSize.height > 0 else { return }
        self.onFirstLayout = nil
        onFirstLayout()
    }
}

// A picture smaller than the window sits in its middle, as Preview shows it, rather than at the bottom-left corner.
private final class CenteringClipView: NSClipView {
    override func constrainBoundsRect(_ proposedBounds: NSRect) -> NSRect {
        var rect = super.constrainBoundsRect(proposedBounds)
        guard let document = documentView else { return rect }
        if rect.width > document.frame.width {
            rect.origin.x = (document.frame.width - rect.width) / 2
        }
        if rect.height > document.frame.height {
            rect.origin.y = (document.frame.height - rect.height) / 2
        }
        return rect
    }
}
