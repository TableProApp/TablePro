//
//  RecentTabSwitcherView.swift
//  TablePro
//

import SwiftUI

// The list Control-Tab walks, in the same floating panel as Open Quickly. It takes no clicks and no focus:
// the chord held in the window behind it drives it.
internal struct RecentTabSwitcherView: View {
    @ObservedObject var model: RecentTabSwitcherModel

    var body: some View {
        QuickSwitcherGlassGroup {
            ChooserList(
                sections: [ChooserSection(id: "recent", title: nil, items: model.session.candidates)],
                selection: Binding(get: { model.session.highlighted.id }, set: { _ in }),
                accessibilityLabel: String(localized: "Recent Tabs")
            ) { candidate in
                HStack {
                    Label(candidate.title, systemImage: candidate.symbolName)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .layoutPriority(1)

                    Spacer(minLength: 8)

                    if !candidate.detail.isEmpty {
                        Text(candidate.detail)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.head)
                    }
                }
                .accessibilityElement(children: .combine)
            }
            .padding(.vertical, 6)
            .frame(width: RecentTabSwitcherMetrics.width)
            .quickSwitcherSurface(cornerRadius: QuickSwitcherMetrics.cornerRadius)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Text("Recent Tabs"))
    }
}

internal enum RecentTabSwitcherMetrics {
    static let width: CGFloat = 480
}
