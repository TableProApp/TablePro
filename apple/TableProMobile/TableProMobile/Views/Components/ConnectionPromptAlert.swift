import SwiftUI
import TableProDatabase

// Attach it to a view that stays on screen for the whole attempt: leaving the screen turns pending prompts down.
struct ConnectionPromptAlert: ViewModifier {
    @Bindable var queue: ConnectionPromptQueue

    // A store rebuild swaps the queue under the same modifier, so the one shown is kept to detach it.
    @State private var attached: ConnectionPromptQueue?

    func body(content: Content) -> some View {
        content
            .background {
                // An alert of its own for each question: one alert whose question changes while it closes stays closed,
                // and the attempt waits for an answer to a question nobody sees.
                if let prompt = queue.current {
                    ConnectionPromptAlertHost(prompt: prompt, queue: queue)
                        .id(prompt.id)
                }
            }
            .onAppear { attach(queue) }
            .onChange(of: ObjectIdentifier(queue)) { attach(queue) }
            .onDisappear {
                attached?.screenDisappeared()
                attached = nil
            }
    }

    private func attach(_ next: ConnectionPromptQueue) {
        guard attached !== next else { return }
        attached?.screenDisappeared()
        next.screenAppeared()
        attached = next
    }
}

private struct ConnectionPromptAlertHost: View {
    let prompt: ConnectionPrompt
    let queue: ConnectionPromptQueue

    @State private var isPresented = false
    @State private var typed: [String]

    init(prompt: ConnectionPrompt, queue: ConnectionPromptQueue) {
        self.prompt = prompt
        self.queue = queue
        _typed = State(initialValue: Array(repeating: "", count: prompt.fields.count))
    }

    var body: some View {
        Color.clear
            .alert(
                prompt.title,
                isPresented: Binding(
                    get: { isPresented },
                    set: { presenting in
                        guard !presenting, isPresented else { return }
                        answer(accepted: false)
                    }
                )
            ) {
                ForEach(prompt.fields.indices, id: \.self) { index in
                    field(prompt.fields[index], at: index)
                }
                Button(prompt.confirmTitle, role: buttonRole) {
                    answer(accepted: true)
                }
                if prompt.style != .notice {
                    Button(String(localized: "Cancel"), role: .cancel) {
                        answer(accepted: false)
                    }
                }
            } message: {
                Text(prompt.message)
            }
            .onAppear { isPresented = true }
    }

    @ViewBuilder
    private func field(_ field: ConnectionPrompt.Field, at index: Int) -> some View {
        let text = Binding(
            get: { index < typed.count ? typed[index] : "" },
            set: { value in
                guard index < typed.count else { return }
                typed[index] = value
            }
        )
        if field.isSecure {
            SecureField(field.label, text: text)
                .textContentType(field.isCode ? .oneTimeCode : .password)
        } else {
            TextField(field.label, text: text)
                .textContentType(field.isCode ? .oneTimeCode : nil)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
        }
    }

    private func answer(accepted: Bool) {
        isPresented = false
        queue.answer(prompt.id, accepted: accepted, typed: accepted ? typed : [])
    }

    private var buttonRole: ButtonRole? {
        switch prompt.style {
        case .destructive: .destructive
        case .notice: .cancel
        case .standard: nil
        }
    }
}

extension View {
    func connectionPrompts(_ queue: ConnectionPromptQueue) -> some View {
        modifier(ConnectionPromptAlert(queue: queue))
    }
}
