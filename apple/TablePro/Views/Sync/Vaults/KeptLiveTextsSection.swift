//
//  KeptLiveTextsSection.swift
//  TablePro
//

import Combine
import SwiftUI
import TableProFFI

@MainActor
internal final class KeptLiveTextsModel: ObservableObject {
    @Published var pending: UnsentLiveTextInfo?
    @Published var failure: AccountActionFailure?
    @Published private(set) var isWorking = false

    let library: TeamLibrary
    private let save: @MainActor (SQLFavorite) async -> Bool

    init(library: TeamLibrary, save: @escaping @MainActor (SQLFavorite) async -> Bool = { await SQLFavoriteManager.shared.addFavorite($0) }) {
        self.library = library
        self.save = save
    }

    // The core keeps the text until the copy is there.
    func copy(_ kept: UnsentLiveTextInfo) async {
        guard !isWorking, let text = kept.text else { return }
        isWorking = true
        defer { isWorking = false }
        guard await save(SQLFavorite(name: Self.title(kept), query: text)) else {
            failure = AccountActionFailure(
                title: String(localized: "Couldn't Copy to My Queries"),
                message: String(localized: "The text is still here.")
            )
            return
        }
        await remove(kept)
    }

    func discard(_ kept: UnsentLiveTextInfo) async {
        guard !isWorking else { return }
        isWorking = true
        defer { isWorking = false }
        await remove(kept)
    }

    private func remove(_ kept: UnsentLiveTextInfo) async {
        do {
            try await library.discardLiveText(kept)
        } catch {
            failure = AccountActionFailure(
                title: String(localized: "Couldn't Discard the Text"),
                message: TeamLibraryPublishing.failureText(TeamLibraryFailure(error))
            )
        }
    }

    static func reason(_ blocked: LiveTextBlockInfo) -> String {
        switch blocked {
        case .vaultLost:
            String(localized: "You no longer have access to the vault.")
        case .readOnly:
            String(localized: "You can no longer change queries in the vault.")
        case .turnedOff:
            String(localized: "The vault doesn't take changes right now.")
        case .queryDeleted:
            String(localized: "The query was deleted.")
        }
    }

    // The query's name may be gone with the vault.
    static func title(_ kept: UnsentLiveTextInfo) -> String {
        guard let text = kept.text else { return String(localized: "Written by a newer TablePro") }
        let line = text.split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .first { !$0.isEmpty }
        return line.map { String($0.prefix(80)) } ?? String(localized: "Empty query")
    }
}

// Text typed while editing together that never reached the others and can't any more (core ADR 0164).
internal struct KeptLiveTextsSection: View {
    @ObservedObject var model: KeptLiveTextsModel
    @ObservedObject var library: TeamLibrary

    var body: some View {
        if !library.keptLiveTexts.isEmpty {
            Section {
                ForEach(library.keptLiveTexts, id: \.self) { kept in
                    LabeledContent {
                        HStack(spacing: 8) {
                            if kept.text != nil {
                                Button(String(localized: "Move to My Queries")) { Task { await model.copy(kept) } }
                                    .accessibilityIdentifier("teams-copy-live-text")
                            }
                            Button(String(localized: "Discard…"), role: .destructive) { model.pending = kept }
                                .accessibilityIdentifier("teams-discard-live-text")
                        }
                        .disabled(model.isWorking)
                    } label: {
                        Text(verbatim: KeptLiveTextsModel.title(kept))
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .help(kept.text ?? "")
                        if let blocked = kept.blocked {
                            Text(verbatim: KeptLiveTextsModel.reason(blocked))
                        }
                    }
                }
            } header: {
                Text("Typed Together, Not Sent")
            } footer: {
                FormFooter {
                    Text("What you typed here never reached the others. This Mac keeps it until you move or discard it.")
                }
            }
        }
    }
}

internal struct KeptLiveTextsPresentations: ViewModifier {
    @ObservedObject var model: KeptLiveTextsModel

    func body(content: Content) -> some View {
        content
            .messageAlert($model.pending) { [model] kept in
                .loss(
                    String(localized: "Discard This Text?"),
                    message: String(localized: "Nobody else has it."),
                    verb: String(localized: "Discard")
                ) {
                    Task { await model.discard(kept) }
                }
            }
            .errorAlert($model.failure) { $0.presentation }
    }
}
