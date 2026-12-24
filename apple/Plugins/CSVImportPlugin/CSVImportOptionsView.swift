//
//  CSVImportOptionsView.swift
//  CSVImportPlugin
//

import SwiftUI
import TableProPluginKit
import TableProTabularIO

struct CSVImportOptionsView: View {
    @ObservedObject var plugin: CSVImportPlugin

    var body: some View {
        HStack(alignment: .top, spacing: 32) {
            Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 10) {
                GridRow {
                    Text("Delimiter:")
                        .gridColumnAlignment(.trailing)
                    Picker(String(localized: "Delimiter", bundle: .main), selection: $plugin.settings.delimiter) {
                        Text("Auto-detect").tag(CSVImportOptions.Delimiter.auto)
                        Text("Comma (,)").tag(CSVImportOptions.Delimiter.comma)
                        Text("Semicolon (;)").tag(CSVImportOptions.Delimiter.semicolon)
                        Text("Tab").tag(CSVImportOptions.Delimiter.tab)
                        Text("Pipe (|)").tag(CSVImportOptions.Delimiter.pipe)
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .frame(width: 170)
                }

                GridRow {
                    Text("Quote character:")
                    Picker(String(localized: "Quote character", bundle: .main), selection: $plugin.settings.quoteCharacter) {
                        Text("Double quote (\")").tag(CSVImportOptions.QuoteCharacter.doubleQuote)
                        Text("Single quote (')").tag(CSVImportOptions.QuoteCharacter.singleQuote)
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .frame(width: 170)
                }

                GridRow {
                    Text("Encoding:")
                    Picker(String(localized: "Encoding", bundle: .main), selection: $plugin.settings.encoding) {
                        Text("Auto-detect").tag(CSVImportOptions.TextEncoding.auto)
                        ForEach(CSVImportOptions.TextEncoding.allCases.filter { $0 != .auto }) { option in
                            Text(verbatim: option.tabularEncoding?.displayName ?? option.rawValue).tag(option)
                        }
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .frame(width: 170)
                }

                GridRow {
                    Text("On error:")
                    Picker(String(localized: "On error", bundle: .main), selection: $plugin.settings.errorHandling) {
                        Text("Stop and Roll Back").tag(ImportErrorHandling.stopAndRollback)
                        Text("Stop and Commit").tag(ImportErrorHandling.stopAndCommit)
                        Text("Skip and Continue").tag(ImportErrorHandling.skipAndContinue)
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .frame(width: 170)
                }

                GridRow {
                    Text(String(localized: "Text for no value (NULL):", bundle: .main))
                    TextField(String(localized: "Text for no value (NULL)", bundle: .main), text: $plugin.settings.nullString, prompt: Text(verbatim: "\\N"))
                        .textFieldStyle(.roundedBorder)
                        .labelsHidden()
                        .frame(width: 170)
                        .help(String(localized: "A value in the file that means no value (NULL), for example \\N.", bundle: .main))
                }
            }

            VStack(alignment: .leading, spacing: 10) {
                Toggle("First row is a header", isOn: $plugin.settings.hasHeaderRow)
                    .help("Use the first row as column names. Turn off to import every row as data.")

                Toggle("Trim leading and trailing spaces", isOn: $plugin.settings.trimWhitespace)

                Toggle(String(localized: "Import empty fields as no value (NULL)", bundle: .main), isOn: $plugin.settings.emptyAsNull)
                    .help(String(localized: "Turn off to import an empty field as empty text.", bundle: .main))

                Toggle(String(localized: "Wrap in transaction", bundle: .main), isOn: $plugin.settings.wrapInTransaction)
                    .disabled(plugin.settings.errorHandling == .skipAndContinue)
                    .help(plugin.settings.errorHandling == .skipAndContinue
                        ? String(localized: "Not available in skip-and-continue mode")
                        : String(localized: "Insert all rows in a single transaction. If any row fails, all changes are rolled back."))

                Toggle("Delete existing rows before import", isOn: $plugin.settings.deleteExistingRows)
                    .help("Remove every row from the target table before inserting the imported rows.")
            }
        }
        .font(.system(size: 13))
    }
}

extension CSVImportPlugin {
    @MainActor
    func settingsView() -> AnyView? {
        AnyView(CSVImportOptionsView(plugin: self))
    }
}
