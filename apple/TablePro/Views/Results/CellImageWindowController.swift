//
//  CellImageWindowController.swift
//  TablePro
//

import AppKit
import Combine
import Quartz
import SwiftUI
import UniformTypeIdentifiers

/// The value window for a cell that holds an image: the picture with zoom, Copy and Quick Look in the toolbar, and its
/// stored form one toolbar segment away. Read-only on purpose: editing a value stays with the popover and the row
/// inspector, which are the two places that can record a change.
@MainActor
internal final class CellImageWindowController: ValueViewerWindowController {
    private var quickLook: CellImageQuickLook?

    @discardableResult
    static func open(
        data: Data,
        format: CellImageFormat,
        sourceKind: CellImageSourceKind,
        columnName: String?,
        subtitle: String? = nil,
        ordersFront: Bool = true
    ) -> CellImageWindowController {
        let modes = CurrentValueSubject<Int, Never>(0)
        let zoom = ImageZoomCommands()
        let controller = CellImageWindowController()
        let quickLook = CellImageQuickLook(data: data, format: format, name: columnName ?? String(localized: "Image"))
        controller.quickLook = quickLook

        let toolbar = modeToolbar(
            identifier: "cell-image-viewer",
            titles: CellImageViewer<EmptyView>.modeTitles(sourceKind),
            selection: modes,
            trailing: [
                .button(identifier: "cell-image-viewer.zoom-out", label: String(localized: "Zoom Out"),
                        symbol: "minus.magnifyingglass", perform: { zoom.send(.zoomOut) }),
                .button(identifier: "cell-image-viewer.zoom-in", label: String(localized: "Zoom In"),
                        symbol: "plus.magnifyingglass", perform: { zoom.send(.zoomIn) }),
                .button(identifier: "cell-image-viewer.actual-size", label: String(localized: "Actual Size"),
                        symbol: "1.magnifyingglass", perform: { zoom.send(.actualSize) }),
                .button(identifier: "cell-image-viewer.fit", label: String(localized: "Zoom to Fit"),
                        symbol: "arrow.up.left.and.down.right.magnifyingglass", perform: { zoom.send(.zoomToFit) }),
                .button(identifier: "cell-image-viewer.copy", label: String(localized: "Copy Image"),
                        symbol: "doc.on.doc", perform: { zoom.send(.copy) }),
                .button(identifier: "cell-image-viewer.quick-look", label: String(localized: "Quick Look"),
                        symbol: "eye", perform: { [weak quickLook] in quickLook?.toggle() }),
            ]
        )

        let window = controller.present(
            identifier: "cell-image-viewer",
            title: columnName ?? String(localized: "Image"),
            subtitle: subtitle,
            autosaveName: "CellImageViewerWindow",
            toolbar: toolbar,
            ordersFront: ordersFront
        ) { dismiss in
            CellImageWindowContent(
                data: data,
                format: format,
                sourceKind: sourceKind,
                modes: modes,
                zoom: zoom,
                onDismiss: dismiss
            )
        }
        quickLook.attach(to: window)
        return controller
    }
}

private struct CellImageWindowContent: View {
    let data: Data
    let format: CellImageFormat
    let sourceKind: CellImageSourceKind
    let modes: CurrentValueSubject<Int, Never>
    let zoom: ImageZoomCommands
    let onDismiss: () -> Void

    @State private var mode: CellImageViewMode = .image

    var body: some View {
        CellImageViewer(
            data: { data },
            format: format,
            sourceKind: sourceKind,
            mode: $mode,
            zoom: zoom
        ) {
            source
        }
        .onReceive(modes) { index in
            mode = index == 0 ? .image : .source
        }
    }

    @ViewBuilder
    private var source: some View {
        switch sourceKind {
        case .markup:
            ValueSourceEditor(
                text: .constant(String(bytes: data, encoding: .utf8) ?? ""),
                isEditable: false
            )
        case .hex:
            HexEditorBody(initialValue: String(data: data, encoding: .isoLatin1), isEditable: false)
        }
    }
}

// Quick Look finds its controller in the responder chain, so this sits right after the window. The image is written
// once to a private temporary folder Quick Look can read, and removed with the window.
@MainActor
final class CellImageQuickLook: NSResponder, QLPreviewPanelDataSource {
    private let data: Data
    private let format: CellImageFormat
    private let name: String
    private var fileURL: URL?
    private var closeObserver: NSObjectProtocol?

    init(data: Data, format: CellImageFormat, name: String) {
        self.data = data
        self.format = format
        self.name = name
        super.init()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        nil
    }

    func attach(to window: NSWindow) {
        nextResponder = window.nextResponder
        window.nextResponder = self
        closeObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification,
            object: window,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.cleanUp() }
        }
    }

    func toggle() {
        guard let panel = QLPreviewPanel.shared() else { return }
        if QLPreviewPanel.sharedPreviewPanelExists(), panel.isVisible {
            panel.orderOut(nil)
        } else {
            panel.makeKeyAndOrderFront(nil)
        }
    }

    override func acceptsPreviewPanelControl(_ panel: QLPreviewPanel!) -> Bool {
        true
    }

    override func beginPreviewPanelControl(_ panel: QLPreviewPanel!) {
        panel.dataSource = self
    }

    override func endPreviewPanelControl(_ panel: QLPreviewPanel!) {
        panel.dataSource = nil
    }

    nonisolated func numberOfPreviewItems(in panel: QLPreviewPanel!) -> Int {
        1
    }

    nonisolated func previewPanel(_ panel: QLPreviewPanel!, previewItemAt index: Int) -> (any QLPreviewItem)! {
        MainActor.assumeIsolated { previewURL() as NSURL? }
    }

    private func previewURL() -> URL? {
        if let fileURL { return fileURL }
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("TablePro-QuickLook", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        let url = folder.appendingPathComponent(Self.fileName(name, format: format))
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try data.write(to: url, options: .atomic)
        } catch {
            return nil
        }
        fileURL = url
        return url
    }

    private func cleanUp() {
        if let closeObserver {
            NotificationCenter.default.removeObserver(closeObserver)
        }
        closeObserver = nil
        if QLPreviewPanel.sharedPreviewPanelExists(), let panel = QLPreviewPanel.shared(), panel.dataSource === self {
            panel.orderOut(nil)
        }
        guard let folder = fileURL?.deletingLastPathComponent() else { return }
        try? FileManager.default.removeItem(at: folder)
        fileURL = nil
    }

    static func fileName(_ name: String, format: CellImageFormat) -> String {
        let base = name.components(separatedBy: CharacterSet(charactersIn: "/:")).joined(separator: "-")
        let fileExtension: String
        switch format {
        case .svg:
            fileExtension = "svg"
        case .raster(let identifier):
            fileExtension = UTType(identifier)?.preferredFilenameExtension ?? "png"
        }
        return (base.isEmpty ? "Image" : base) + "." + fileExtension
    }
}
