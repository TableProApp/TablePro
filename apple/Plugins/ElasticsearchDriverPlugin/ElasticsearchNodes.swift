//
//  ElasticsearchNodes.swift
//  ElasticsearchDriverPlugin
//

import Foundation
import TableProElasticsearchCore
import TableProPluginKit

internal extension ElasticsearchNodes {
    // A tunnel clears the host list and points Host and Port at its local forward, so an empty list falls back to them.
    static func nodes(config: DriverConnectionConfig) -> [ElasticsearchNode] {
        nodes(
            hostList: config.additionalFields[hostsField],
            host: config.host,
            port: config.port,
            useTLS: config.ssl.isEnabled
        )
    }
}

internal enum ElasticsearchFailover {
    /// Failures URLSession reports before any byte of the request is written, so the request can
    /// go to another node even when it changes data. A timeout or a lost connection can come after
    /// the node received it.
    static func neverSent(_ code: URLError.Code) -> Bool {
        switch code {
        case .cannotFindHost, .cannotConnectToHost, .dnsLookupFailed, .notConnectedToInternet,
             .secureConnectionFailed, .serverCertificateUntrusted, .serverCertificateHasBadDate,
             .serverCertificateHasUnknownRoot, .serverCertificateNotYetValid:
            return true
        default:
            return false
        }
    }

    /// A read goes to the next node after any transport failure but a timeout, which a slow search
    /// would otherwise turn into one run per node.
    static func resends(after code: URLError.Code, isRead: Bool) -> Bool {
        neverSent(code) || (isRead && code != .timedOut && code != .cancelled)
    }

    static func nodeUnavailable(statusCode: Int) -> Bool {
        statusCode == 502 || statusCode == 503 || statusCode == 504
    }

    static func isRead(method: String) -> Bool {
        let upper = method.uppercased()
        return upper == "GET" || upper == "HEAD"
    }
}
