//
//  CompareOptionsView.swift
//  TablePro
//
//  Everything that changes what a comparison means, in one popover.
//
//  Changing an option here throws the previous answer away rather than adjusting
//  it. A different normalisation rule or a different tolerance is a different
//  question, so the old result is not a stale version of the new one.
//

import SwiftUI
import TableProPluginKit

internal struct CompareOptionsView: View {
    @ObservedObject internal var session: CompareSyncSession

    internal var body: some View {
        Form {
            objectKindsSection
            structureSection
            dataSection
            executionSection
        }
        .formStyle(.grouped)
        .disabled(!session.canChangeSetup)
        .onChange(of: session.includedKinds) { _ in
            guard session.mode == .structure else { return }
            session.resetComparison(keepingTableScopes: true)
        }
        .onChange(of: session.structureOptions) { _ in
            session.resetComparison(keepingTableScopes: true)
        }
        .onValueChange(of: session.dataOptions) { previous, current in
            applyDataOptionChange(from: previous, to: current)
        }
    }

    /// A tolerance or a column set changes the answer, so every summary goes. A write-direction
    /// toggle only changes which statements come out of an answer that still stands, so the script
    /// goes and the summaries stay.
    private func applyDataOptionChange(from previous: DataCompareOptions, to current: DataCompareOptions) {
        let comparisonChanged = previous.floatTolerance != current.floatTolerance
            || previous.timestampFractionalDigits != current.timestampFractionalDigits
        if comparisonChanged {
            session.clearDataSummaries()
        } else {
            session.invalidateScript()
        }
        /// These edits deliberately do not reset the comparison, so they never reach the one place
        /// the setup is written down. Without this, changing a tolerance or a write policy and
        /// closing the window brought the previous values back.
        session.rememberSetup()
    }

    // MARK: - Objects

    private var objectKindsSection: some View {
        Section {
            ForEach(CompareObjectKind.compared, id: \.self) { kind in
                Toggle(kind.displayName, isOn: kindBinding(kind))
                    .disabled(kind == .table)
                    .accessibilityIdentifier("compare.options.kind.\(kind.rawValue)")
            }
        } header: {
            Text("Objects to Compare")
        } footer: {
            FormFooter {
                if session.mode == .data {
                    Text("A data comparison reads tables only.")
                } else {
                    Text("Tables always take part.")
                }
            }
        }
        .disabled(session.mode == .data)
    }

    private func kindBinding(_ kind: CompareObjectKind) -> Binding<Bool> {
        Binding(
            get: { session.includedKinds.contains(kind) },
            set: { included in
                guard kind != .table else { return }
                if included {
                    session.includedKinds.insert(kind)
                } else {
                    session.includedKinds.remove(kind)
                }
            }
        )
    }

    // MARK: - Structure

    private var structureSection: some View {
        Section {
            Toggle("Identifier case", isOn: $session.structureOptions.ignoreIdentifierCase)
            Toggle("Column order", isOn: $session.structureOptions.ignoreColumnOrder)
            Toggle("Whitespace in text", isOn: $session.structureOptions.ignoreWhitespaceInText)
            Toggle("Auto-increment seed", isOn: $session.structureOptions.ignoreAutoIncrementSeed)
            Toggle("Collation and character set", isOn: $session.structureOptions.ignoreCollationAndCharset)
            Toggle("Comments and owners", isOn: $session.structureOptions.ignoreCommentsAndOwners)
        } header: {
            Text("Structure Comparison")
        } footer: {
            FormFooter {
                Text("What is switched on here is ignored when two structures are compared. These drift between environments by design.")
            }
        }
    }

    // MARK: - Data

    private var dataSection: some View {
        Section {
            Toggle("Insert rows the target is missing", isOn: $session.dataOptions.insertMissingRows)
            Toggle("Update rows that differ", isOn: $session.dataOptions.updateDifferingRows)
            Toggle("Delete rows the source does not have", isOn: $session.dataOptions.deleteExtraRows)

            LabeledContent("Numeric tolerance") {
                TextField(
                    String(localized: "Numeric tolerance"),
                    value: $session.dataOptions.floatTolerance,
                    format: .number
                )
                .labelsHidden()
                .multilineTextAlignment(.trailing)
                .accessibilityIdentifier("compare.options.floatTolerance")
            }

            LabeledContent("Timestamp digits compared") {
                Stepper(value: $session.dataOptions.timestampFractionalDigits, in: 0 ... 9) {
                    Text(session.dataOptions.timestampFractionalDigits, format: .number)
                        .monospacedDigit()
                }
                .accessibilityIdentifier("compare.options.timestampDigits")
            }
        } header: {
            Text("Data Comparison")
        } footer: {
            FormFooter {
                Text("Delete is off by default, so a first run cannot remove a row from the target.")
            }
        }
    }

    // MARK: - Execution

    private var executionSection: some View {
        Section {
            Picker("On error", selection: $session.executionSettings.errorHandling) {
                Text("Stop and roll back").tag(ImportErrorHandling.stopAndRollback)
                Text("Stop and keep what ran").tag(ImportErrorHandling.stopAndCommit)
                Text("Skip and continue").tag(ImportErrorHandling.skipAndContinue)
            }
            Toggle("Run in a transaction", isOn: $session.executionSettings.wrapInTransaction)
                .disabled(session.executionSettings.errorHandling == .skipAndContinue)
        } header: {
            Text("Execution")
        } footer: {
            FormFooter {
                if session.executionSettings.errorHandling == .skipAndContinue {
                    Text("A transaction cannot be combined with skip and continue: together they would leave the target half applied.")
                }
            }
        }
    }
}
