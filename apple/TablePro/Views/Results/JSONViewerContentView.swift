//
//  JSONViewerContentView.swift
//  TablePro
//

import SwiftUI

// A JSON value the cell cannot write: the same shell with no footer actions, since closing it loses nothing.
struct JSONViewerContentView: View {
    let heading: PopoverEditorHeading
    var onOpenInWindow: ((String) -> Void)?

    @State private var text: String

    init(
        initialValue: String?,
        heading: PopoverEditorHeading,
        onOpenInWindow: ((String) -> Void)? = nil
    ) {
        self.heading = heading
        self.onOpenInWindow = onOpenInWindow
        self._text = State(initialValue: initialValue ?? "")
    }

    var body: some View {
        JSONViewerView(
            text: $text,
            isEditable: false,
            chrome: .popover(heading, onOpenInWindow: onOpenInWindow)
        )
        .frame(width: 560)
        .frame(minHeight: 200, idealHeight: 360, maxHeight: 480)
    }
}
