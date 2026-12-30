//
//  CSVExportOptionsView.swift
//  CSVExportPlugin
//

import SwiftUI
import TableProPluginKit

struct CSVExportOptionsView: View {
    @ObservedObject var plugin: CSVExportPlugin
    @Environment(\.exportListsDatabaseObjects) private var listsDatabaseObjects
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var showsAdvancedOptions = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 8) {
                Toggle(String(localized: "Write no value (NULL) as empty", bundle: .main), isOn: $plugin.settings.convertNullToEmpty)
                    .toggleStyle(.checkbox)

                Toggle(String(localized: "Replace line breaks with spaces", bundle: .main), isOn: $plugin.settings.convertLineBreakToSpace)
                    .toggleStyle(.checkbox)

                Toggle(String(localized: "Put column names in the first row", bundle: .main), isOn: $plugin.settings.includeFieldNames)
                    .toggleStyle(.checkbox)

                Toggle("Sanitize formula-like values", isOn: $plugin.settings.sanitizeFormulas)
                    .toggleStyle(.checkbox)
                    .help("""
                        For a file opened in a spreadsheet. Values that would run as formulas, such as those starting \
                        with =, +, - or @, get a leading single quote, which stays in the value for anything that \
                        imports the file.
                        """)
            }

            Divider()
                .padding(.vertical, 4)

            VStack(alignment: .leading, spacing: 10) {
                optionRow(String(localized: "Encoding", bundle: .main)) {
                    Picker(String(localized: "Encoding", bundle: .main), selection: $plugin.settings.encoding) {
                        ForEach(PluginTextEncoding.allCases) { encoding in
                            Text(verbatim: encoding.displayName).tag(encoding)
                        }
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .frame(width: 140, alignment: .trailing)
                }

                Toggle(String(localized: "Add byte order mark for Excel", bundle: .main), isOn: $plugin.settings.writesByteOrderMark)
                    .toggleStyle(.checkbox)
                    .disabled(!plugin.settings.encoding.supportsByteOrderMark)
                    .padding(.leading, 20)
                    .help("Excel on Windows needs this to read UTF-8. Other readers show it as part of the first value.")

                optionRow(String(localized: "Delimiter", bundle: .main)) {
                    Picker(String(localized: "Delimiter", bundle: .main), selection: $plugin.settings.delimiter) {
                        ForEach(CSVDelimiter.allCases) { delimiter in
                            Text(delimiter.displayName).tag(delimiter)
                        }
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .frame(width: 140, alignment: .trailing)
                }

                if listsDatabaseObjects {
                    advancedOptions
                } else {
                    Divider()
                    DisclosureGroup(isExpanded: $showsAdvancedOptions) {
                        VStack(spacing: 10) {
                            advancedOptions
                        }
                        .padding(.top, 6)
                    } label: {
                        HStack {
                            Text(String(localized: "Advanced Options", bundle: .main))
                            let count = plugin.settings.modifiedAdvancedOptionCount
                            if !showsAdvancedOptions && count > 0 {
                                Text(String(format: String(localized: "(%lld modified)", bundle: .main), Int64(count)))
                                    .foregroundStyle(.secondary)
                            }
                            Spacer(minLength: 0)
                        }
                        .frame(minHeight: 20)
                        .contentShape(Rectangle())
                        // macOS DisclosureGroup only wires clicks to its triangle outside Form/List.
                        .onTapGesture {
                            if reduceMotion {
                                showsAdvancedOptions.toggle()
                            } else {
                                withAnimation {
                                    showsAdvancedOptions.toggle()
                                }
                            }
                        }
                    }
                }
            }
        }
        .font(.body)
    }

    @ViewBuilder
    private var advancedOptions: some View {
        optionRow(String(localized: "Quote", bundle: .main)) {
            Picker(String(localized: "Quote", bundle: .main), selection: $plugin.settings.quoteHandling) {
                ForEach(CSVQuoteHandling.allCases) { handling in
                    Text(handling.displayName).tag(handling)
                }
            }
            .pickerStyle(.menu)
            .labelsHidden()
            .frame(width: 140, alignment: .trailing)
        }

        optionRow(String(localized: "Line break", bundle: .main)) {
            Picker(String(localized: "Line break", bundle: .main), selection: $plugin.settings.lineBreak) {
                ForEach(CSVLineBreak.allCases) { lineBreak in
                    Text(lineBreak.displayName).tag(lineBreak)
                }
            }
            .pickerStyle(.menu)
            .labelsHidden()
            .frame(width: 140, alignment: .trailing)
        }

        optionRow(String(localized: "Decimal", bundle: .main)) {
            Picker(String(localized: "Decimal", bundle: .main), selection: $plugin.settings.decimalFormat) {
                ForEach(CSVDecimalFormat.allCases) { format in
                    Text(format.rawValue).tag(format)
                }
            }
            .pickerStyle(.menu)
            .labelsHidden()
            .frame(width: 140, alignment: .trailing)
        }
    }

    private func optionRow<Content: View>(
        _ label: String,
        @ViewBuilder content: () -> Content
    ) -> some View {
        HStack {
            Text(label)
                .foregroundStyle(.primary)
                .frame(width: 80, alignment: .leading)
            Spacer()
            content()
        }
    }
}

// The escape the menu used to show names nothing a reader knows; the system each break comes from does.
private extension CSVLineBreak {
    var displayName: String {
        switch self {
        case .lf: String(localized: "macOS (LF)", bundle: .main)
        case .crlf: String(localized: "Windows (CRLF)", bundle: .main)
        case .cr: String(localized: "Mac OS 9 (CR)", bundle: .main)
        }
    }
}

extension CSVExportPlugin {
    @MainActor
    func settingsView() -> AnyView? {
        AnyView(CSVExportOptionsView(plugin: self))
    }
}
