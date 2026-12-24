//
//  MaterializedViewConcurrentRefreshNote.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal struct MaterializedViewConcurrentRefreshNote: Equatable {
    internal let severity: NoticeSeverity
    internal let title: String
    internal let detail: String?

    internal init?(state: MetadataLoadState<PluginConcurrentRefreshAvailability?>) {
        switch state {
        case .idle, .loading:
            return nil
        case .failed(let message):
            severity = .warning
            title = String(localized: "Couldn't Check Concurrent Refresh")
            detail = RevealedText(message).plainText
        case .loaded(let availability):
            guard let availability else { return nil }
            severity = .info
            switch availability {
            case .available:
                title = String(localized: "Concurrent Refresh Available")
                detail = nil
            case .requiresUniqueIndex:
                title = Self.unavailableTitle
                detail = String(
                    localized: """
                    Concurrent refresh needs a valid unique index on the view's columns, with no WHERE \
                    clause and no expressions.
                    """
                )
            case .requiresPopulatedView:
                title = Self.unavailableTitle
                detail = String(
                    localized: "Concurrent refresh needs the view to be populated first. Refresh it once without that option."
                )
            @unknown default:
                title = Self.unavailableTitle
                detail = nil
            }
        }
    }

    private static var unavailableTitle: String { String(localized: "Concurrent Refresh Unavailable") }
}
