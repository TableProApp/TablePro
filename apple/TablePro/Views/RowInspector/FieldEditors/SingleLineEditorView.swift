import SwiftUI
import TableProTheme

internal struct SingleLineEditorView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let context: FieldEditorContext

    @State private var showsDatePicker = false
    @State private var dateBaseline: String?

    var body: some View {
        if context.isReadOnly {
            readOnlyValue
        } else if let parsed = editableDate {
            // The text keeps exact entry (a fraction, an offset, infinity); the button opens the grid's date control (D-15).
            HStack(spacing: 4) {
                textField
                Button(String(localized: "Choose Date"), systemImage: "calendar") {
                    dateBaseline = context.value.wrappedValue
                    showsDatePicker = true
                }
                .labelStyle(.iconControl)
                .buttonStyle(.borderless)
                .help(String(localized: "Choose Date"))
                .accessibilityIdentifier("inspector-date-picker-button")
                .popover(isPresented: $showsDatePicker, arrowEdge: .bottom) {
                    datePicker(parsed)
                }
            }
        } else {
            textField
        }
    }

    private var textField: some View {
        ValueTextField(text: context.value, placeholder: context.placeholderText, font: themeEngine.valueFont)
            .valueWell()
    }

    // A date column's value that reads as a date; NULL, several values or text the parser rejects keep the text alone.
    private var editableDate: ParsedTemporalValue? {
        guard context.columnType.isDateType, context.valueState.placeholder == nil else { return nil }
        return DatabaseDateParser.parse(context.value.wrappedValue)
    }

    // A pick stages as it changes, as typing in the field does, so a click outside keeps it; Cancel puts the text back.
    private func datePicker(_ parsed: ParsedTemporalValue) -> some View {
        let components = DateEditingService.components(for: context.columnType)
        let write: (Date) -> Void = { picked in
            guard picked != parsed.wholeSecond else { return }
            context.value.wrappedValue = DateEditingService.string(from: picked, like: parsed, offered: components)
        }
        return DateTimePickerContentView(
            initialDate: parsed.wholeSecond,
            heading: PopoverEditorHeading(
                column: context.columnName,
                detail: PopoverEditorHeading.detail(
                    type: context.columnType.serverName,
                    zone: parsed.carriesItsOwnZone ? parsed.timeZone : nil
                )
            ),
            components: components,
            timeZone: parsed.timeZone,
            onCommit: { picked in
                write(picked)
                dateBaseline = nil
            },
            onDismiss: {
                if let baseline = dateBaseline {
                    context.value.wrappedValue = baseline
                    dateBaseline = nil
                }
                showsDatePicker = false
            },
            onDraftChange: write
        )
    }

    // A disabled text field takes no first responder, so a read-only value could be neither
    // selected nor copied out of the field. Selectable text is the read-only presentation.
    private var readOnlyValue: some View {
        let value = context.value.wrappedValue
        let placeholder = value.isEmpty ? context.emptyStatePlaceholder : nil
        return Group {
            if let placeholder {
                Text(placeholder)
                    .foregroundStyle(.secondary)
            } else {
                Text(value)
                    .themeForeground(.editorText, native: .primary)
            }
        }
        .textSelection(.enabled)
        .frame(maxWidth: .infinity, minHeight: 16, alignment: .leading)
        .valueWellPadding()
        .valueWell()
    }
}
