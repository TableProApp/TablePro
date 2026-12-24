import SwiftUI

// A placeholder is gone once a field is filled, so the name stands beside the value.
struct LabeledFormField: View {
    enum Input {
        case name
        case identifier(UIKeyboardType)
        case number
        case secret
    }

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @FocusState private var isFocused: Bool
    @Binding private var text: String
    private let title: Text
    private let prompt: Text
    private let input: Input

    init(_ title: LocalizedStringKey, text: Binding<String>, prompt: Text, input: Input = .identifier(.default)) {
        self.init(title: Text(title), text: text, prompt: prompt, input: input)
    }

    init(verbatim title: String, text: Binding<String>, prompt: Text, input: Input = .identifier(.default)) {
        self.init(title: Text(verbatim: title), text: text, prompt: prompt, input: input)
    }

    private init(title: Text, text: Binding<String>, prompt: Text, input: Input) {
        self.title = title
        self._text = text
        self.prompt = prompt
        self.input = input
    }

    var body: some View {
        if dynamicTypeSize.isAccessibilitySize {
            VStack(alignment: .leading, spacing: 4) {
                label
                labeledField
            }
        } else {
            LabeledContent {
                labeledField
                    .multilineTextAlignment(.trailing)
            } label: {
                label
            }
        }
    }

    // The field carries the name for VoiceOver, which would otherwise read it twice.
    private var label: some View {
        title
            .contentShape(Rectangle())
            .onTapGesture { isFocused = true }
            .accessibilityHidden(true)
    }

    private var labeledField: some View {
        field
            .focused($isFocused)
            .foregroundStyle(Color.primary)
            .accessibilityLabel(title)
    }

    @ViewBuilder
    private var field: some View {
        switch input {
        case .name:
            textField
                .textInputAutocapitalization(.never)
        case .identifier(let keyboard):
            textField
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .keyboardType(keyboard)
        case .number:
            textField
                .keyboardType(.numberPad)
        case .secret:
            SecureField(text: $text, prompt: prompt) { title }
        }
    }

    private var textField: some View {
        TextField(text: $text, prompt: prompt) { title }
    }
}
