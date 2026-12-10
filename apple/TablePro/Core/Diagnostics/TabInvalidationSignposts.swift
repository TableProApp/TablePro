import Foundation
import os

/// Counts the window-wide invalidation passes one tab change triggers, so a benchmark or a test can
/// prove the target of #4529: one pass when the tab arrives and one when the rows land, not one per
/// sub-write.
///
/// Off by default: `record` is a bool check and a return, so it stays compiled into Release at no cost.
/// A benchmark turns it on with `TABLEPRO_TAB_INVALIDATION_COUNT=1`; a test flips `isCounting` itself.
/// When on, each pass is also an Instruments event under Points of Interest.
@MainActor
internal final class TabInvalidationSignposts {
    internal static let shared = TabInvalidationSignposts()

    internal enum Pass: String {
        case managerPublish
        case tabStripRefresh
        case toolbarValidate
        case editorAreaApply
    }

    internal var isCounting = ProcessInfo.processInfo.environment["TABLEPRO_TAB_INVALIDATION_COUNT"] == "1"

    private let signposter = OSSignposter(subsystem: "com.TablePro", category: .pointsOfInterest)
    private var counts: [Pass: Int] = [:]

    internal func record(_ pass: Pass) {
        guard isCounting else { return }
        counts[pass, default: 0] += 1
        signposter.emitEvent("TabInvalidation", id: .exclusive, "\(pass.rawValue, privacy: .public)")
    }

    internal func count(of pass: Pass) -> Int { counts[pass] ?? 0 }

    internal func reset() { counts.removeAll() }
}
