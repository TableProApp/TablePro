//
//  PhpSerializedFieldView.swift
//  TablePro
//

import SwiftUI

internal struct PhpSerializedFieldView: View {
    let context: FieldEditorContext
    var isExpanded = false

    // A cap of 200 pt left the tree a sliver under its two bars, so the floor keeps four rows under them.
    var body: some View {
        PhpViewerView(rawValue: context.value.wrappedValue)
            .valueWell(clipsContent: true)
            .frame(height: isExpanded ? ResizableFieldMetrics.expandedHeight : ResizableFieldMetrics.defaultPhpHeight)
    }
}
