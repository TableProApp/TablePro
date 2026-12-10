//
//  PhpSerializedFieldView.swift
//  TablePro
//

import SwiftUI

internal struct PhpSerializedFieldView: View {
    let context: FieldEditorContext
    var onPopOut: ((String) -> Void)?
    var isExpanded = false

    // Sized and resized as the JSON field is: a cap of 200 pt left the tree a sliver under its two bars.
    var body: some View {
        ResizableEditorContainer(
            column: context.columnName,
            defaultHeight: ResizableFieldMetrics.defaultPhpHeight,
            range: ResizableFieldMetrics.phpHeightRange,
            expandedHeight: isExpanded ? ResizableFieldMetrics.expandedHeight : nil
        ) {
            PhpViewerView(
                rawValue: context.value.wrappedValue,
                onPopOut: onPopOut
            )
            .valueWell(clipsContent: true)
        }
    }
}
