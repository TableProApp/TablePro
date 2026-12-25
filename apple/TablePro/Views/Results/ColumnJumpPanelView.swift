//
//  ColumnJumpPanelView.swift
//  TablePro
//

import AppKit
import SwiftUI

// Jump to Column: Open Quickly over the columns of the result on screen, in the same floating panel.
struct ColumnJumpPanelView: View {
    @StateObject private var viewModel: ColumnJumpViewModel
    private let onCommit: (GridColumnEntry) -> Void

    init(
        entries: [GridColumnEntry],
        initialQuery: String = "",
        cursorColumnIndex: Int? = nil,
        onCommit: @escaping (GridColumnEntry) -> Void
    ) {
        _viewModel = StateObject(wrappedValue: ColumnJumpViewModel(
            entries: entries,
            initialQuery: initialQuery,
            cursorColumnIndex: cursorColumnIndex
        ))
        self.onCommit = onCommit
    }

    var body: some View {
        ColumnJumpPanelContent(viewModel: viewModel, onCommit: onCommit)
    }
}

struct ColumnJumpPanelContent: View {
    @ObservedObject var viewModel: ColumnJumpViewModel
    let onCommit: (GridColumnEntry) -> Void

    var body: some View {
        QuickSwitcherGlassGroup {
            VStack(spacing: 0) {
                inputRow
                Divider()
                results
            }
            .frame(width: QuickSwitcherMetrics.width)
            .quickSwitcherSurface(cornerRadius: QuickSwitcherMetrics.cornerRadius)
        }
        .background {
            WindowAccessor { window in
                (window as? QuickSwitcherPanel)?.keyCommandHandler = handleKeyCommand
            }
        }
    }

    // MARK: - Input

    private var inputRow: some View {
        HStack(spacing: 10) {
            Image(systemName: ObjectKind.column.symbolName)
                .font(.title2)
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)

            QuickSwitcherSearchField(
                text: $viewModel.searchText,
                placeholder: String(localized: "Jump to column…"),
                onMoveUp: { viewModel.moveSelection(by: -1) },
                onMoveDown: { viewModel.moveSelection(by: 1) },
                onSubmit: { commitSelection() },
                accessibilityIdentifier: "column-jump-search-field"
            )
        }
        .padding(.horizontal)
        .padding(.vertical, 12)
    }

    // MARK: - Results

    @ViewBuilder
    private var results: some View {
        if viewModel.matches.isEmpty {
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "No Matching Columns"),
                message: String(format: String(localized: "No column matches “%@”."), viewModel.searchText),
                systemImage: "magnifyingglass"
            )))
            .frame(height: QuickSwitcherMetrics.stateHeight)
        } else {
            ChooserList(
                sections: [ChooserSection(id: "columns", title: nil, items: viewModel.matches)],
                selection: Binding(get: { viewModel.selectedId }, set: { viewModel.selectedId = $0 }),
                accessibilityLabel: String(localized: "Columns"),
                search: viewModel.searchGeneration,
                onCommit: { onCommit($0.entry) },
                row: columnRow
            )
            .accessibilityIdentifier("column-jump-results")
        }
    }

    private func columnRow(_ match: ColumnJumpViewModel.Match) -> some View {
        let entry = match.entry
        return HStack {
            Text(QuickSwitcherRowChrome.highlightedName(entry.name, matchedIndices: match.matchedIndices))
                .lineLimit(1)
                .truncationMode(.middle)

            Spacer(minLength: 8)

            if entry.isHidden {
                Text(String(localized: "Hidden"))
                    .foregroundStyle(.secondary)
            }

            if let typeName = entry.typeName {
                Text(typeName)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel(Text(entry.name))
        .accessibilityValue(Text(accessibilityValue(for: entry)))
    }

    private func accessibilityValue(for entry: GridColumnEntry) -> String {
        var parts: [String] = []
        if let typeName = entry.typeName {
            parts.append(typeName)
        }
        if entry.isHidden {
            parts.append(String(localized: "Hidden"))
        }
        return parts.joined(separator: ", ")
    }

    // MARK: - Keyboard

    private func handleKeyCommand(_ event: NSEvent) -> Bool {
        guard let command = QuickSwitcherKeyCommand.resolve(
            characters: event.charactersIgnoringModifiers ?? "",
            modifiers: event.modifierFlags,
            scopeCount: 0
        ) else { return false }

        switch command {
        case let .moveSelection(offset):
            viewModel.moveSelection(by: offset)
        case .selectScope:
            return false
        case .commit:
            commitSelection()
        }
        return true
    }

    private func commitSelection() {
        guard let entry = viewModel.selectedEntry else { return }
        onCommit(entry)
    }
}

#Preview("Wide result") {
    let entries = (1...40).map { index in
        GridColumnEntry(
            name: "column_\(index)",
            dataIndex: index - 1,
            typeName: index.isMultiple(of: 3) ? "INTEGER" : "VARCHAR(255)",
            position: index,
            isHidden: false
        )
    } + [GridColumnEntry(name: "notes", dataIndex: nil, typeName: nil, position: nil, isHidden: true)]
    let viewModel = ColumnJumpViewModel(entries: entries, initialQuery: "col")
    return ColumnJumpPanelContent(viewModel: viewModel) { _ in }
        .padding(40)
        .background(Color.gray.opacity(0.4))
}
