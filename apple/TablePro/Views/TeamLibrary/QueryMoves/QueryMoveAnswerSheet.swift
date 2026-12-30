//
//  QueryMoveAnswerSheet.swift
//  TablePro
//

import SwiftUI
import TableProFFI

internal struct QueryMoveQuestion: Equatable {
    struct Copy: Equatable {
        let place: String
        let name: String
        let keyword: String?
        let query: String
    }

    let title: String
    let source: Copy
    let target: Copy
    let seen: QueryMoveSeenArg
    let isFolder: Bool
    let notes: [String]

    // Nil once the move no longer asks.
    @MainActor
    init?(_ entry: QueryMoveEntry, names: QueryMoveText.Names) {
        guard case .differs(let source, let target, _, _, _, let keepsBoth, let newerFields) = entry.state, entry.hasSource else {
            return nil
        }
        let from = names.name(of: entry.from)
        let to = names.name(of: entry.to)
        title = String(format: String(localized: "Which “%@” Do You Want to Keep?"), QueryMoveText.name(of: entry))
        self.source = Self.copy(source, in: from)
        self.target = Self.copy(target, in: to)
        seen = QueryMoveSeenArg(source: source.digest, target: target.digest)
        isFolder = entry.item.kind == .folder
        notes = [
            keepsBoth
                ? String(format: String(localized: "If you keep the one in %1$@, %2$@ keeps its copy too."), from, to)
                : nil,
            newerFields
                ? String(localized: "A newer version of TablePro added details that My Queries can't hold.")
                : nil
        ].compactMap { $0 }
    }

    private static func copy(_ copy: QueryCopyInfo, in place: String) -> Copy {
        Copy(place: place, name: copy.name, keyword: copy.keyword, query: copy.query)
    }
}

// One item that changed in one place while it moved to the other.
internal struct QueryMoveAnswerSheet: View {
    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var library = TeamLibrary.shared
    @State private var isAnswering = false
    @State private var hasChanged = false

    let entry: QueryMoveEntry
    let databaseType: DatabaseType

    init(entry: QueryMoveEntry, databaseType: DatabaseType) {
        self.entry = entry
        self.databaseType = databaseType
    }

    private var question: QueryMoveQuestion? {
        library.moves.entries.first { $0.id == entry.id }.flatMap { QueryMoveQuestion($0, names: .live) }
    }

    var body: some View {
        Group {
            if let question {
                content(question)
            } else {
                Color.clear.onAppear { dismiss() }
            }
        }
        .fittedSheet(minWidth: 560, idealWidth: 720, minHeight: 320, idealHeight: 460)
    }

    private func content(_ question: QueryMoveQuestion) -> some View {
        DialogScaffold(
            question.title,
            lead: String(localized: "It was changed in one place while it moved.")
        ) {
            VStack(alignment: .leading, spacing: 12) {
                if hasChanged {
                    NoticeLabel(String(localized: "One of them just changed. Check them again."))
                }
                HStack(alignment: .top, spacing: 16) {
                    copyColumn(question.source, isFolder: question.isFolder, identifier: "query-move-source")
                    copyColumn(question.target, isFolder: question.isFolder, identifier: "query-move-target")
                }
                ForEach(question.notes, id: \.self) { note in
                    Text(note)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        } actions: {
            Button(String(localized: "Decide Later")) { dismiss() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            keepButton(.source, place: question.source.place, seen: question.seen)
                .accessibilityIdentifier("query-move-keep-source")
            keepButton(.target, place: question.target.place, seen: question.seen)
                .accessibilityIdentifier("query-move-keep-target")
        }
    }

    // Neither takes Return: each one deletes the other version.
    private func keepButton(_ copy: QueryMoveKeepTag, place: String, seen: QueryMoveSeenArg) -> some View {
        Button(String(format: String(localized: "Keep in %@"), place)) {
            isAnswering = true
            Task {
                let isSettled = await QueryMoveFlow.shared.answer(entry, seen: seen, keeping: copy, window: nil)
                isAnswering = false
                hasChanged = !isSettled
                if isSettled { dismiss() }
            }
        }
        .secondaryActionStyle()
        .disabled(isAnswering)
    }

    private func copyColumn(_ copy: QueryMoveQuestion.Copy, isFolder: Bool, identifier: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(copy.place)
                .font(.headline)
                .accessibilityAddTraits(.isHeader)
            Text(copy.name)
            if let keyword = copy.keyword, !keyword.isEmpty {
                Text(String(format: String(localized: "Keyword: %@"), keyword))
                    .foregroundStyle(.secondary)
            }
            if !isFolder {
                CodeViewer(
                    copy.query,
                    databaseType: databaseType,
                    layout: .preview(maxLines: 12),
                    accessibilityIdentifier: identifier
                )
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }
}
