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
    // A request is known by its words unless it names itself, so a binding that rebuilds it on every read still shows it
    // once.
    let id: String
    let content: AlertContent?
    let failure: ErrorPresentation?
    let respond: @MainActor (AlertResult) -> Void
    let perform: @MainActor (RecoveryAction) -> Void

    // A command the person chose: the verb keeps Return. `cancel` words the way out where "Cancel" would be unclear.
    static func command(
        _ title: String,
        message: String = "",
        verb: String,
        cancel: String? = nil,
        id: String? = nil,
        onConfirm: @escaping @MainActor () -> Void
    ) -> MessageAlertRequest {
        decision(AlertContent(title: title, message: message, kind: .command(verb, cancel: cancel)), id: id, onConfirm: onConfirm)
    }

    // A loss the person did not choose: the verb is red and takes no key.
    static func loss(
        _ title: String,
        message: String = "",
        verb: String,
        id: String? = nil,
        onConfirm: @escaping @MainActor () -> Void
    ) -> MessageAlertRequest {
        decision(AlertContent(title: title, message: message, kind: .loss(verb)), id: id, onConfirm: onConfirm)
    }

    static func decision(
        _ content: AlertContent,
        id: String? = nil,
        onConfirm: @escaping @MainActor () -> Void
    ) -> MessageAlertRequest {
        answered(content, id: id) { result in
            guard result.answer == 0 else { return }
            onConfirm()
        }
    }

    // For a question whose Cancel does something too.
    static func answered(
        _ content: AlertContent,
        id: String? = nil,
        respond: @escaping @MainActor (AlertResult) -> Void
    ) -> MessageAlertRequest {
        MessageAlertRequest(
            id: id ?? "question\n\(content.title)\n\(content.message)",
            content: content,
            failure: nil,
            respond: respond,
            perform: { _ in }
        )
    }

    // An outcome to read, neither a question nor a failure.
    static func acknowledgement(_ title: String, message: String) -> MessageAlertRequest {
        answered(AlertContent(title: title, message: message, kind: .acknowledge(), style: .informational)) { _ in }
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

    // A question about what a binding holds; answering it either way clears the binding.
    func messageAlert<Item>(
        _ item: Binding<Item?>,
        request: @escaping @MainActor (Item) -> MessageAlertRequest
    ) -> some View {
        messageAlert(Binding(
            get: { item.wrappedValue.map(request) },
            set: { if $0 == nil { item.wrappedValue = nil } }
        ))
    }

    func messageAlert(
        isPresented: Binding<Bool>,
        request: @escaping @MainActor () -> MessageAlertRequest
    ) -> some View {
        messageAlert(Binding(
            get: { isPresented.wrappedValue ? request() : nil },
            set: { if $0 == nil { isPresented.wrappedValue = false } }
        ))
    }

    // A failure shown as the app's one failure alert: its fix as a button, codes under Show Details.
    func errorAlert(_ presentation: Binding<ErrorPresentation?>) -> some View {
        messageAlert(Binding(
            get: { presentation.wrappedValue.map { MessageAlertRequest.failure($0) } },
            set: { if $0 == nil { presentation.wrappedValue = nil } }
        ))
    }

    func errorAlert<Failure>(
        _ failure: Binding<Failure?>,
        presentation: @escaping @MainActor (Failure) -> ErrorPresentation
    ) -> some View {
        messageAlert(failure) { .failure(presentation($0)) }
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
            // As SwiftUI's own alerts do, one ends with its question: the owner took it back, or the view that asked is gone.
            .onChange(of: request?.id) { id in
                if id == nil {
                    host.presentedId = nil
                    host.takeBack()
                }
                if host.window != nil { present() }
            }
            .onAppear {
                if host.window != nil { present() }
            }
            .onDisappear {
                host.presentedId = nil
                host.end()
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
            host.show(errorAlert.alert) { response in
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
        host.show(alert) { response in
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
    private weak var alert: NSAlert?
    private weak var takenBack: NSAlert?

    func show(_ alert: NSAlert, answer: @escaping @MainActor (NSApplication.ModalResponse) -> Void) {
        self.alert = alert
        AlertHelper.present(alert, in: window) { [self] response in
            if self.alert === alert { self.alert = nil }
            guard takenBack !== alert else { return }
            answer(response)
        }
    }

    // Nobody waits for the answer, so none is given.
    func takeBack() {
        takenBack = alert
        end()
    }

    // Answered as Cancel, withdrawn.
    func end() {
        if let alert { AlertHelper.withdraw(alert) }
    }
}
