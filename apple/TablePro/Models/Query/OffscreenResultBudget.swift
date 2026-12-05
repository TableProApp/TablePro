//
//  OffscreenResultBudget.swift
//  TablePro
//

import Foundation
import TableProUtilities

// One app-wide budget on the memory results keep off screen (#4556, ADR 0063). Every finished result that is not the one
// on screen in its window's selected tab counts: background tabs, a run's other results, pinned results, across every
// window and connection. When the off-screen total passes the budget the least-recently-shown results spill: the core
// store writes their rows to a file under the caches directory and maps them back read-only, freeing the heap. A
// returning tab reads the rows back with no query, so the #3848 contract holds. Staged edits live in the Swift overlay,
// not the store, so they never spill. A result still filling, already spilled, or holding a value no typed lane keeps
// stays resident.
@MainActor
final class OffscreenResultBudget {
    static let shared = OffscreenResultBudget()

    // Spilling writes rows to disk, so it runs off the main actor, like the reaper's off-main release.
    private let spillQueue = DispatchQueue(label: "com.TablePro.result-spill", qos: .utility)
    // When each result was last on screen, by id. A result never shown is absent and sorts oldest, so it spills first.
    private var lastShown: [UUID: Date] = [:]
    private let budget: UInt64
    private let cacheDirectory: URL?
    private let coordinators: @MainActor () -> [MainContentCoordinator]
    private let clock: () -> Date

    init(
        budget: UInt64 = GridDisplayCacheBudget.offscreenResultBytes(),
        cacheDirectory: URL? = OffscreenResultBudget.defaultCacheDirectory(),
        coordinators: @escaping @MainActor () -> [MainContentCoordinator] = { WindowManager.shared.hostedCoordinators() },
        clock: @escaping () -> Date = Date.init
    ) {
        self.budget = budget
        self.cacheDirectory = cacheDirectory
        self.coordinators = coordinators
        self.clock = clock
    }

    // Walks every window's results and spills the least-recently-shown off-screen ones that put the total over budget.
    // Cheap when under: a sum and a count, no spill. Safe to call on any tab or result switch.
    func reconcile() {
        guard let cacheDirectory else { return }
        var candidates: [(id: UUID, bytes: UInt64, store: StoredResult)] = []
        var present: Set<UUID> = []
        let now = clock()

        for coordinator in coordinators() {
            let onScreenTab = coordinator.tabManager.selectedTab
            let onScreenTabId = onScreenTab?.id
            let onScreenResultId = onScreenTab?.display.activeResultSetId
            for tab in coordinator.tabManager.tabs {
                for result in tab.display.resultSets {
                    present.insert(result.id)
                    // The one result on screen in this window's selected tab never spills and keeps its stamp fresh.
                    if tab.id == onScreenTabId, result.id == onScreenResultId {
                        lastShown[result.id] = now
                        continue
                    }
                    guard let store = result.tableRows.store, store.isFinished, !store.isSpilled else { continue }
                    candidates.append((id: result.id, bytes: store.heldBytes, store: store))
                }
            }
        }
        lastShown = lastShown.filter { present.contains($0.key) }

        let ids = Self.spillOrder(candidates: candidates.map { ($0.id, $0.bytes) }, budget: budget, lastShown: lastShown)
        guard !ids.isEmpty else { return }
        let wanted = Set(ids)
        let targets = candidates.filter { wanted.contains($0.id) }.map(\.store)
        let directory = cacheDirectory.path
        spillQueue.async {
            // Revalidated here, not trusted from the main-actor snapshot: a result read, unspilled or spilled by an
            // earlier reconcile between the snapshot and this run is skipped. `spill` is itself a no-op on any it still
            // cannot take.
            for store in targets where store.isFinished && !store.isSpilled {
                _ = store.spill(toCacheDir: directory)
            }
        }
    }

    // The ids to spill so the off-screen total drops to the budget, least-recently-shown first. Pure, so a test drives it
    // without a window. An unshown result sorts oldest.
    static func spillOrder(
        candidates: [(id: UUID, bytes: UInt64)],
        budget: UInt64,
        lastShown: [UUID: Date]
    ) -> [UUID] {
        var total = candidates.reduce(UInt64(0)) { $0 + $1.bytes }
        guard total > budget else { return [] }
        let ordered = candidates.sorted { (lastShown[$0.id] ?? .distantPast) < (lastShown[$1.id] ?? .distantPast) }
        var ids: [UUID] = []
        for candidate in ordered {
            guard total > budget else { break }
            ids.append(candidate.id)
            total -= min(total, candidate.bytes)
        }
        return ids
    }

    static func defaultCacheDirectory() -> URL? {
        guard let base = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first else { return nil }
        let directory = base
            .appendingPathComponent("com.TablePro", isDirectory: true)
            .appendingPathComponent("ResultSpill", isDirectory: true)
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        return directory
    }
}
