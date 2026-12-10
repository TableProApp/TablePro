//
//  TrailingPaneState.swift
//  TablePro
//

import Combine
import Foundation
import os

@MainActor
internal final class TrailingPaneState: ObservableObject {
    private let _didTeardown = OSAllocatedUnfairLock(initialState: false)
    private let connectionId: UUID?
    private let defaults: UserDefaults

    @Published internal var surface: TrailingPaneSurface {
        didSet {
            guard let connectionId else { return }
            defaults.set(surface.rawValue, forKey: Self.surfaceKey(connectionId))
        }
    }

    internal let inspector: RowInspectorState
    internal let assistant: AssistantState

    internal init(
        connectionId: UUID? = nil,
        defaults: UserDefaults = AppStorageEnvironment.shared.defaults,
        sessionRegistry: AgentSessionRegistry = .shared
    ) {
        self.connectionId = connectionId
        self.defaults = defaults
        if let connectionId {
            Self.migrateLegacyTabIfNeeded(connectionId: connectionId, defaults: defaults)
        }
        self.inspector = RowInspectorState(connectionId: connectionId, defaults: defaults)
        self.assistant = AssistantState(connectionId: connectionId, registry: sessionRegistry)
        if let connectionId,
           let raw = defaults.string(forKey: Self.surfaceKey(connectionId)),
           let stored = TrailingPaneSurface(rawValue: raw) {
            self.surface = stored
        } else {
            self.surface = .inspector
        }
    }

    internal func teardown() {
        guard !_didTeardown.withLock({ $0 }) else { return }
        _didTeardown.withLock { $0 = true }
        inspector.teardown()
        assistant.teardown()
    }

    internal static func surfaceKey(_ connectionId: UUID) -> String {
        "com.TablePro.trailingPane.surface.\(connectionId.uuidString)"
    }

    internal static let legacyActiveTabKeyPrefix = "com.TablePro.rightPanel.activeTab."

    private static func migrateLegacyTabIfNeeded(connectionId: UUID, defaults: UserDefaults) {
        let legacyKey = legacyActiveTabKeyPrefix + connectionId.uuidString
        guard let legacy = defaults.string(forKey: legacyKey) else { return }
        defaults.removeObject(forKey: legacyKey)

        guard defaults.string(forKey: surfaceKey(connectionId)) == nil else { return }
        switch legacy {
        case "AI Chat":
            defaults.set(TrailingPaneSurface.assistant.rawValue, forKey: surfaceKey(connectionId))
        case "JSON":
            defaults.set(TrailingPaneSurface.inspector.rawValue, forKey: surfaceKey(connectionId))
            defaults.set(InspectorViewMode.json.rawValue, forKey: RowInspectorState.viewModeKey(connectionId))
        default:
            defaults.set(TrailingPaneSurface.inspector.rawValue, forKey: surfaceKey(connectionId))
        }
    }
}
