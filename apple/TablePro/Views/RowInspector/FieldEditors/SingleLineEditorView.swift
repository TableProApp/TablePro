import SwiftUI
import TableProTheme

internal struct SingleLineEditorView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let context: FieldEditorContext

    var body: some View {
        if context.isReadOnly {
            readOnlyValue
        } else if let parsed = editableDate {
            // The grid's date control, so a date edits the same way in the cell and here (D-15).
            HStack {
                SystemDatePicker(
                    date: dateBinding(parsed),
                    components: DateEditingService.components(for: context.columnType),
                    timeZone: parsed.timeZone
                )
                .fixedSize()
                .accessibilityLabel(context.columnName)
                .accessibilityIdentifier("inspector-date-picker")
                Spacer(minLength: 0)
            }
        } else {
            ValueTextField(text: context.value, placeholder: context.placeholderText, font: themeEngine.valueFont)
                .valueWell()
        }
    }

    // A date column's value that reads as a date; NULL, several values or text the parser rejects keep the text field.
    private var editableDate: ParsedTemporalValue? {
        guard context.columnType.isDateType, context.valueState.placeholder == nil else { return nil }
        return DatabaseDateParser.parse(context.value.wrappedValue)
    }

    // Written back in the spelling it arrived in, as the grid's popover writes it.
    private func dateBinding(_ parsed: ParsedTemporalValue) -> Binding<Date> {
        Binding(
            get: { parsed.wholeSecond },
            set: { picked in
                guard picked != parsed.wholeSecond else { return }
                context.value.wrappedValue = DateEditingService.string(
                    from: picked,
                    like: parsed,
                    offered: DateEditingService.components(for: context.columnType)
                )
            }
        )
    }

    /// A disabled text field takes no first responder, so a read-only value could be neither
    /// selected nor copied out of the field. Selectable text is the read-only presentation.
    private var readOnlyValue: some View {
        let value = context.value.wrappedValue
        let placeholder = value.isEmpty ? context.emptyStatePlaceholder : nil
        return Group {
            if let placeholder {
                Text(placeholder)
                    .foregroundStyle(.tertiary)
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
