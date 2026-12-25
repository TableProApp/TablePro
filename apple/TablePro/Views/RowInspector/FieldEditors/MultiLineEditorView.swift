import SwiftUI

internal struct MultiLineEditorView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    @ObservedObject private var dataGridSettings = AppSettingsManager.shared.dataGridSlice
    let context: FieldEditorContext
    var isExpanded = false

    var body: some View {
        FittedEditorContainer(
            text: context.value.wrappedValue,
            font: themeEngine.valueFont,
            range: ResizableFieldMetrics.textHeightRange,
            expandedHeight: isExpanded ? ResizableFieldMetrics.expandedHeight : nil
        ) {
            TextValueEditor(
                text: context.value,
                isEditable: !context.isReadOnly,
                font: themeEngine.valueFont,
                movesFocusOnTab: true,
                style: .code,
                marksInvisibleCharacters: dataGridSettings.value.showInvisibleCharacters,
                documentID: context.documentID.map { AnyHashable($0) }
            )
            .valueWell(clipsContent: true)
            .overlay(alignment: .topLeading) { placeholder }
        }
    }

    @ViewBuilder
    private var placeholder: some View {
        if context.value.wrappedValue.isEmpty, let text = context.emptyStatePlaceholder {
            Text(text)
                .foregroundStyle(.secondary)
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
                .allowsHitTesting(false)
        }
    }
}
