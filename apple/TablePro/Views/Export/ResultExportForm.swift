import SwiftUI
import TableProPluginKit

// The export sheet's form for one result: which rows, which format, and that format's options.
internal struct ResultExportForm<FormatPicker: View, Options: View>: View {
    let choices: [ExportRowChoice]
    @Binding var choiceId: String?
    // Nil when the format names no table, or names one per result set.
    let sqlTableName: Binding<String>?
    // The sheet can't be taller than the screen it is on.
    let screenHeight: CGFloat?
    @ViewBuilder let formatPicker: FormatPicker
    @ViewBuilder let options: Options

    @State private var contentHeight: CGFloat = 320

    private var choice: ExportRowChoice? {
        choices.first { $0.id == choiceId }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 10, verticalSpacing: 10) {
                    GridRow {
                        Text("Rows:")
                            .gridColumnAlignment(.trailing)
                        rows
                    }
                    GridRow {
                        Text("Format:")
                        formatPicker
                            .labelsHidden()
                    }
                    if let sqlTableName {
                        GridRow {
                            Text("Table:")
                            TextField("Table name", text: sqlTableName)
                                .labelsHidden()
                                .textFieldStyle(.roundedBorder)
                                .accessibilityIdentifier("export-sql-table-name")
                        }
                    }
                }
                if let choice, let notice = choice.notice {
                    NoticeLabel(notice, severity: choice.noticeSeverity)
                        .font(.subheadline)
                }
                Divider()
                options
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .onGeometryChange(for: CGFloat.self) { $0.size.height.rounded(.up) } action: {
                contentHeight = $0
            }
        }
        .frame(width: 420, height: min(contentHeight, heightLimit))
    }

    // Leaves room for the sheet's title and buttons and the window's toolbar above it.
    private var heightLimit: CGFloat {
        min(540, max(240, (screenHeight ?? 768) - 250))
    }

    @ViewBuilder
    private var rows: some View {
        if choices.count == 1, let only = choices.first {
            Text(verbatim: only.title)
        } else {
            Picker("Rows:", selection: $choiceId) {
                ForEach(choices) { choice in
                    Text(verbatim: choice.title).tag(Optional(choice.id))
                }
            }
            .labelsHidden()
            .pickerStyle(.radioGroup)
            .accessibilityIdentifier("export-result-scope")
        }
    }
}

// A format's own options can change its file extension, and with it whether its text can be copied.
internal struct ExportCopyButton: View {
    let plugin: (any ExportFormatPlugin)?
    let isDisabled: Bool
    let refusal: () -> String?
    let copy: () -> Void

    var body: some View {
        if let observed = plugin as? any ObservableObject {
            AnyView(Self.observing(observed) { button })
        } else {
            button
        }
    }

    private var button: some View {
        let refusal = refusal()
        return Button("Copy", action: copy)
            .secondaryActionStyle()
            .disabled(isDisabled || refusal != nil)
            .help(refusal ?? String(localized: "Copy to clipboard"))
            .accessibilityIdentifier("export-copy")
    }

    private static func observing(_ plugin: some ObservableObject, content: @escaping () -> some View) -> any View {
        Observing(plugin: plugin, content: content)
    }

    private struct Observing<Plugin: ObservableObject, Content: View>: View {
        @ObservedObject var plugin: Plugin
        let content: () -> Content

        var body: some View { content() }
    }
}
