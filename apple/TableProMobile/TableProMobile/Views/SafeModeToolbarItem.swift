import SwiftUI
import TableProModels
import TableProUIModels

// Neutral, as the state is no warning. A bar shows the symbol alone, so a tap says what it means. A menu and not a
// popover: a popover would close the results sheet that stands over the query editor.
struct SafeModeToolbarItem: ToolbarContent {
    let level: SafeModeLevel

    var body: some ToolbarContent {
        if let badge = SafeModeBadge(level: level, proof: .current) {
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Section("Safe Mode") {
                        // The level in use, checked. A plain Text in a menu is dimmed until it's hard to read.
                        Toggle(isOn: .constant(true)) {
                            Text(verbatim: badge.title)
                            Text(verbatim: level.presentation.detail)
                        }
                    }
                } label: {
                    Label(badge.title, systemImage: badge.symbolName)
                }
                .tint(.primary)
                // In the label, as a bar button drops an accessibility value.
                .accessibilityLabel(Text(verbatim: "\(String(localized: "Safe Mode")), \(badge.title)"))
            }
        }
    }
}
