//
//  KeptEditsSection.swift
//  TablePro
//

import Combine
import SwiftUI

@MainActor
internal final class KeptEditsModel: ObservableObject {
    @Published var pending: TeamLibraryKeptEdits?
    @Published var failure: AccountActionFailure?
    @Published private(set) var isWorking = false

    let library: TeamLibrary

    init(library: TeamLibrary) {
        self.library = library
    }

    func copy(_ kept: TeamLibraryKeptEdits) async {
        guard !isWorking else { return }
        isWorking = true
        defer { isWorking = false }
        do throws(SavedQueryFailure) {
            try await library.copyKept(kept)
        } catch {
            guard let reason = QueryMoveText.reason(error, isOwner: false) else { return }
            failure = AccountActionFailure(title: String(localized: "Couldn't Copy to My Queries"), message: reason)
        }
    }

    func discard(_ kept: TeamLibraryKeptEdits) async {
        guard !isWorking else { return }
        isWorking = true
        defer { isWorking = false }
        do {
            try await library.discardKept(kept.id)
        } catch {
            failure = AccountActionFailure(
                title: String(localized: "Couldn't Discard the Changes"),
                message: TeamLibraryPublishing.failureText(TeamLibraryFailure(error))
            )
        }
    }
}

// Edits to a vault or a team this account lost. The core keeps them until they are discarded (core ADR 0051).
internal struct KeptEditsSection: View {
    @ObservedObject var model: KeptEditsModel
    @ObservedObject var library: TeamLibrary

    var body: some View {
        ForEach(library.keptEdits) { kept in
            Section {
                ForEach(Array(kept.changes.enumerated()), id: \.offset) { _, change in
                    LabeledContent {
                        Text(verbatim: VaultText.keptKind(change))
                    } label: {
                        Text(verbatim: change.name)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .help(change.name)
                    }
                }
                HStack(spacing: 8) {
                    if library.copiedKeptEdits.contains(kept.id) {
                        Text("Copied to My Queries")
                            .foregroundStyle(.secondary)
                    } else if !kept.copyable.isEmpty {
                        Button(String(localized: "Copy to My Queries")) { Task { await model.copy(kept) } }
                            .accessibilityIdentifier("teams-copy-kept")
                    }
                    VaultWorkIndicator(isWorking: model.isWorking)
                    Spacer()
                    Button(String(localized: "Discard…"), role: .destructive) { model.pending = kept }
                        .accessibilityIdentifier("teams-discard-kept")
                }
                .disabled(model.isWorking)
            } header: {
                Text(verbatim: VaultText.keptTitle(kept))
            } footer: {
                FormFooter { Text(verbatim: VaultText.keptFooter(kept)) }
            }
        }
    }
}

// On the page: over several vaults, each section would ask the same question.
internal struct KeptEditsPresentations: ViewModifier {
    @ObservedObject var model: KeptEditsModel

    func body(content: Content) -> some View {
        content
            .messageAlert($model.pending) { [model] kept in
                let question = VaultText.discarding(kept, isCopied: model.library.copiedKeptEdits.contains(kept.id))
                return .loss(question.title, message: question.message, verb: String(localized: "Discard")) {
                    Task { await model.discard(kept) }
                }
            }
            .errorAlert($model.failure) { $0.presentation }
    }
}
