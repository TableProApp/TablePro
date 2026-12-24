//
//  SplitViewAutosaveName.swift
//  TablePro
//

import Foundation
import TableProUtilities

internal enum SplitViewAutosaveName {
    // Never version this: `NSSplitView` clamps a restored frame to the current minimums, and a new key discards every saved width.
    internal static let base = "com.TablePro.mainSplit"

    // One width for the connections strip in every window, as the main split keeps one sidebar width. Widths saved
    // under the old name were picked when every width showed tiles, so the strip opens once at its list width.
    internal static let workspaceRail = "com.TablePro.workspaceRail.list"

    internal static let historyDrawerPrefix = "HistoryDrawer-"

    // Per connection, not per tab: the query tab branch has no `.id(tab.id)`, so its split view keeps the name it was born with.
    internal static let querySplitPrefix = "QuerySplit-"

    internal static func historyDrawer(connectionId: UUID) -> String {
        "\(historyDrawerPrefix)\(connectionId.uuidString)"
    }

    internal static func querySplit(connectionId: UUID) -> String {
        "\(querySplitPrefix)\(connectionId.uuidString)"
    }

    // AppKit never removes these records itself; none exist where `current` gives no name.
    @MainActor
    internal static func removeRecords(connectionId: UUID) {
        guard current(base) != nil else { return }
        removeRecords(connectionId: connectionId, defaults: .standard)
    }

    internal static func removeRecords(connectionId: UUID, defaults: UserDefaults) {
        for name in [historyDrawer(connectionId: connectionId), querySplit(connectionId: connectionId)] {
            defaults.removeObject(forKey: SplitViewAutosaveKey.key(forAutosaveName: name))
        }
    }

    // The height last saved for the bottom pane of a split under this name.
    @MainActor
    internal static func savedBottomHeight(_ name: String) -> CGFloat? {
        current(name).flatMap { savedBottomHeight($0, defaults: AppStorageEnvironment.shared.defaults) }
    }

    // AppKit writes one "x, y, width, height, collapsed, hidden" for each pane, with zeros for one that never opened.
    internal static func savedBottomHeight(_ name: String, defaults: UserDefaults) -> CGFloat? {
        let frames = defaults.stringArray(forKey: SplitViewAutosaveKey.key(forAutosaveName: name))
        guard let fields = frames?.last?.components(separatedBy: ", "), fields.count > 3,
              let height = Double(fields[3]), height > 0 else { return nil }
        return height
    }

    // Nil in the unit test host, the storage sandbox and a device profile: AppKit files the record in the real standard domain.
    @MainActor
    internal static func current(_ name: String) -> String? {
        let environment = AppStorageEnvironment.shared
        return autosaveName(name, isUnitTestHost: environment.isUnitTestHost, isIsolated: !environment.isProductionStore)
    }

    internal static func autosaveName(_ name: String, isUnitTestHost: Bool, isIsolated: Bool) -> String? {
        isUnitTestHost || isIsolated ? nil : name
    }

    // The same rule for a toolbar, whose arrangement AppKit files as `NSToolbar Configuration <identifier>` in that domain.
    @MainActor
    internal static var allowsAutosave: Bool {
        current(base) != nil
    }

    internal static func allowsAutosave(isUnitTestHost: Bool, isIsolated: Bool) -> Bool {
        autosaveName(base, isUnitTestHost: isUnitTestHost, isIsolated: isIsolated) != nil
    }
}
