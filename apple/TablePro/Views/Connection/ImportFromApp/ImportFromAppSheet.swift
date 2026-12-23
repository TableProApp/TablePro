//
//  ImportFromAppSheet.swift
//  TablePro
//

import SwiftUI
import TableProImport

struct ImportFromAppSheet: View {
    let onCancel: () -> Void
    let onDone: (ImportOutcome, ImportOrigin) -> Void

    @StateObject private var sources: ForeignSourcePickerModel
    @State private var step: Step = .sourcePicker
    @State private var pendingCollect: PendingCollect?

    private enum Step {
        case sourcePicker
        case loading(sourceName: String)
        case review(ForeignAppRead, ImportOrigin)
        case error(String)
    }

    private struct PendingCollect {
        let id = UUID()
        let importer: any ForeignAppImporter
        let request: ForeignImportRequest
    }

    init(
        sources: @autoclosure @escaping () -> ForeignSourcePickerModel = ForeignSourcePickerModel(),
        onCancel: @escaping () -> Void,
        onDone: @escaping (ImportOutcome, ImportOrigin) -> Void
    ) {
        _sources = StateObject(wrappedValue: sources())
        self.onCancel = onCancel
        self.onDone = onDone
    }

    var body: some View {
        Group {
            switch step {
            case .sourcePicker:
                ImportFromAppSourcePicker(
                    model: sources,
                    onSelect: { importer, request, inventory in
                        beginImport(importer: importer, request: request, inventory: inventory)
                    },
                    onCancel: onCancel
                )

            case .loading(let sourceName):
                loadingView(sourceName: sourceName)

            case .review(let read, let origin):
                ImportReviewStep(
                    title: read.title,
                    banner: read.banner,
                    preview: read.preview,
                    onBack: { step = .sourcePicker },
                    onCancel: onCancel,
                    onFinished: { onDone($0, origin) }
                )

            case .error(let message):
                errorView(message)
            }
        }
        .importSheetFrame()
        .task(id: pendingCollect?.id) {
            guard let pending = pendingCollect else { return }
            await collect(pending)
        }
    }

    private func loadingView(sourceName: String) -> some View {
        StatePane(.loading(PaneState.Loading(
            title: String(format: String(localized: "Reading connections from %@…"), sourceName),
            detail: String(localized: "If macOS asks for your login password, click Always Allow on each prompt."),
            cancel: PaneAction(String(localized: "Cancel"), identifier: "import-app-cancel") { cancelImport() }
        )))
    }

    private func errorView(_ message: String) -> some View {
        StatePane(.failed(PaneState.Failure(
            title: String(localized: "Couldn't Read the Connections"),
            message: message,
            primary: PaneAction(String(localized: "Back"), identifier: "import-app-back") { step = .sourcePicker },
            secondary: [PaneAction(String(localized: "Cancel"), identifier: "import-app-error-cancel") { onCancel() }]
        )))
    }

    // The Keychain note sits under Include Passwords, so Continue goes straight to the read and macOS's own prompts.
    private func beginImport(importer: any ForeignAppImporter, request: ForeignImportRequest, inventory: ForeignAppInventory) {
        start(PendingCollect(importer: importer, request: request))
    }

    private func start(_ pending: PendingCollect) {
        step = .loading(sourceName: pending.importer.displayName)
        pendingCollect = pending
    }

    private func collect(_ pending: PendingCollect) async {
        defer {
            if pendingCollect?.id == pending.id {
                pendingCollect = nil
            }
        }
        do {
            let read = try await ForeignAppImportReader.read(pending.importer, request: pending.request)
            try Task.checkCancellation()
            step = .review(read, pending.importer.importOrigin)
        } catch is CancellationError {
            return
        } catch {
            step = .error(ImportReviewLoader.message(for: error))
        }
    }

    private func cancelImport() {
        pendingCollect = nil
        onCancel()
    }
}
