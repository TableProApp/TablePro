//
//  MessageAlert.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProUIModels

// One path for alerts from SwiftUI (CC-2): the same kinds and the same failure alert as AppKit code, presented by
// `AlertHelper` as a sheet on the view's own window. SwiftUI's `.alert` binds Return and Escape by role and leaves the
// caution badge to `DialogSeverity`, so the same question looked and keyed differently by which code path asked it.
struct MessageAlertRequest: Identifiable {
    // A failure is known by its words, so a binding that rebuilds the request on every read still shows it once.
    let id: String
    let content: AlertContent?
    let failure: ErrorPresentation?
    let respond: @MainActor (AlertResult) -> Void
    let perform: @MainActor (RecoveryAction) -> Void

    // A command the person chose: the verb keeps Return.
    // `id` names the question for a binding that rebuilds the request on every read.
    static func command(
        _ title: String,
        message: String = "",
        verb: String,
        id: String = UUID().uuidString,
        onConfirm: @escaping @MainActor () -> Void
    ) -> MessageAlertRequest {
        decision(AlertContent(title: title, message: message, kind: .command(verb)), id: id, onConfirm: onConfirm)
    }

    // A loss the person did not choose: the verb is red and takes no key.
    static func loss(
        _ title: String,
        message: String = "",
        verb: String,
        id: String = UUID().uuidString,
        onConfirm: @escaping @MainActor () -> Void
    ) -> MessageAlertRequest {
        decision(AlertContent(title: title, message: message, kind: .loss(verb)), id: id, onConfirm: onConfirm)
    }

    static func decision(
        _ content: AlertContent,
        id: String = UUID().uuidString,
        onConfirm: @escaping @MainActor () -> Void
    ) -> MessageAlertRequest {
        MessageAlertRequest(
            id: id,
            content: content,
            failure: nil,
            respond: { result in
                guard result.answer == 0 else { return }
                onConfirm()
            },
            perform: { _ in }
        )
    }

    static func failure(
        _ presentation: ErrorPresentation,
        perform: @escaping @MainActor (RecoveryAction) -> Void = { _ in }
    ) -> MessageAlertRequest {
        MessageAlertRequest(
            id: "failure\n\(presentation.title)\n\(presentation.message)",
            content: nil,
            failure: presentation,
            respond: { _ in },
            perform: perform
        )
    }
}

extension View {
    func messageAlert(_ request: Binding<MessageAlertRequest?>) -> some View {
        modifier(MessageAlertModifier(request: request))
    }

    // A failure shown as the app's one failure alert: its fix as a button, codes under Show Details.
    func errorAlert(_ presentation: Binding<ErrorPresentation?>) -> some View {
        messageAlert(Binding(
            get: { presentation.wrappedValue.map { MessageAlertRequest.failure($0) } },
            set: { if $0 == nil { presentation.wrappedValue = nil } }
        ))
    }
}

private struct MessageAlertModifier: ViewModifier {
    @Binding var request: MessageAlertRequest?
    @State private var host = MessageAlertHost()

    // The window is found only while a question waits: a platform view under every view that can alert would sit in
    // each of them, and SwiftUI's renderers draw one as a placeholder. A first question waits for it to land in its
    // window; a later one reuses the window it found.
    func body(content: Content) -> some View {
        content
            .background {
                if request != nil {
                    WindowAccessor { [host] window in
                        host.window = window
                        present()
                    }
                }
            }
            .onChange(of: request?.id) { id in
                if id == nil { host.presentedId = nil }
                if host.window != nil { present() }
            }
            .onAppear {
                if host.window != nil { present() }
            }
    }

    private func present() {
        guard let request, host.presentedId != request.id else { return }
        host.presentedId = request.id
        let clear = { [binding = $request] in
            if binding.wrappedValue?.id == request.id { binding.wrappedValue = nil }
        }
        if let failure = request.failure {
            let errorAlert = ErrorAlert(failure)
            AlertHelper.present(errorAlert.alert, in: host.window) { response in
                clear()
                if let action = errorAlert.action(for: response) { request.perform(action) }
            }
            return
        }
        guard let content = request.content else {
            clear()
            return
        }
        let alert = AlertHelper.makeAlert(content)
        AlertHelper.present(alert, in: host.window) { response in
            clear()
            request.respond(AlertHelper.result(of: alert, kind: content.kind, response: response))
        }
    }
}

// The window the modifier's view sits in, held weakly so a closed sheet's window is not kept alive.
@MainActor
private final class MessageAlertHost {
    weak var window: NSWindow?
    var presentedId: String?
}
