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

        var hasKeyword: Bool { keyword?.isEmpty == false }
    }

    let title: String
    let lead: String
    let source: Copy
    let target: Copy
    let seen: QueryMoveSeenArg
    let isFolder: Bool
    let notes: [String]

    // Nil once the move no longer asks.
    @MainActor
    init?(_ entry: QueryMoveEntry, names: QueryMoveText.Names) {
        guard case .differs(
            let source, let target, _, let sourceChanged, let targetChanged, let keepsBoth, let newerFields
        ) = entry.state, entry.hasSource else {
            return nil
        }
        let from = names.name(of: entry.from)
        let to = names.name(of: entry.to)
        title = String(format: String(localized: "Which “%@” Do You Want to Keep?"), QueryMoveText.name(of: entry))
        lead = switch (sourceChanged, targetChanged) {
        case (true, true): String(localized: "It was changed in both places while it moved.")
        case (false, false): String(localized: "The two copies aren't the same.")
        default: String(localized: "It was changed in one place while it moved.")
        }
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
        .resizingSheet(width: 640)
    }

    private func content(_ question: QueryMoveQuestion) -> some View {
        DialogScaffold(
            question.title,
            lead: question.lead
        ) {
            VStack(alignment: .leading, spacing: 12) {
                if hasChanged {
                    NoticeLabel(String(localized: "One of them just changed. Check them again."))
                }
                copies(question)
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

    private func copies(_ question: QueryMoveQuestion) -> some View {
        Grid(alignment: .topLeading, horizontalSpacing: 16, verticalSpacing: 6) {
            GridRow {
                ForEach([question.source.place, question.target.place], id: \.self) { place in
                    Text(place)
                        .font(.headline)
                        .accessibilityAddTraits(.isHeader)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            GridRow {
                Text(question.source.name)
                Text(question.target.name)
            }
            if question.source.hasKeyword || question.target.hasKeyword {
                GridRow {
                    keyword(of: question.source)
                    keyword(of: question.target)
                }
                .foregroundStyle(.secondary)
            }
            if !question.isFolder {
                GridRow {
                    code(of: question.source, identifier: "query-move-source")
                    code(of: question.target, identifier: "query-move-target")
                }
            }
        }
    }

    private func keyword(of copy: QueryMoveQuestion.Copy) -> some View {
        Text(
            copy.hasKeyword
                ? String(format: String(localized: "Keyword: %@"), copy.keyword ?? "")
                : String(localized: "No keyword")
        )
    }

    private func code(of copy: QueryMoveQuestion.Copy, identifier: String) -> some View {
        CodeViewer(
            copy.query,
            databaseType: databaseType,
            layout: .preview(maxLines: 12),
            accessibilityIdentifier: identifier
        )
    }
}
