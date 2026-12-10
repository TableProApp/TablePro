//
//  ConnectionFacet.swift
//  TablePro
//

import Foundation

enum ConnectionFacet: String, CaseIterable, Hashable, Identifiable, Sendable {
    case general
    case sshAndProxies
    case sslTLS
    case appearance
    case safeMode
    case aiAndMCP
    case startup
    case advanced

    var id: String { rawValue }

    var title: String {
        switch self {
        case .general: return String(localized: "General")
        case .sshAndProxies: return String(localized: "SSH & Proxies")
        case .sslTLS: return String(localized: "SSL/TLS")
        case .appearance: return String(localized: "Appearance")
        case .safeMode: return String(localized: "Safe Mode")
        case .aiAndMCP: return String(localized: "AI & MCP")
        case .startup: return String(localized: "Startup")
        case .advanced: return String(localized: "Advanced")
        }
    }

    var pane: ConnectionEditorPane {
        switch self {
        case .general, .appearance: return .general
        case .sshAndProxies, .sslTLS: return .network
        case .safeMode, .aiAndMCP: return .safety
        case .startup, .advanced: return .advanced
        }
    }
}

// The editor's tabs. Each holds the facets the layout gives it, in facet order, so a facet keeps its rows and issues.
enum ConnectionEditorPane: String, CaseIterable, Hashable, Identifiable, Sendable {
    case general
    case network
    case safety
    case advanced

    var id: String { rawValue }

    var title: String {
        switch self {
        case .general: return String(localized: "General")
        case .network: return String(localized: "Network")
        case .safety: return String(localized: "Safety")
        case .advanced: return String(localized: "Advanced")
        }
    }

    var facets: [ConnectionFacet] {
        ConnectionFacet.allCases.filter { $0.pane == self }
    }
}
