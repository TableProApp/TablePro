//
//  ResetCancelSheet.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// A device that is not certified at the current `av` cancels a reset only with the recovery key, whose identity key
// signs the cancel (core ADR 0056, Reset, Cancel).
internal struct ResetCancelSheet: View {
    @ObservedObject var model: ResetKeysModel
    let reset: PendingResetInfo

    @Environment(\.dismiss) private var dismiss
    @State private var recoveryKey = ""

    var body: some View {
        AccountKeysSheetLayout(
            title: String(localized: "Stop the Reset with Your Recovery Key"),
            message: nil,
            identifier: "reset-cancel-sheet"
        ) {
            VStack(alignment: .leading, spacing: 12) {
                Text("Type your recovery key. Hyphens and spaces don't matter.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                AccountRecoveryKeyField(text: $recoveryKey, onSubmit: stopReset)
                    .disabled(model.work != nil)
                AccountKeysFailureNotice(message: model.recoveryKeyFailure)
            }
        } actions: {
            Button(String(localized: "Cancel"), role: .cancel) { dismiss() }
                .keyboardShortcut(.cancelAction)
            Button(String(localized: "Stop Reset"), action: stopReset)
                .keyboardShortcut(.defaultAction)
                .disabled(!canStop)
        }
    }

    private var canStop: Bool {
        !recoveryKey.trimmingCharacters(in: .whitespaces).isEmpty && model.work == nil
    }

    // Return reaches both the field and the default button, so the key leaves the field before the first one waits.
    private func stopReset() {
        guard canStop else { return }
        let key = recoveryKey
        recoveryKey = ""
        Task {
            if await model.cancel(reset, recoveryKey: key) { dismiss() }
        }
    }
}
