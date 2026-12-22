//
//  CopyObjectsReviewView.swift
//  TablePro
//
//  The second step: what will run, before it runs.
//
//  The DDL is shown verbatim. The rows are shown as the query each table will
//  walk and the count it expects, because the INSERTs do not exist yet and
//  never all exist at once.
//

import SwiftUI

internal struct CopyObjectsReviewView: View {
    @ObservedObject internal var session: ObjectCopySession

    internal var body: some View {
        if let plan = session.plan {
            HSplitView {
                summary(plan)
                    .frame(minWidth: 260, idealWidth: 300)
                script(plan)
                    .frame(minWidth: 320)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            VStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Reading both databases…")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    // MARK: - Summary

    private func summary(_ plan: ObjectCopyPlan) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                headline(plan)
                // By position: two tables spelled é two ways give two warnings String equates.
                ForEach(Array(plan.warnings.enumerated()), id: \.offset) { _, warning in
                    NoticeLabel(warning, severity: .warning)
                        .font(.callout)
                }
                rowPlan(plan)
                conversions(plan)
                notes(plan)
                skipped(plan)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding([.vertical, .trailing], 16)
        }
    }

    private func headline(_ plan: ObjectCopyPlan) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(String(
                format: String(localized: "Writing to %@"),
                plan.request.target.qualifiedDescription
            ))
            .font(.headline)
            if plan.createsDatabase {
                Text(String(
                    format: String(localized: "A new database named %@ is created first."),
                    plan.request.target.database
                ))
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    // A table whose columns pair by hand stays listed while nothing pairs, so the mapping that would fix it is in reach.
    @ViewBuilder
    private func rowPlan(_ plan: ObjectCopyPlan) -> some View {
        let steps = plan.tableSteps.filter { $0.copiesData || $0.columnChoices != nil }
        if !steps.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                Text("Rows")
                    .font(.subheadline.weight(.medium))
                ForEach(steps) { step in
                    HStack(spacing: 8) {
                        Text(step.qualifiedTargetName)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Spacer(minLength: 8)
                        Text(step.copiesData ? rowEstimate(step) : String(localized: "No columns paired"))
                            .font(.callout.monospacedDigit())
                            .foregroundStyle(.secondary)
                        if let choices = step.columnChoices {
                            columnsButton(step, choices: choices, target: plan.request.target)
                        }
                    }
                }
            }
        }
    }

    private func columnsButton(
        _ step: ObjectCopyTableStep,
        choices: ObjectCopyColumnChoices,
        target: DatabaseEndpoint
    ) -> some View {
        Button(String(localized: "Columns…")) {
            session.mappingStepId = step.id
        }
        .controlSize(.small)
        .help(String(localized: "Choose which source column writes each target column"))
        .accessibilityIdentifier("copy-objects-columns-\(step.selection.qualifiedName)")
        .popover(
            isPresented: Binding(
                get: { session.mappingStepId == step.id },
                set: { if !$0, session.mappingStepId == step.id { session.mappingStepId = nil } }
            ),
            arrowEdge: .trailing
        ) {
            ColumnMappingPopover(
                title: String(format: String(localized: "Columns for %@"), step.qualifiedTargetName),
                tableName: step.targetTable,
                sourceTitle: step.selection.name,
                fields: choices.sourceColumns,
                columns: choices.targetColumns,
                current: choices.mapping,
                scope: TableScope(table: step.targetTable, in: target.scope),
                onApply: { session.setColumnMapping($0, for: step.selection) },
                onCancel: { session.mappingStepId = nil }
            )
        }
    }

    // A driver that reports no estimate says so rather than showing a zero, which would read as an
    // empty table.
    private func rowEstimate(_ step: ObjectCopyTableStep) -> String {
        guard let rows = step.estimatedRows else { return String(localized: "Unknown") }
        let template = rows == 1
            ? String(localized: "about %@ row")
            : String(localized: "about %@ rows")
        return String(format: template, rows.formatted(.number.grouping(.automatic)))
    }

    // One row per changed column or index, since a summary gives nothing to act on; a loss carries the warning triangle.
    @ViewBuilder
    private func conversions(_ plan: ObjectCopyPlan) -> some View {
        let notes = plan.reviewedConversionNotes()
        if !notes.shown.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                Text("Type changes")
                    .font(.subheadline.weight(.medium))
                ForEach(notes.shown) { note in
                    conversion(note)
                }
                if notes.hidden > 0 {
                    Text(String(
                        format: String(localized: "%@ more, in the script beside this"),
                        notes.hidden.formatted(.number.grouping(.automatic))
                    ))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                }
            }
        }
    }

    // The table goes beside the reason: a copy of several tables listed the same change once per table.
    private func conversion(_ note: CrossEngineConversionNote) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Label {
                summary(note)
                    .foregroundStyle(.secondary)
            } icon: {
                Image(systemName: note.isLossy ? "exclamationmark.triangle" : "arrow.right.circle")
                    .foregroundStyle(note.isLossy ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
            }
            .font(.callout)
            Text(verbatim: "\(note.table): \(note.reason)")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    // A type change stays on one line, cut in the middle so the column and the type it becomes
    // both stay in view, with the whole spelling in the tooltip.
    @ViewBuilder
    private func summary(_ note: CrossEngineConversionNote) -> some View {
        if note.isTypeChange {
            Text(note.summary)
                .lineLimit(1)
                .truncationMode(.middle)
                .help(note.summary)
        } else {
            Text(note.summary)
        }
    }

    @ViewBuilder
    private func notes(_ plan: ObjectCopyPlan) -> some View {
        let noted = plan.partialNotes
        if !noted.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                Text("Partly copied")
                    .font(.subheadline.weight(.medium))
                ForEach(noted) { note in
                    Text(verbatim: "\(note.selection.displayName): \(note.text)")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    @ViewBuilder
    private func skipped(_ plan: ObjectCopyPlan) -> some View {
        if !plan.skipped.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                Text("Left out")
                    .font(.subheadline.weight(.medium))
                ForEach(plan.skipped) { skip in
                    Text(verbatim: "\(skip.selection.displayName): \(skip.reason)")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    // MARK: - Script

    // The same read-only editor the import preview uses, so the script arrives with the user's
    // editor font, their theme and SQL highlighting rather than as plain text.
    private func script(_ plan: ObjectCopyPlan) -> some View {
        SQLCodePreview(text: .constant(plan.scriptText))
            .accessibilityIdentifier("copy-objects-script")
    }
}
