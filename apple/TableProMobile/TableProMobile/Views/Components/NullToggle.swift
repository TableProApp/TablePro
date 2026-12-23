import SwiftUI

struct NullToggle: View {
    let columnName: String
    let isNull: Bool
    let toggle: () -> Void

    var body: some View {
        Toggle(isOn: Binding(get: { isNull }, set: { _ in toggle() })) {
            Text("NULL")
                .touchTargetLabel()
        }
        .toggleStyle(.button)
        .accessibilityLabel(Text(verbatim: Self.accessibilityLabel(columnName: columnName)))
    }

    static func accessibilityLabel(columnName: String) -> String {
        String(format: String(localized: "NULL for %@"), columnName)
    }
}
