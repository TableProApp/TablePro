//
//  ConnectionEditorPresentations.swift
//  TablePro
//

import SwiftUI
import TableProUIModels

// Every sheet and alert the form raises over the editor sheet, each bound to the store state that asks for it. The
// engine step and a profile are pages of the editor sheet, not one of these.
struct ConnectionEditorPresentations: ViewModifier {
    @ObservedObject var store: ConnectionEditorStore

    func body(content: Content) -> some View {
        content
            .sheet(item: $store.pluginDiagnostic) { item in
                PluginDiagnosticSheet(item: item) {
                    store.pluginDiagnostic = nil
                }
            }
            .onChange(of: store.exportRequest?.id) { _ in
                guard let request = store.exportRequest else { return }
                store.exportRequest = nil
                Task { await ConnectionExportFlow.run(request.connections, in: store.window) }
            }
            .alert(
                retypeTitle,
                isPresented: Binding(
                    // The buttons answer it; SwiftUI may clear the binding before it runs a button's action.
                    get: { store.pendingRetype != nil },
                    set: { _ in }
                ),
                presenting: store.pendingRetype
            ) { _ in
                Button(String(localized: "Change Type")) {
                    store.confirmPendingRetype()
                }
                Button(String(localized: "Cancel"), role: .cancel) {
                    store.cancelPendingRetype()
                }
            } message: { proposal in
                Text(proposal.dropped.formatted(.list(type: .and)))
            }
            .errorAlert(Binding(
                get: {
                    guard Self.alertsSaveError(store.saveError), let error = store.saveError else { return nil }
                    return ErrorPresentation(
                        title: String(localized: "Couldn't Save the Connection"),
                        message: error.errorDescription ?? "",
                        losesData: true
                    )
                },
                set: { if $0 == nil { store.saveError = nil } }
            ))
            .errorAlert(Binding(
                get: {
                    guard store.duplicateFailed else { return nil }
                    return ErrorPresentation(
                        title: String(localized: "Couldn't Duplicate the Connection"),
                        message: String(localized: "The copy could not be saved. Check disk space and permissions, then try again.")
                    )
                },
                set: { if $0 == nil { store.duplicateFailed = false } }
            ))
            .errorAlert(Binding(
                get: {
                    store.deleteError.map {
                        ErrorPresentation(title: String(localized: "Couldn't Delete the Connection"), message: $0.errorDescription ?? "")
                    }
                },
                set: { if $0 == nil { store.deleteError = nil } }
            ))
    }

    // An invalid field already has its place: Save focuses it and the footer names it.
    static func alertsSaveError(_ error: ConnectionEditorSaveError?) -> Bool {
        guard let error else { return false }
        switch error {
        case .invalid, .teamPublishInFlight: return false
        case .libraryUnreadable, .recordMissing, .keychainWriteFailed, .recordWriteFailed, .fileMoved, .teamPublish:
            return true
        }
    }

    private var retypeTitle: String {
        guard let proposal = store.pendingRetype else { return "" }
        return String(format: String(localized: "Changing to %@ removes:"), proposal.to.displayName)
    }
}
