import SwiftUI

struct CreateDatabaseSheet: View {
    @Environment(\.dismiss) private var dismiss

    let databaseType: DatabaseType
    @ObservedObject var viewModel: DatabaseSwitcherViewModel
    var onCreated: ((String) -> Void)?

    @State private var loadState: LoadState = .loading
    @State private var databaseName = ""
    @State private var values: [String: String] = [:]
    @State private var isCreating = false
    @State private var errorMessage: String?

    private enum LoadState {
        case loading
        case ready(CreateDatabaseFormSpec)
        case unsupported
        case failed(String)
    }

    var body: some View {
        DialogScaffold(
            String(format: String(localized: "New %@"), containerEntityName),
            primary: DialogAction(
                String(format: String(localized: "Create %@"), containerEntityName),
                isEnabled: canSubmit,
                identifier: "create-database-create",
                perform: submit
            ),
            cancel: DialogAction(String(localized: "Cancel"), isEnabled: !isCreating) { dismiss() }
        ) {
            formBody
        }
        .fittedSheet(minWidth: 380, idealWidth: 440, minHeight: 240, idealHeight: 260)
        .interactiveDismissDisabled(isCreating)
        .task { await load() }
    }

    private var containerEntityName: String {
        PluginManager.shared.containerEntityName(for: databaseType)
    }

    @ViewBuilder
    private var formBody: some View {
        Form {
            TextField(
                String(localized: "Name:"),
                text: $databaseName,
                prompt: Text(String(localized: "Required"))
            )
            .accessibilityIdentifier("create-database-name")

            switch loadState {
            case .loading:
                loadingRow
            case .ready(let spec):
                CreateDatabaseOptionsView(spec: spec, values: $values, colonLabels: true)
            case .unsupported:
                Text(String(localized: "This engine does not support creating databases."))
                    .foregroundStyle(.secondary)
            case .failed(let message):
                failureRow(message: message)
            }

            if let errorMessage {
                errorRow(errorMessage)
            }
        }
        .formStyle(.columns)
    }

    private var loadingRow: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text(String(localized: "Loading options…"))
                .foregroundStyle(.secondary)
        }
    }

    private func failureRow(message: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(String(localized: "Couldn't Load the Options"))
                .font(.body.weight(.medium))
            RevealedTextView(message)
                .font(.callout)
                .foregroundStyle(.secondary)
            Button(String(localized: "Try Again")) {
                Task { await load() }
            }
        }
    }

    private func errorRow(_ message: String) -> some View {
        Label {
            RevealedTextView(message)
                .foregroundStyle(.secondary)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: NoticeSeverity.error.symbolName)
                .foregroundStyle(NoticeSeverity.error.tint)
                .accessibilityHidden(true)
        }
        .font(.callout)
    }

    private var canSubmit: Bool {
        guard !databaseName.isEmpty, !isCreating else { return false }
        guard case .ready(let spec) = loadState else { return false }
        return !CreateDatabaseFormRules.missingRequiredInput(in: spec, values: values)
    }

    private func load() async {
        loadState = .loading
        errorMessage = nil
        do {
            guard let spec = try await viewModel.loadCreateDatabaseForm() else {
                loadState = .unsupported
                return
            }
            values = CreateDatabaseFormRules.initialValues(for: spec)
            loadState = .ready(spec)
        } catch {
            loadState = .failed(error.localizedDescription)
        }
    }

    private func submit() {
        guard canSubmit else { return }
        guard case .ready(let spec) = loadState else { return }

        isCreating = true
        errorMessage = nil

        let name = databaseName
        let submissionValues = CreateDatabaseFormRules.submissionValues(from: values, spec: spec)

        Task {
            do {
                try await viewModel.createDatabase(name: name, values: submissionValues)
                onCreated?(name)
                dismiss()
            } catch {
                errorMessage = GatedOperationFailure(error).message
                isCreating = false
            }
        }
    }
}
