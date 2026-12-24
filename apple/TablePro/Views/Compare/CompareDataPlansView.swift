//
//  CompareDataPlansView.swift
//  TablePro
//
//  The tables a data comparison can walk, and the counts it found.
//
//  A plan starts excluded on purpose. A first Compare that opted every table in
//  would stream every row of every table before the user had chosen anything, so
//  the list says why it is empty rather than looking broken.
//
//  Search and grouping are the session's, not this view's: the same toolbar
//  controls drive both modes, so they have to mean the same thing in both.
//

import SwiftUI

internal struct CompareDataPlansView: View {
    @ObservedObject internal var session: CompareSyncSession
    internal let actions: CompareResultsActions

    @State private var sortOrder = [KeyPathComparator(\CompareDataPlanRow.tableName)]

    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiateWithoutColor

    internal var body: some View {
        VStack(spacing: 0) {
            CompareMessageBanner(session: session, actions: actions)
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private var content: some View {
        if session.dataPlans.isEmpty {
            emptyState
        } else {
            planList
        }
    }

    // MARK: - List

    private var planList: some View {
        let visible = CompareDataPlanGrouping.matching(session.dataPlans, searchText: session.searchText)
        return VStack(spacing: 0) {
            selectionHeader
            Divider()
            if visible.isEmpty {
                UnavailableStateView.search(text: session.searchText)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                plansTable(visible)
            }
        }
    }

    @ViewBuilder
    private func plansTable(_ visible: [DataComparePlan]) -> some View {
        let groups = CompareDataPlanGrouping.groups(
            from: visible, grouping: session.grouping, sortedUsing: sortOrder
        )
        let flatRows = CompareDataPlanGrouping.rows(from: visible, sortedUsing: sortOrder)

if #available(macOS 14.0, *) {
            Table(of: CompareDataPlanRow.self, selection: $session.selectedPlanId, sortOrder: $sortOrder) {
                planColumns
            } rows: {
                if session.grouping == .none {
                    ForEach(flatRows) { row in
                        SwiftUI.TableRow(row)
                    }
                } else {
                    ForEach(groups) { group in
                        DisclosureTableRow(group.header) {
                            ForEach(group.rows) { row in
                                SwiftUI.TableRow(row)
                            }
                        }
                    }
                }
            }
            .accessibilityLabel(String(localized: "Tables"))
            .contextMenu(forSelectionType: CompareDataPlanRow.ID.self) { selection in
                planCommands(for: selection, groups: groups)
            }
        } else {
            Table(of: CompareDataPlanRow.self, selection: $session.selectedPlanId, sortOrder: $sortOrder) {
                planColumns
            } rows: {
                /// A group reads as its header followed by its rows; what macOS 13 gives up is
                /// collapsing it.
                ForEach(session.grouping == .none ? flatRows : groups.flatMap { [$0.header] + $0.rows }) { row in
                    SwiftUI.TableRow(row)
                }
            }
            .accessibilityLabel(String(localized: "Tables"))
            .contextMenu(forSelectionType: CompareDataPlanRow.ID.self) { selection in
                planCommands(for: selection, groups: groups)
            }
        }
    }

    @TableColumnBuilder<CompareDataPlanRow, KeyPathComparator<CompareDataPlanRow>>
    private var planColumns: some TableColumnContent<CompareDataPlanRow, KeyPathComparator<CompareDataPlanRow>> {
        TableColumn("Include") { row in
            includeCell(row)
        }
        .width(min: 56, ideal: 64)

        TableColumn("Table", value: \.tableName) { row in
            Text(row.tableName)
                .fontWeight(row.isGroup ? .semibold : .regular)
                .lineLimit(1)
                .truncationMode(.middle)
                .help(row.tableName)
        }

        TableColumn("Key") { row in
            keyCell(row)
        }

        TableColumn("Scope") { row in
            if let plan = row.plan {
                Text(Self.scopeDescription(plan.scope))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }

        TableColumn("Insert") { row in
            countCell(row.insertCount, kind: .insert)
        }

        TableColumn("Update") { row in
            countCell(row.updateCount, kind: .update)
        }

        TableColumn("Delete") { row in
            countCell(row.deleteCount, kind: .delete)
        }

        TableColumn("Same") { row in
            countCell(row.identicalCount, kind: .identical)
        }
    }

    @ViewBuilder
    private func planCommands(for selection: Set<String>, groups: [CompareDataPlanGroup]) -> some View {
        let selected = Set(CompareDataPlanGrouping.planIds(in: selection, groups: groups))
        let comparable = session.dataPlans
            .filter { selected.contains($0.id) && $0.isComparable }
            .map { $0.id }
        if !comparable.isEmpty {
            Button("Include") {
                setEnabled(true, forIds: comparable)
            }
            Button("Exclude") {
                setEnabled(false, forIds: comparable)
            }
            Divider()
        }
        Button("Include Every Table") {
            session.setAllPlansEnabled(true)
        }
        Button("Exclude Every Table") {
            session.setAllPlansEnabled(false)
        }
    }

    // MARK: - Header

    private var selectionHeader: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                Text(selectionSummary)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                Spacer(minLength: 0)
                Menu(String(localized: "Select")) {
                    Button("All") {
                        session.setAllPlansEnabled(true)
                    }
                    Button("None") {
                        session.setAllPlansEnabled(false)
                    }
                }
                .fixedSize()
                .accessibilityIdentifier("compare.plans.select")
            }
            if enabledPlanCount == 0 {
                Text("Tables start out of the comparison so a first run cannot stream every row.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .paneBarBackground()
    }

    private var enabledPlanCount: Int {
        session.dataPlans.filter { $0.isEnabled }.count
    }

    /// A total of one has to read "of 1 table". The counted noun follows the second argument, which
    /// a plural variation on the format string cannot reach, so the sentence carries its own
    /// singular the way the app's other counted confirmations do.
    private var selectionSummary: String {
        let total = session.dataPlans.count
        guard total != 1 else {
            return String(format: String(localized: "%d of 1 table will be compared."), enabledPlanCount)
        }
        return String.localizedStringWithFormat(
            String(localized: "%1$d of %2$d tables will be compared."),
            enabledPlanCount, total
        )
    }

    // MARK: - Cells

    /// A group is three-valued: some of its tables in, some out. macOS has no mixed state for a
    /// `Toggle`, so a plain `Bool` would render "five of six" exactly like "none".
    @ViewBuilder
    private func includeCell(_ row: CompareDataPlanRow) -> some View {
        switch row.kind {
        case .group(let memberIds):
            if !memberIds.isEmpty {
                TristateCheckbox(
                    state: groupInclusionState(memberIds),
                    accessibilityLabel: String(localized: "Include every table in this group"),
                    accessibilityValue: groupInclusionValue(memberIds)
                ) {
                    setEnabled(groupInclusionState(memberIds) != .checked, forIds: memberIds)
                }
                .accessibilityIdentifier("compare.plans.includeGroup.\(row.id)")
            }
        case .plan(let plan):
            Toggle(String(localized: "Include this table in the comparison"), isOn: enabledBinding(plan))
                .labelsHidden()
                .toggleStyle(.checkbox)
                .disabled(!plan.isComparable || !session.canChangeSetup)
                .help(plan.unavailableReason ?? String(localized: "Include this table in the comparison"))
                .accessibilityIdentifier("compare.plans.include.\(plan.id)")
        }
    }

    @ViewBuilder
    private func keyCell(_ row: CompareDataPlanRow) -> some View {
        if let plan = row.plan {
            planKeyCell(plan)
        }
    }

    @ViewBuilder
    private func planKeyCell(_ plan: DataComparePlan) -> some View {
        if let reason = plan.unavailableReason ?? plan.comparisonFailure {
            Label {
                Text(reason)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            } icon: {
                Image(systemName: "exclamationmark.triangle.fill")
                    .selectionAwareTint(differentiateWithoutColor ? .primary : CompareStatusStyle.warning)
            }
            .help(reason)
        } else {
            Text(plan.keyColumns.joined(separator: ", "))
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .help(plan.keyColumns.joined(separator: ", "))
        }
    }

    /// A table that has not been compared shows nothing rather than a zero: no difference found
    /// and no comparison run are not the same answer.
    @ViewBuilder
    private func countCell(_ value: Int?, kind: RowDiffKind) -> some View {
        if let value {
            Text(value, format: .number)
                .monospacedDigit()
                .selectionAwareTint(countTint(value, kind: kind))
        }
    }

    private func countTint(_ value: Int, kind: RowDiffKind) -> Color {
        guard value > 0 else { return .secondary }
        guard !differentiateWithoutColor else { return .primary }
        return CompareStatusStyle.textTint(for: kind)
    }

    static func scopeDescription(_ scope: DataTableScope) -> String {
        switch (scope.hasFilter, scope.rowLimit) {
        case (false, nil):
            return String(localized: "All Rows")
        case (true, nil):
            return String(localized: "Filtered")
        case (false, let limit?):
            return String(format: String(localized: "First %@"), limit.formatted())
        case (true, let limit?):
            return String(format: String(localized: "Filtered, first %@"), limit.formatted())
        }
    }

    // MARK: - Inclusion

    private func enabledBinding(_ plan: DataComparePlan) -> Binding<Bool> {
        Binding(
            get: { plan.isEnabled },
            set: { session.setPlanEnabled($0, for: plan.id) }
        )
    }

    private func setEnabled(_ enabled: Bool, forIds ids: [String]) {
        for id in ids {
            session.setPlanEnabled(enabled, for: id)
        }
    }

    private func enabledMemberCount(_ memberIds: [String]) -> Int {
        let enabled = Set(session.dataPlans.filter { $0.isEnabled }.map { $0.id })
        return memberIds.filter { enabled.contains($0) }.count
    }

    private func groupInclusionState(_ memberIds: [String]) -> TristateCheckbox.State {
        let enabled = enabledMemberCount(memberIds)
        guard enabled > 0 else { return .unchecked }
        return enabled == memberIds.count ? .checked : .mixed
    }

    private func groupInclusionValue(_ memberIds: [String]) -> String {
        String(
            format: String(localized: "%1$d of %2$d included"),
            enabledMemberCount(memberIds), memberIds.count
        )
    }

    // MARK: - Empty state

    /// The table list is metadata, so it loads as soon as there is a pair to load it for rather
    /// than costing a Compare of its own. This state is what is left: no pair yet, the list on its
    /// way, or a pair with nothing in common.
    private var emptyState: some View {
        UnavailableStateView {
            Label(emptyTitle, systemImage: "tablecells")
        } description: {
            Text(emptyDescription)
        } actions: {
            if session.compareDisabledReason == nil, !session.isBusy {
                Button("Reload Tables", action: actions.compare)
                    .accessibilityIdentifier("compare.plans.compare")
            }
        }
    }

    private var emptyTitle: String {
        guard session.compareDisabledReason == nil else { return String(localized: "No Tables Yet") }
        if session.isBusy { return String(localized: "Reading Tables") }
        if session.unreadableTableCount > 0 { return String(localized: "Tables Could Not Be Read") }
        return session.hasLoadedDataPlans
            ? String(localized: "No Tables in Common")
            : String(localized: "No Tables Yet")
    }

    /// Why Compare is unavailable beats a generic invitation to press it, which is what the HIG asks
    /// for when a command cannot be carried out. "Nothing in common" is claimed only once the list
    /// has actually been read, because an empty list before that says nothing about either side.
    private var emptyDescription: String {
        if let reason = session.compareDisabledReason { return reason }
        if session.isBusy { return String(localized: "Listing the tables both sides share.") }
        if session.unreadableTableCount > 0 {
            return String(
                format: String(localized: "%d could not be read, so no pair could be made."),
                session.unreadableTableCount
            )
        }
        return session.hasLoadedDataPlans
            ? String(localized: "The source and the target have no table of the same name.")
            : String(localized: "Reload lists the tables both sides share.")
    }
}
