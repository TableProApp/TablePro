import AppKit
import SwiftUI

extension NSControl {
    // A pull-down, and a segmented control in the tabs role, hand assistive clients their cell, which ignores a label
    // set on the control and reads the face image's symbol name instead.
    func setCellAccessibilityLabel(_ label: String) {
        setAccessibilityLabel(label)
        cell?.setAccessibilityLabel(label)
    }
}

extension View {
    // A SwiftUI menu drops a label set on it on macOS 27; only a containing element publishes one. Modifiers above
    // this one, such as an identifier or a value, stay on the menu itself.
    func menuAccessibilityLabel(_ label: String) -> some View {
        accessibilityElement(children: .contain)
            .accessibilityLabel(label)
    }
}
