//
//  HighlightRulesSheet.swift
//  TablePro
//

import SwiftUI

// Every edit applies as it is made, so the grid behind the sheet recolors live and Done only closes.
struct HighlightRulesSheet: View {
    let columns: [String]
    let isPersisted: Bool
    let onChange: ([HighlightRule]) -> Void
    let onDismiss: () -> Void

    // The store every control writes through, seeded once: a presented view does not re-read its presenter's state.
    @State private var rules: [HighlightRule]
    @State private var focusedRuleID: UUID?
    @Environment(\.dismiss) private var dismiss

    private static let rowHeight: CGFloat = 64
    private static let maximumListHeight: CGFloat = 420

    init(
        columns: [String],
        rules: [HighlightRule],
        isPersisted: Bool,
        onChange: @escaping ([HighlightRule]) -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.columns = columns
        self.isPersisted = isPersisted
        self.onChange = onChange
        self.onDismiss = onDismiss
        _rules = State(initialValue: rules)
    }

    private var columnOptions: [HighlightColumnOption] {
        HighlightColumnOption.options(for: columns)
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Highlight Rules"),
            lead: String(localized: "Rules are checked in order. The first match sets the color.")
        ) {
            if rules.isEmpty {
                StatePane(.empty(PaneState.Empty(
                    title: String(localized: "No Highlight Rules"),
                    message: String(localized: "Right-click a cell and choose Highlight to color rows by value."),
                    systemImage: "highlighter"
                )))
                .frame(minHeight: 160)
            } else {
                ruleList
            }
        } auxiliary: {
            Button(String(localized: "Add Rule"), systemImage: "plus", action: addRule)
                .disabled(columns.isEmpty)
                .accessibilityIdentifier("highlight-rules-add")
            if !isPersisted {
                Text("Rules for this query result are not saved.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        } actions: {
            Button(String(localized: "Done"), action: close)
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .accessibilityIdentifier("highlight-rules-done")
        }
        .fittedSheet(minWidth: 540, idealWidth: 600)
        .onExitCommand(perform: close)
        .onDisappear(perform: onDismiss)
    }

    private var ruleList: some View {
        List {
            ForEach(rules) { rule in
                HighlightRuleRow(
                    rule: binding(for: rule),
                    columnOptions: columnOptions,
                    focusedRuleID: $focusedRuleID,
                    canMoveUp: rules.first?.id != rule.id,
                    canMoveDown: rules.last?.id != rule.id,
                    onMoveUp: { move(rule, by: -1) },
                    onMoveDown: { move(rule, by: 1) },
                    onRemove: { remove(rule) },
                    onCancel: close
                )
            }
            .onMove(perform: move)
        }
        .listStyle(.bordered(alternatesRowBackgrounds: false))
        .accessibilityLabel(String(localized: "Highlight Rules"))
        // Shrinks and scrolls in a short window rather than pushing Done off screen.
        .frame(
            minHeight: Self.rowHeight + 8,
            idealHeight: min(CGFloat(rules.count) * Self.rowHeight + 8, Self.maximumListHeight)
        )
    }

    private func binding(for rule: HighlightRule) -> Binding<HighlightRule> {
        Binding(
            get: { rules.first { $0.id == rule.id } ?? rule },
            set: { updated in
                guard let index = rules.firstIndex(where: { $0.id == updated.id }) else { return }
                var next = rules
                next[index] = updated
                commit(next)
            }
        )
    }

    private func commit(_ next: [HighlightRule]) {
        rules = next
        onChange(next)
    }

    private func addRule() {
        guard let first = columnOptions.first else { return }
        let rule = HighlightRule(columnName: first.name, columnOccurrence: first.occurrence)
        commit(rules + [rule])
        focusedRuleID = rule.id
    }

    private func close() {
        dismiss()
    }

    private func remove(_ rule: HighlightRule) {
        commit(rules.filter { $0.id != rule.id })
    }

    private func move(from source: IndexSet, to destination: Int) {
        var next = rules
        next.move(fromOffsets: source, toOffset: destination)
        commit(next)
    }

    private func move(_ rule: HighlightRule, by offset: Int) {
        guard let index = rules.firstIndex(where: { $0.id == rule.id }) else { return }
        let target = index + offset
        guard rules.indices.contains(target) else { return }
        var next = rules
        next.swapAt(index, target)
        commit(next)
    }
}
