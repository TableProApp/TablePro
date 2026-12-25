//
//  RowInspectorState.swift
//  TablePro
//

import Combine
import Foundation
import TableProUIModels

@MainActor
internal final class RowInspectorState: ObservableObject {
    private let connectionId: UUID?
    private let defaults: UserDefaults

    @Published internal var viewMode: InspectorViewMode {
        didSet {
            guard let connectionId else { return }
            defaults.set(viewMode.rawValue, forKey: Self.viewModeKey(connectionId))
        }
    }

    // Fed here, not from the JSON view's `onChange`, which ran a render late and flickered the previous row's tree.
    @Published internal var context: RowInspectorContext = .empty {
        didSet {
            guard context != oldValue else { return }
            jsonViewModel.update(snapshot: context.jsonRow)
        }
    }

    // `MainSplitViewController` is the only writer.
    @Published internal private(set) var isOnScreen = false

    @Published internal var valueReadFailure: InspectorValueReadFailure?

    // The History navigator's selection, shown over the row until a row, a tab or another navigator is picked.
    @Published internal var historyInspection: HistoryInspection?

    // A selection of several rows edits one field across all of them; each field says whether they disagree.
    internal let editState = MultiRowEditState()

    // Held here so switching to Fields and back keeps the reader's expansions and fetched rows.
    internal let jsonViewModel = JSONRowInspectorViewModel()

    internal init(connectionId: UUID? = nil, defaults: UserDefaults = AppStorageEnvironment.shared.defaults) {
        self.connectionId = connectionId
        self.defaults = defaults
        if let connectionId,
           let raw = defaults.string(forKey: Self.viewModeKey(connectionId)),
           let mode = InspectorViewMode(rawValue: raw) {
            self.viewMode = mode
        } else {
            self.viewMode = .fields
        }
    }

    internal func setOnScreen(_ value: Bool) {
        guard isOnScreen != value else { return }
        isOnScreen = value
    }

    internal func teardown() {
        jsonViewModel.releaseData()
        editState.releaseData()
        context = .empty
        valueReadFailure = nil
    }

    // Only over the row it was read for: the failure outlives a selection of several rows, which reads nothing.
    internal var shownValueReadFailure: ErrorPresentation? {
        guard let failure = valueReadFailure,
              editState.tabId == failure.tabId,
              editState.rowIDs == [failure.rowID] else { return nil }
        return failure.presentation
    }

    internal var showsFields: Bool {
        viewMode == .fields || context.jsonRow == nil
    }

    // Only a data row can be drawn both ways; a structure definition or a pane with no row offers no choice.
    internal var offeredRendering: InspectorViewMode? {
        guard historyInspection == nil, context.structure == nil, context.queryPlan == nil, context.object == nil,
              context.chart == nil, context.liveMessage == nil,
              context.hasRow, context.jsonRow != nil else { return nil }
        return showsFields ? .fields : .json
    }

    // The plan whose selected step is on screen, which a structure or a History selection replaces.
    internal var shownQueryPlan: QueryPlanInspectorSource? {
        guard historyInspection == nil, context.structure == nil else { return nil }
        return context.queryPlan
    }

    internal static func viewModeKey(_ connectionId: UUID) -> String {
        "com.TablePro.inspector.viewMode.\(connectionId.uuidString)"
    }
}

internal struct InspectorValueReadFailure: Equatable {
    internal let tabId: UUID
    internal let rowID: RowID
    // Row IDs are positional, so the failure also names the rows it was about.
    internal let contentEpoch: Int
    internal let presentation: ErrorPresentation
}
