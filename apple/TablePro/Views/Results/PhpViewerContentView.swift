//
//  PhpViewerContentView.swift
//  TablePro
//

import SwiftUI

struct PhpViewerContentView: View {
    let initialValue: String?
    let heading: PopoverEditorHeading
    var onOpenInWindow: ((String) -> Void)?

    var body: some View {
        PhpViewerView(
            rawValue: initialValue ?? "",
            chrome: .popover(heading, onOpenInWindow: onOpenInWindow)
        )
        .frame(width: 560)
        .frame(minHeight: 200, idealHeight: 360, maxHeight: 480)
    }
}
