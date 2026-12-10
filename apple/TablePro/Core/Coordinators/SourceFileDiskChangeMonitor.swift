//
//  SourceFileDiskChangeMonitor.swift
//  TablePro
//

import Foundation
import TableProUtilities

@MainActor
internal final class SourceFileDiskChangeMonitor {
    typealias StampReader = @Sendable ([URL]) async -> [FileStamp?]

    private struct Probe {
        let tabId: UUID
        let url: URL
        let recordedStamp: FileStamp?

        var lostFile: LostFile? {
            recordedStamp.map { LostFile(tabId: tabId, stamp: $0, url: url) }
        }
    }

    nonisolated struct LostFile: Sendable {
        let tabId: UUID
        let stamp: FileStamp
        let url: URL
    }

    private weak var tabManager: QueryTabManager?
    private let readStamps: StampReader
    private var inFlight: Task<Void, Never>?
    private var needsAnotherPass = false

    init(tabManager: QueryTabManager, readStamps: @escaping StampReader = SourceFileDiskChangeMonitor.readStampsOffMainActor) {
        self.tabManager = tabManager
        self.readStamps = readStamps
    }

    func refresh() {
        guard inFlight == nil else {
            needsAnotherPass = true
            return
        }
        inFlight = Task { await self.runPasses() }
    }

    func waitUntilIdle() async {
        await inFlight?.value
    }

    func cancel() {
        needsAnotherPass = false
        inFlight?.cancel()
    }

    @concurrent
    nonisolated static func readStampsOffMainActor(_ urls: [URL]) async -> [FileStamp?] {
        urls.map(FileStamp.read)
    }

    private func runPasses() async {
        repeat {
            needsAnotherPass = false
            await runPass()
        } while needsAnotherPass && !Task.isCancelled
        inFlight = nil
    }

    private func runPass() async {
        guard let tabManager else { return }
        let probes = tabManager.tabs.compactMap { tab -> Probe? in
            guard let url = tab.content.sourceFileURL else { return nil }
            return Probe(tabId: tab.id, url: url, recordedStamp: tab.content.savedFileStamp)
        }
        guard !probes.isEmpty else { return }
        let stamps = await readStamps(probes.map(\.url))
        guard !Task.isCancelled else { return }
        // A missing file is looked for where it went, off the main actor: a network volume can block a lookup.
        let lost = zip(probes, stamps).compactMap { probe, stamp in stamp == nil ? probe.lostFile : nil }
        let found = lost.isEmpty ? [] : await Self.findMovesOffMainActor(lost)
        guard !Task.isCancelled else { return }
        var moves: [UUID: URL] = [:]
        for (file, url) in zip(lost, found) {
            if let url { moves[file.tabId] = url }
        }
        for (probe, stamp) in zip(probes, stamps) {
            apply(stamp, movedTo: moves[probe.tabId], to: probe)
        }
    }

    @concurrent
    nonisolated static func findMovesOffMainActor(_ lost: [LostFile]) async -> [URL?] {
        lost.map { SourceFileMove.currentURL(of: $0.stamp, formerly: $0.url) }
    }

    private func apply(_ stamp: FileStamp?, movedTo moved: URL?, to probe: Probe) {
        guard let tabManager,
              let tab = tabManager.tabs.first(where: { $0.id == probe.tabId }),
              tab.content.sourceFileURL == probe.url,
              tab.content.savedFileStamp == probe.recordedStamp else { return }
        var settled = tab.content
        let detected = FileTabBaseline.diskChange(in: settled, current: stamp)
        if case .missing = detected, let moved {
            follow(tab, from: probe.url, to: moved)
            return
        }
        // With no edits to lose, the file's new text simply shows, as a document app reverts a clean document.
        if case .modified = detected, !tab.content.isFileDirty, let loaded = FileTextLoader.load(probe.url) {
            tabManager.mutate(tabId: probe.tabId) { FileTabBaseline.adopt(loaded, into: &$0.content) }
            return
        }
        FileTabBaseline.settle(detected, in: &settled)
        guard settled.diskChange != tab.content.diskChange
            || settled.dismissedDiskChange != tab.content.dismissedDiskChange else { return }
        tabManager.mutate(tabId: probe.tabId) { mutable in
            mutable.content.diskChange = settled.diskChange
            mutable.content.dismissedDiskChange = settled.dismissedDiskChange
        }
    }

    // A file renamed or moved on its volume keeps its tab, and a tab still named after the file takes the new name.
    private func follow(_ tab: QueryTab, from old: URL, to moved: URL) {
        guard let tabManager else { return }
        let renames = tab.title == QueryTab.fileDisplayTitle(for: old)
        tabManager.mutate(tabId: tab.id) { mutable in
            mutable.content.sourceFileURL = moved
            mutable.content.diskChange = nil
            mutable.content.dismissedDiskChange = nil
            if renames { mutable.title = QueryTab.fileDisplayTitle(for: moved) }
        }
        if renames { tabManager.markTabRenamed(tab.id) }
    }
}
