//
//  ResultStatusPresentation.swift
//  TablePro
//

import CoreGraphics

// `ViewThatFits` picks the widest tier whose ideal width fits; a bar wider than its pane centred the tab column past both edges.
enum StatusBarTier: CaseIterable {
    case regular
    // The result set chooser counts in figures ("2/4") instead of spelling its title out.
    case compact
}

struct ResultStatusPresentation: Equatable {
    // The chooser never leaves the bar: Pin and Close live in its menu and have no other one-click route.
    let resultSetMenuIsSpelledOut: Bool

    init(tier: StatusBarTier) {
        switch tier {
        case .regular:
            resultSetMenuIsSpelledOut = true
        case .compact:
            resultSetMenuIsSpelledOut = false
        }
    }
}

enum StatusBarLayoutMetrics {
    // A constant, not the sentence's width: `ViewThatFits` chooses on ideal size, so a wordy message would drop the tier.
    static let readoutIdealWidth: CGFloat = 120
}
