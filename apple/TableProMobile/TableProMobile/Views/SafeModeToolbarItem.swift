import SwiftUI
import TableProModels

struct SafeModeToolbarItem: ToolbarContent {
    let level: SafeModeLevel

    var body: some ToolbarContent {
        if let badge = SafeModeBadge(level: level, proof: .current) {
            ToolbarItem(placement: .topBarTrailing) {
                Label(badge.title, systemImage: badge.symbolName)
                    .foregroundStyle(badge.tint == .blocked ? Color.red : Color.orange)
            }
        }
    }
}
