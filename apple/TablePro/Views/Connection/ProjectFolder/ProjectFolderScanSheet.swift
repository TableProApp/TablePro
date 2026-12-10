//
//  ProjectFolderScanSheet.swift
//  TablePro
//

import SwiftUI

struct ProjectFolderScanSheet: View {
    let rootURL: URL
    let onSelect: (ParsedConnectionURL) -> Void
    let onChooseAnotherFolder: () -> Void

    @State private var step: Step = .scanning
    @State private var selection: UUID?
    @Environment(\.dismiss) private var dismiss

    private enum Step {
        case scanning
        case results([ScannedConnectionCandidate])
        case empty
        case error(String)
    }

    var body: some View {
        DialogScaffold(
            String(format: String(localized: "Connections in “%@”"), projectName),
            lead: String(localized: "Choose the settings to open in a new connection.")
        ) {
            content
        } auxiliary: {
            Button(String(localized: "Choose Another Folder…")) {
                dismiss()
                onChooseAnotherFolder()
            }
            .secondaryActionStyle()
        } actions: {
            DialogButtons(
                primary: DialogAction(
                    String(localized: "Continue"),
                    isEnabled: selectedCandidate != nil,
                    identifier: "project-folder-continue",
                    perform: submit
                ),
                cancel: DialogAction(String(localized: "Cancel")) { dismiss() }
            )
        }
        .fittedSheet(minWidth: 480, idealWidth: 560, minHeight: 280, idealHeight: 380)
        .task(id: rootURL) {
            await runScan()
        }
    }

    private var projectName: String {
        rootURL.lastPathComponent
    }

    @ViewBuilder
    private var content: some View {
        switch step {
        case .scanning:
            StatePane(.loading(PaneState.Loading(title: String(localized: "Looking for database settings…"))))
        case .results(let candidates):
            VStack(alignment: .leading, spacing: 6) {
                ProjectFolderCandidateList(
                    candidates: candidates,
                    projectRoot: rootURL,
                    selection: $selection
                )
                ProjectFolderScanNotes(notes: selectedCandidate.map(Self.notes) ?? [])
            }
        case .empty:
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "No Database Settings Found"),
                message: String(localized: "TablePro looked for .env files, framework configs and Docker Compose files in this folder."),
                systemImage: "folder.badge.questionmark",
                primary: PaneAction(String(localized: "Choose Another Folder…"), identifier: "project-folder-empty-choose") {
                    dismiss()
                    onChooseAnotherFolder()
                }
            )))
        case .error(let message):
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Read the Folder"),
                message: message,
                primary: PaneAction(String(localized: "Choose Another Folder…"), identifier: "project-folder-error-choose") {
                    dismiss()
                    onChooseAnotherFolder()
                }
            )))
        }
    }

    private static func notes(for candidate: ScannedConnectionCandidate) -> [String] {
        var notes = candidate.warnings
        if candidate.placeholderSuspected {
            notes.insert(String(localized: "Looks like a placeholder value"), at: 0)
        }
        return notes
    }

    private var selectedCandidate: ScannedConnectionCandidate? {
        guard case .results(let candidates) = step, let selection else {
            return nil
        }
        return candidates.first { $0.id == selection }
    }

    private func submit() {
        guard let candidate = selectedCandidate else {
            return
        }
        dismiss()
        onSelect(candidate.parsedURL)
    }

    private func runScan() async {
        step = .scanning
        selection = nil
        let url = rootURL
        let scan = Task.detached(priority: .userInitiated) {
            ProjectFolderScanner.scan(rootURL: url)
        }
        // Closing the sheet or picking another folder stops the scan instead of leaving it running.
        let result = await withTaskCancellationHandler {
            await scan.value
        } onCancel: {
            scan.cancel()
        }
        guard !Task.isCancelled else { return }
        switch result {
        case .success(let scan):
            step = scan.candidates.isEmpty ? .empty : .results(scan.candidates)
            selection = scan.candidates.first?.id
        case .failure(let error):
            step = .error(error.localizedDescription)
        }
    }
}

internal struct ProjectFolderScanNotes: View {
    let notes: [String]

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(notes.indices, id: \.self) { index in
                Text(verbatim: notes[index])
            }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }
}
