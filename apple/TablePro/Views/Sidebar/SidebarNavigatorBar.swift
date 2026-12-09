import AppKit

// Xcode's navigator bar: one symbol per navigator, named by its image description for VoiceOver, with a verb-first help tag.
// macOS 27 draws the tabs role at small size; small without the role fills the thumb with the accent color.
@MainActor
internal final class SidebarNavigatorBar: NSSegmentedControl {
    internal static let navigators = SidebarNavigator.allCases

    internal init() {
        super.init(frame: .zero)
        segmentCount = Self.navigators.count
        trackingMode = .selectOne
        segmentDistribution = .fillEqually
        controlSize = adoptTabsRole() ? .small : .regular
        for (index, navigator) in Self.navigators.enumerated() {
            let title = navigator.title
            setImage(
                NSImage(systemSymbolName: navigator.availableSymbolName, accessibilityDescription: title),
                forSegment: index
            )
            setToolTip(navigator.helpTag, forSegment: index)
        }
        setCellAccessibilityLabel(String(localized: "Navigators"))
        setAccessibilityIdentifier("sidebar-navigator-bar")
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("SidebarNavigatorBar does not support NSCoder init")
    }

    // Nil draws no segment selected, which is what a window with no connection shows.
    internal var selectedNavigator: SidebarNavigator? {
        get {
            Self.navigators.indices.contains(selectedSegment) ? Self.navigators[selectedSegment] : nil
        }
        set {
            let index = newValue.flatMap { Self.navigators.firstIndex(of: $0) } ?? -1
            guard selectedSegment != index else { return }
            selectedSegment = index
        }
    }
}

internal extension SidebarNavigator {
    var title: String {
        switch self {
        case .objects: String(localized: "Tables and Views")
        case .queries: String(localized: "Queries")
        case .history: String(localized: "History")
        case .search: String(localized: "Search")
        }
    }

    var helpTag: String {
        switch self {
        case .objects: String(localized: "Show tables and views")
        case .queries: String(localized: "Show saved queries and favorites")
        case .history: String(localized: "Show query history")
        case .search: String(localized: "Find a value in every table")
        }
    }

    var symbolName: String {
        switch self {
        case .objects: "tablecells"
        case .queries: "text.page"
        case .history: "clock"
        case .search: "magnifyingglass"
        }
    }

    // text.page arrived in SF Symbols 6, macOS 15.
    var availableSymbolName: String {
        guard self == .queries, NSImage(systemSymbolName: symbolName, accessibilityDescription: nil) == nil else {
            return symbolName
        }
        return "doc.text"
    }
}
