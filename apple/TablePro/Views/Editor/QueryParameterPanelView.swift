//
//  QueryParameterPanelView.swift
//  TablePro
//

import SwiftUI

extension QueryParameterType {
    var displayName: String {
        switch self {
        case .string: return String(localized: "String")
        case .integer: return String(localized: "Integer")
        case .decimal: return String(localized: "Decimal")
        case .date: return String(localized: "Date")
        case .boolean: return String(localized: "Boolean")
        }
    }
}

struct QueryParameterPanelView: View {
    @Binding var parameters: [QueryParameter]
    var onRun: (() -> Void)?
    var onDismiss: () -> Void

    // Past this many rows the form scrolls, so the editor above keeps its room.
    private static let visibleRowLimit = 5

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            header
            if parameters.count > Self.visibleRowLimit {
                ScrollView { form }
                    .frame(maxHeight: 220)
            } else {
                form
            }
        }
        .padding(.horizontal)
        .padding(.vertical, 10)
        .paneBarBackground(Color(nsColor: .windowBackgroundColor))
    }

    private var header: some View {
        HStack {
            Text("Parameters")
                .font(.headline)

            Spacer()

            Button(String(localized: "Clear All"), action: clearAllValues)
                .secondaryActionStyle()

            if let onRun {
                Button(String(localized: "Run"), action: onRun)
                    .primaryActionStyle()
                    .accessibilityIdentifier("query-parameter-run")
            }

            Button(String(localized: "Close parameter panel"), systemImage: "xmark", action: onDismiss)
                .labelStyle(.iconControl)
                .buttonStyle(.borderless)
                .help(String(localized: "Close parameter panel"))
        }
    }

    private var form: some View {
        Form {
            ForEach(parameters) { parameter in
                QueryParameterRowView(
                    parameter: Binding(
                        get: {
                            parameters.first(where: { $0.id == parameter.id }) ?? parameter
                        },
                        set: { newValue in
                            if let idx = parameters.firstIndex(where: { $0.id == parameter.id }) {
                                parameters[idx] = newValue
                            }
                        }
                    ),
                    onSubmit: onRun
                )
            }
        }
        .formStyle(.columns)
    }

    // One write: the binding reads the tab as it was at render, so a write per row starts each from the old values.
    func clearAllValues() {
        parameters = parameters.map { parameter in
            var cleared = parameter
            cleared.value = ""
            return cleared
        }
    }
}

struct QueryParameterRowView: View {
    @Binding var parameter: QueryParameter
    var onSubmit: (() -> Void)?

    var body: some View {
        LabeledContent {
            HStack {
                TextField(String(localized: "Value"), text: $parameter.value, prompt: Text(parameter.type.displayName))
                    .labelsHidden()
                    .disabled(parameter.isNull)
                    .onSubmit { onSubmit?() }
                    .accessibilityLabel(Text(verbatim: ":\(parameter.name)"))
                    .accessibilityIdentifier("query-parameter-value-\(parameter.name)")

                Picker(String(localized: "Type"), selection: $parameter.type) {
                    ForEach(QueryParameterType.allCases, id: \.self) { paramType in
                        Text(paramType.displayName).tag(paramType)
                    }
                }
                .pickerStyle(.menu)
                .labelsHidden()
                .fixedSize()

                Toggle("NULL", isOn: $parameter.isNull)
                    .toggleStyle(.checkbox)
            }
        } label: {
            Text(verbatim: ":\(parameter.name)")
                .monospaced()
                .lineLimit(1)
        }
    }
}

#Preview("Parameter Panel") {
    QueryParameterPanelView(
        parameters: .constant([
            QueryParameter(name: "user_id", value: "42", type: .integer),
            QueryParameter(name: "name", value: "John", type: .string),
            QueryParameter(name: "created_at", type: .date, isNull: true)
        ]),
        onDismiss: {}
    )
    .frame(width: 600)
}
