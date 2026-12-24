import SwiftUI

// The sheets, the removal question and the failures of the key flows, on the view that starts one: End-to-End
// Encryption, Account > Devices or the device limit step. A sign-out that pops the page ends them with it.
internal struct AccountKeysPresentations: ViewModifier {
    @ObservedObject var model: AccountKeysModel
    // False where the host is itself a sheet, which shows the key steps in place (HIG Sheets: one sheet at a time).
    var showsSheets = true

    @ViewBuilder
    func body(content: Content) -> some View {
        if showsSheets {
            alerts(content.sheet(item: sheetBinding) { sheet in
                AccountKeysSheetContent(sheet: sheet, model: model)
            })
        } else {
            alerts(content)
        }
    }

    private func alerts(_ content: some View) -> some View {
        content
            .messageAlert($model.pendingRemoval) { [model] removal in
                .command(
                    String(format: String(localized: "Remove “%@”?"), removal.name),
                    message: Self.consequence(of: removal),
                    verb: String(localized: "Remove")
                ) {
                    Task { await model.remove(removal) }
                }
            }
            .messageAlert($model.actionFailure) { [model] failure in
                .failure(failure.presentation) { _ in
                    Task { await model.retryRemoval() }
                }
            }
    }

    private static func consequence(of removal: AccountKeysModel.PendingRemoval) -> String {
        switch removal {
        case .keyDevice:
            String(localized: "It's signed out and can't read anything new. First confirm it's you in your browser, then enter your recovery key so TablePro can change your keys.")
        case .row:
            // swiftlint:disable:next line_length
            String(localized: "TablePro on that device signs out the next time it checks your account. It holds none of your end-to-end keys, so only confirm it's you in your browser.")
        }
    }

    // A sheet the system closes reaches the model the same way as one its own buttons close.
    private var sheetBinding: Binding<AccountKeysModel.Sheet?> {
        Binding(
            get: { model.sheet },
            set: { sheet in
                if sheet == nil {
                    model.closeSheet()
                } else {
                    model.sheet = sheet
                }
            }
        )
    }
}
