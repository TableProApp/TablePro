//
//  MaintenanceSheet.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit
import TableProUIModels

// The run happens in the sheet, as Disk Utility's First Aid does: the options and the statements, then progress with
// Stop, then the result and Done. Continue in Background hands a running one to the connection's notices.
// The preview is the driver's own statements, and Run sends the same option values back through the same builder, so
// what ran is what was shown.
struct MaintenanceSheet: View {
    @Environment(\.dismiss) private var dismiss

    let operation: PluginMaintenanceOperation
    let tableName: String?
    let databaseName: String?
    let databaseType: DatabaseType
    // Synchronous and pure, so calling it for every toggle while `body` runs costs an array of strings.
    let preview: ([String: String]) -> [String]
    let continueInBackground: (@MainActor (MaintenanceRun) -> Void)?

    @StateObject private var run: MaintenanceRun
    @State private var values: [String: String]

    init(
        operation: PluginMaintenanceOperation,
        tableName: String?,
        databaseName: String?,
        databaseType: DatabaseType,
        preview: @escaping ([String: String]) -> [String],
        perform: @escaping @MainActor ([String: String]) async -> MaintenanceOutcome,
        beginJob: (@MainActor (MaintenanceRun, @escaping @MainActor () -> Void) -> SheetJob)? = nil,
        continueInBackground: (@MainActor (MaintenanceRun) -> Void)? = nil
    ) {
        self.operation = operation
        self.tableName = tableName
        self.databaseName = databaseName
        self.databaseType = databaseType
        self.preview = preview
        self.continueInBackground = continueInBackground
        _run = StateObject(wrappedValue: Self.makeRun(
            operationName: operation.name,
            subject: Self.subject(of: operation, tableName: tableName, databaseName: databaseName) ?? "",
            beginJob: beginJob,
            perform: perform
        ))
        _values = State(initialValue: operation.defaultOptionValues)
    }

    private static func makeRun(
        operationName: String,
        subject: String,
        beginJob: (@MainActor (MaintenanceRun, @escaping @MainActor () -> Void) -> SheetJob)?,
        perform: @escaping @MainActor ([String: String]) async -> MaintenanceOutcome
    ) -> MaintenanceRun {
        let run = MaintenanceRun(operationName: operationName, subject: subject, perform: perform)
        run.beginJob = beginJob
        return run
    }

    var body: some View {
        DialogScaffold(operation.name, lead: subject) {
            VStack(alignment: .leading, spacing: 12) {
                switch run.phase {
                case .ready, .running:
                    options
                    statementPreview
                    if case .running(let since) = run.phase {
                        StatusLine(
                            run.isStopping
                                ? String(format: String(localized: "Stopping %@"), operation.name)
                                : String(format: String(localized: "Running %@"), operation.name),
                            since: since,
                            identifier: "maintenance-progress"
                        )
                    }
                case .finished(let outcome):
                    result(outcome)
                }
            }
        } actions: {
            footer
        }
        .fittedSheet(minWidth: 420, idealWidth: 520)
        .interactiveDismissDisabled(run.isRunning)
    }

    @ViewBuilder
    private var footer: some View {
        if run.isFinished {
            Button(String(localized: "Done")) { dismiss() }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .accessibilityIdentifier("maintenance-done")
        } else if run.isRunning {
            Button(String(localized: "Stop")) {
                Task { await MaintenanceStopPrompt.stop(run) }
            }
            .keyboardShortcut(.cancelAction)
            .secondaryActionStyle()
            .disabled(run.isStopping)
            .accessibilityIdentifier("maintenance-stop")
            if let continueInBackground {
                Button(String(localized: "Continue in Background")) {
                    continueInBackground(run)
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .accessibilityIdentifier("maintenance-background")
            }
        } else {
            Button(String(localized: "Cancel")) { dismiss() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            Button(String(format: String(localized: "Run %@"), operation.name)) {
                let values = values
                Task { await run.run(options: values) }
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .disabled(statements.isEmpty)
            .accessibilityIdentifier("maintenance-run")
        }
    }

    // What the statement acts on. An operation that names no object reads as the database it runs against, rather
    // than as the table the row it was reached from happened to be.
    private var subject: String? {
        Self.subject(of: operation, tableName: tableName, databaseName: databaseName)
    }

    private static func subject(
        of operation: PluginMaintenanceOperation,
        tableName: String?,
        databaseName: String?
    ) -> String? {
        operation.target(tableName)?.nilIfEmpty ?? databaseName?.nilIfEmpty
    }

    private var statements: [String] {
        preview(values)
    }

    @ViewBuilder
    private var options: some View {
        if !operation.options.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(operation.options, id: \.key) { option in
                    optionControl(option)
                }
            }
            .disabled(run.isRunning)
        }
    }

    private var statementPreview: some View {
        let statements = statements
        return CodeViewer(
            statements.joined(separator: ";\n"),
            databaseType: databaseType,
            layout: .preview(maxLines: Self.previewMaxLines),
            highlighting: Self.previewSyntax(of: statements),
            accessibilityIdentifier: "maintenance-preview"
        )
    }

    @ViewBuilder
    private func optionControl(_ option: PluginMaintenanceOption) -> some View {
        if let choices = option.choices {
            Picker(option.label, selection: binding(for: option)) {
                ForEach(choices, id: \.self) { choice in
                    Text(choice).tag(choice)
                }
            }
            .pickerStyle(.menu)
            .fixedSize()
        } else {
            let label = MaintenanceOptionLabel(option.label)
            Toggle(isOn: toggleBinding(for: option)) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(label.title)
                    if let detail = label.detail {
                        Text(detail)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            .toggleStyle(.checkbox)
        }
    }

    @ViewBuilder
    private func result(_ outcome: MaintenanceOutcome) -> some View {
        switch outcome {
        case .succeeded(let note, let duration):
            Label {
                VStack(alignment: .leading, spacing: 2) {
                    Text(String(format: String(localized: "%@ Completed"), operation.name))
                        .font(.headline)
                    Text(Self.durationText(duration))
                        .foregroundStyle(.secondary)
                }
            } icon: {
                Image(systemName: NoticeSeverity.success.symbolName)
                    .foregroundStyle(NoticeSeverity.success.tint)
                    .accessibilityHidden(true)
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("maintenance-result")
            if let note {
                ResultText(text: note)
            }
        case .failed(let presentation):
            Label {
                VStack(alignment: .leading, spacing: 2) {
                    Text(presentation.title)
                        .font(.headline)
                    Text(presentation.message)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
            } icon: {
                Image(systemName: NoticeSeverity.error.symbolName)
                    .foregroundStyle(NoticeSeverity.error.tint)
                    .accessibilityHidden(true)
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("maintenance-result")
            if let details = presentation.details {
                ResultText(text: details)
            }
        case .stopped:
            Label {
                VStack(alignment: .leading, spacing: 2) {
                    Text(String(format: String(localized: "%@ Stopped"), operation.name))
                        .font(.headline)
                    Text(String(localized: "The server may keep part of what it had already done."))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } icon: {
                Image(systemName: "stop.circle")
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("maintenance-result")
        case .cancelled:
            EmptyView()
        }
    }

    private func binding(for option: PluginMaintenanceOption) -> Binding<String> {
        Binding(
            get: { values[option.key] ?? option.defaultValue },
            set: { values[option.key] = $0 }
        )
    }

    private func toggleBinding(for option: PluginMaintenanceOption) -> Binding<Bool> {
        Binding(
            get: { (values[option.key] ?? option.defaultValue) == "true" },
            set: { values[option.key] = $0 ? "true" : "false" }
        )
    }

    internal static let previewMaxLines = 8

    internal static func durationText(_ duration: Duration) -> String {
        let seconds = Double(duration.components.seconds) + Double(duration.components.attoseconds) / 1e18
        return String(
            format: String(localized: "Finished in %@ s"),
            seconds.formatted(.number.precision(.fractionLength(1)))
        )
    }

    internal static func previewSyntax(of statements: [String]) -> HighlightedSQLTextView.Highlighting {
        guard !statements.isEmpty, statements.allSatisfy(isJSONRequest) else { return .engine }
        return .json
    }

    // An API driver writes a statement as an action name and its JSON request body, which the SQL patterns barely color.
    private static func isJSONRequest(_ statement: String) -> Bool {
        let trimmed = statement.trimmingCharacters(in: .whitespacesAndNewlines)
        let action = trimmed.prefix { $0.isLetter }
        let body = trimmed.dropFirst(action.count).drop { $0.isWhitespace }
        guard !action.isEmpty, body.first == "{" else { return false }
        return (try? JSONSerialization.jsonObject(with: Data(body.utf8))) is [String: Any]
    }
}

// What the server said about the run, selectable and scrolled from its first line.
private struct ResultText: View {
    let text: String

    var body: some View {
        ScrollView {
            Text(text)
                .font(.body.monospaced())
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(maxHeight: 160)
        .fixedSize(horizontal: false, vertical: true)
    }
}
