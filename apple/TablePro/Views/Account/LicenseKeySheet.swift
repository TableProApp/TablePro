import SwiftUI

// Use License Key…: a key an older build saved here is offered filled in, and deleted once it is exchanged.
internal struct LicenseKeySheet: View {
    let storedKey: String?
    let isWorking: Bool
    let onUse: (String) async -> String?

    @Environment(\.dismiss) private var dismiss
    @State private var key: String
    @State private var failure: String?
    @State private var exchange: Task<Void, Never>?
    @FocusState private var isFieldFocused: Bool

    init(storedKey: String?, isWorking: Bool, onUse: @escaping (String) async -> String?) {
        self.storedKey = storedKey
        self.isWorking = isWorking
        self.onUse = onUse
        _key = State(initialValue: storedKey ?? "")
    }

    private var trimmedKey: String {
        key.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Use License Key"),
            lead: String(localized: "TablePro signs this Mac in to the account the key belongs to. Keys from older versions of TablePro work here.")
        ) {
            Form {
                TextField(String(localized: "License Key:"), text: $key, prompt: Text(verbatim: "XXXXX-XXXXX-XXXXX-XXXXX-XXXXX"))
                    .font(.body.monospaced())
                    .focused($isFieldFocused)
                    .accessibilityIdentifier("license-key-field")
                    .onSubmit(use)

                if storedKey != nil, trimmedKey == storedKey {
                    Text("An older version of TablePro saved this key on this Mac. It is deleted once it is used.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }

                if let failure {
                    NoticeLabel(failure)
                        .font(.callout)
                        .accessibilityElement(children: .combine)
                        .accessibilityIdentifier("license-key-error")
                }
            }
            .formStyle(.columns)
        } auxiliary: {
            if isWorking {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityLabel(Text("Checking the license key"))
            }
        } actions: {
            DialogButtons(
                primary: DialogAction(
                    String(localized: "Use Key"),
                    isEnabled: !trimmedKey.isEmpty && !isWorking,
                    identifier: "license-key-use",
                    perform: use
                ),
                cancel: DialogAction(String(localized: "Cancel"), perform: cancel)
            )
        }
        .fittedSheet(minWidth: 420, idealWidth: 480)
        .onAppear { isFieldFocused = true }
        .onDisappear { exchange?.cancel() }
    }

    private func use() {
        guard !trimmedKey.isEmpty, !isWorking else { return }
        failure = nil
        let key = trimmedKey
        exchange = Task {
            let result = await onUse(key)
            guard !Task.isCancelled else { return }
            failure = result
        }
    }

    private func cancel() {
        exchange?.cancel()
        dismiss()
    }
}
