//
//  MenuItemLabel.swift
//  TablePro
//

import SwiftUI

// The label of a menu's button or toggle with a secondary line, which SwiftUI hands to NSMenuItem's subtitle and
// VoiceOver reads after the title. macOS 14 can drop a subtitle (NSMenuItem.h), so before 15 the row is one line.
struct MenuItemLabel: View {
    let title: String
    let subtitle: String

    var body: some View {
        if #available(macOS 15.0, *) {
            Text(title)
            Text(verbatim: subtitle)
        } else {
            Text(verbatim: Self.singleLine(title: title, subtitle: subtitle))
        }
    }

    nonisolated static func singleLine(title: String, subtitle: String) -> String {
        subtitle.isEmpty ? title : "\(title)  \(subtitle)"
    }
}
