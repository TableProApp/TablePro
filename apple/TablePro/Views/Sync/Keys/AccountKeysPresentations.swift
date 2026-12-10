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
            .alert(
                model.pendingRemoval.map { String(format: String(localized: "Remove “%@”?"), $0.name) } ?? "",
                isPresented: Binding(get: { model.pendingRemoval != nil }, set: { if !$0 { model.pendingRemoval = nil } }),
                presenting: model.pendingRemoval
            ) { removal in
                Button(String(localized: "Remove"), role: .destructive) {
                    Task { await model.remove(removal) }
                }
                Button(String(localized: "Cancel"), role: .cancel) {}
            } message: { removal in
                switch removal {
                case .keyDevice:
                    Text("It's signed out and can't read anything new. First confirm it's you in your browser, then enter your recovery key so TablePro can change your keys.")
                case .row:
                    Text("TablePro on that device signs out the next time it checks your account. It holds none of your end-to-end keys, so only confirm it's you in your browser.")
                }
            }
            .alert(
                model.actionFailure?.title ?? "",
                isPresented: Binding(get: { model.actionFailure != nil }, set: { if !$0 { model.actionFailure = nil } }),
                presenting: model.actionFailure
            ) { failure in
                if failure.offersRetry {
                    Button(String(localized: "Try Again")) {
                        Task { await model.retryRemoval() }
                    }
                    Button(String(localized: "Cancel"), role: .cancel) {}
                } else {
                    Button(String(localized: "OK")) {}
                }
            } message: { failure in
                Text(failure.message)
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
