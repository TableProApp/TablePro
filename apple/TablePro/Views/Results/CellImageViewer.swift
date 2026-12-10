//
//  CellImageViewer.swift
//  TablePro
//

import SwiftUI

internal enum CellImageViewMode: Hashable {
    case image
    case source
}

/// Which form the segment beside the picture shows, decided by how the cell stores the value rather
/// than by what the value turned out to be. An SVG document held as bytes in a binary column is a
/// blob whose readable form is its dump, and it has to read that way in the popover, the row
/// inspector and the pop-out window alike.
internal enum CellImageSourceKind: Hashable {
    case markup
    case hex

    var label: String {
        switch self {
        case .markup:
            return String(localized: "Source")
        case .hex:
            return String(localized: "Hex")
        }
    }
}

/// A cell whose content is an image, with its stored form one segment away.
///
/// The stored form is the caller's, because it differs by where the value came from: a hex dump for
/// a binary column, the markup for SVG in a text column. Everything else about the two panes is the
/// same wherever this appears, which is what keeps the popover, the row inspector and the value
/// window from drifting apart. The mode switcher sits where its host puts switchers: a popover's
/// heading, a window's toolbar, or over the content in the inspector.
internal struct CellImageViewer<Source: View>: View {
    /// A closure rather than the bytes, so an editable source pane does not copy the whole document
    /// on every keystroke to feed a pane that is not on screen. It is read when the image segment
    /// builds, which is also what makes switching back to it show the edits.
    let data: () -> Data
    let format: CellImageFormat
    let sourceKind: CellImageSourceKind
    @Binding var mode: CellImageViewMode
    var showsPicker = false
    // A new one is another value, which opens on the picture.
    var documentID: AnyHashable?
    var zoom: ImageZoomCommands?
    @ViewBuilder let source: () -> Source

    var body: some View {
        VStack(spacing: 0) {
            if showsPicker {
                HStack {
                    Self.modePicker(mode: $mode, sourceKind: sourceKind)
                    Spacer()
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
            }
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .onChange(of: documentID) { _ in
            mode = .image
        }
    }

    static func modePicker(mode: Binding<CellImageViewMode>, sourceKind: CellImageSourceKind) -> some View {
        Picker(String(localized: "View Mode"), selection: mode) {
            Text(String(localized: "Image")).tag(CellImageViewMode.image)
            Text(sourceKind.label).tag(CellImageViewMode.source)
        }
        .viewSwitcherStyle()
        .labelsHidden()
        .fixedSize()
        .accessibilityIdentifier("image-viewer-mode-picker")
    }

    static func modeTitles(_ sourceKind: CellImageSourceKind) -> [String] {
        [String(localized: "Image"), sourceKind.label]
    }

    @ViewBuilder
    private var content: some View {
        switch mode {
        case .image:
            CellImagePreviewView(data: data(), format: format, zoom: zoom)
        case .source:
            source()
        }
    }
}
