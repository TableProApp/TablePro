import SwiftUI

struct DataGridSection: View {
    static let pageSizes = [100, 500, 1_000, 5_000, 10_000]
    static let exactCountThresholds = [1_000, 10_000, 100_000, 1_000_000, Int.max]
    static let queryResultLimits = [100, 1_000, 5_000, 10_000, 50_000, 100_000, 500_000]
    static let resultSetsKept = [0, 10, 20, 50, 100, 200, 500, 1_000]

    @Binding var settings: DataGridSettings
    let valueColors: SettingsSlice<ValueColorSettings>
    let editor: SettingsSlice<EditorSettings>

    var body: some View {
        Section {
            Picker(selection: $settings.rowHeight) {
                ForEach(DataGridRowHeight.allCases) { height in
                    Text(height.displayName).tag(height)
                }
            } label: {
                SettingsRowLabel(.rowHeight)
            }
            .accessibilityIdentifier("data-row-height-picker")
            .settingsRow(.rowHeight)

            Toggle(isOn: $settings.showAlternateRows) { SettingsRowLabel(.alternateRows) }
                .accessibilityIdentifier("data-alternate-rows-toggle")
                .settingsRow(.alternateRows)

            Toggle(isOn: $settings.showRowNumbers) { SettingsRowLabel(.rowNumbers) }
                .accessibilityIdentifier("data-row-numbers-toggle")
                .settingsRow(.rowNumbers)

            Toggle(isOn: $settings.wrapText) { SettingsRowLabel(.wrapText) }
                .accessibilityIdentifier("data-wrap-text-toggle")
                .settingsRow(.wrapText)

            Toggle(isOn: $settings.showInvisibleCharacters) { SettingsRowLabel(.gridInvisibles) }
                .accessibilityIdentifier("data-invisible-characters-toggle")
                .settingsRow(.gridInvisibles)

            Toggle(isOn: $settings.autoShowInspector) { SettingsRowLabel(.autoInspector) }
                .accessibilityIdentifier("data-auto-inspector-toggle")
                .settingsRow(.autoInspector)
        } header: {
            Text("Grid")
        }

        Section {
            Picker(selection: $settings.dateFormat) {
                ForEach(DateFormatOption.allCases) { format in
                    Text(format.displayName).tag(format)
                }
            } label: {
                SettingsRowLabel(.dateFormat)
            }
            .accessibilityIdentifier("data-date-format-picker")
            .settingsRow(.dateFormat)

            SettingsTextField(
                "NULL display",
                subtitle: "Up to \(SettingsValidationRules.nullDisplayMaxLength) characters",
                text: $settings.nullDisplay,
                prompt: Text(verbatim: "NULL"),
                validate: DataGridSettings.nullDisplayValidationError(for:),
                normalize: DataGridSettings.normalizedNullDisplay(_:)
            )
            .accessibilityIdentifier("data-null-display-field")
            .settingsRow(.nullDisplay)

            ColorValuesByTypeToggle(valueColors: valueColors)

            Toggle(isOn: $settings.enableSmartValueDetection) { SettingsRowLabel(.smartDetection) }
                .accessibilityIdentifier("data-smart-detection-toggle")
                .settingsRow(.smartDetection)

            JSONViewModePicker(editor: editor)
        } header: {
            Text("Values")
        }

        Section {
            Picker(selection: $settings.defaultSortBehavior) {
                ForEach(DefaultSortBehavior.allCases) { behavior in
                    Text(behavior.displayName).tag(behavior)
                }
            } label: {
                SettingsRowLabel(.defaultSort)
            }
            .accessibilityIdentifier("data-default-sort-picker")
            .settingsRow(.defaultSort)

            Picker(selection: $settings.defaultSortDirection) {
                ForEach(SortDirection.allCases) { direction in
                    Text(direction.displayName).tag(direction)
                }
            } label: {
                SettingsRowLabel(.sortDirection)
            }
            .accessibilityIdentifier("data-sort-direction-picker")
            .settingsRow(.sortDirection)
        } header: {
            Text("Sorting")
        }

        Section {
            Picker(selection: $settings.rowCopyFormat) {
                ForEach(RowCopyFormat.allCases) { format in
                    Text(format.displayName).tag(format)
                }
            } label: {
                SettingsRowLabel(.copyRowsAs)
            }
            .accessibilityIdentifier("data-copy-format-picker")
            .settingsRow(.copyRowsAs)
        } header: {
            Text("Copying")
        }

        Section {
            Picker(selection: $settings.defaultPageSize) {
                SettingsChoiceItems(Self.pageSizes, including: settings.defaultPageSize) { size in
                    Text(Self.rowsTitle(size))
                }
            } label: {
                SettingsRowLabel(.pageSize)
            }
            .accessibilityIdentifier("data-page-size-picker")
            .settingsRow(.pageSize)

            Picker(selection: $settings.countRowsIfEstimateLessThan) {
                SettingsChoiceItems(Self.exactCountThresholds, including: settings.countRowsIfEstimateLessThan) { threshold in
                    Text(Self.exactCountTitle(threshold))
                }
            } label: {
                SettingsRowLabel(.exactRowCount)
            }
            .accessibilityIdentifier("data-exact-count-picker")
            .settingsRow(.exactRowCount)

            Picker(selection: Self.queryResultLimitBinding($settings)) {
                Text("No limit").tag(Int?.none)
                Divider()
                SettingsChoiceItems(
                    Self.queryResultLimits.map { Optional($0) },
                    including: settings.queryResultLimit ?? Self.queryResultLimits.first
                ) { limit in
                    Text(Self.rowsTitle(limit ?? 0))
                }
            } label: {
                SettingsRowLabel(.queryResultLimit)
            }
            .accessibilityIdentifier("data-result-limit-picker")
            .settingsRow(.queryResultLimit)

            Picker(selection: $settings.resultSetsKeptPerRun) {
                SettingsChoiceItems(Self.resultSetsKept, including: settings.resultSetsKeptPerRun) { count in
                    Text(Self.resultSetsKeptTitle(count))
                }
            } label: {
                SettingsRowLabel(.resultsKeptPerRun)
            }
            .accessibilityIdentifier("data-results-kept-picker")
            .settingsRow(.resultsKeptPerRun)
        } header: {
            Text("Pages and Limits")
        }
    }

    // Limit and switch change together in one write, so neither is seen without the other.
    static func queryResultLimitBinding(_ settings: Binding<DataGridSettings>) -> Binding<Int?> {
        Binding(
            get: { settings.wrappedValue.queryResultLimit },
            set: { settings.wrappedValue = settings.wrappedValue.withQueryResultLimit($0) }
        )
    }

    static func rowsTitle(_ count: Int) -> String {
        String(AttributedString(localized: "^[\(count) row](inflect: true)").characters)
    }

    static func exactCountTitle(_ threshold: Int) -> String {
        guard threshold != Int.max else { return String(localized: "Always") }
        return String(AttributedString(localized: "Under ^[\(threshold) row](inflect: true)").characters)
    }

    static func resultSetsKeptTitle(_ count: Int) -> String {
        count == 0 ? String(localized: "No limit") : SettingsFormat.count(count)
    }
}

// Each row below follows only its own category, so a write elsewhere never redraws the grid rows.
private struct ColorValuesByTypeToggle: View {
    @ObservedObject var valueColors: SettingsSlice<ValueColorSettings>

    var body: some View {
        // ThemeValueColorsNote names this label.
        Toggle(isOn: $valueColors.value.colorsValuesByType) {
            SettingsRowLabel(.colorValuesByType)
        }
        .accessibilityIdentifier("color-values-by-type-toggle")
        .settingsRow(.colorValuesByType)
    }
}

private struct JSONViewModePicker: View {
    @ObservedObject var editor: SettingsSlice<EditorSettings>

    var body: some View {
        Picker(selection: $editor.value.jsonViewerPreferredMode) {
            Text("Text").tag(JSONViewMode.text)
            Text("Tree").tag(JSONViewMode.tree)
        } label: {
            SettingsRowLabel(.defaultJSONView)
        }
        .accessibilityIdentifier("data-json-view-picker")
        .settingsRow(.defaultJSONView)
    }
}
