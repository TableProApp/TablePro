//
//  TypesenseConsoleParser.swift
//  TypesenseDriverPlugin
//
//  Parses console input into a Typesense REST request.
//

import Foundation

struct TypesenseConsoleRequest: Equatable {
    let method: String
    let path: String
    let body: String?
}

enum TypesenseConsoleParser {
    static let supportedMethods: Set<String> = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"]

    static func parse(_ input: String) -> TypesenseConsoleRequest? {
        let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        var lines = trimmed.components(separatedBy: "\n")
        let header = lines.removeFirst().trimmingCharacters(in: .whitespaces)
        let parts = header.split(separator: " ", maxSplits: 1, omittingEmptySubsequences: true)
        guard let methodPart = parts.first else { return nil }

        let method = String(methodPart).uppercased()
        guard supportedMethods.contains(method) else { return nil }

        let path = parts.count == 2 ? normalizePath(String(parts[1]).trimmingCharacters(in: .whitespaces)) : "/"
        guard isPathLike(path) else { return nil }

        let body = lines.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
        return TypesenseConsoleRequest(method: method, path: path, body: body.isEmpty ? nil : body)
    }

    /// `DELETE FROM books` shares its first word with an HTTP verb, so without this the parser
    /// read `FROM books` as a path and the driver sent a real `DELETE` to `/FROM books`. A URL
    /// path holds no raw space; a query string may, so only the part before `?` is checked.
    static func isPathLike(_ path: String) -> Bool {
        let pathOnly = path.split(separator: "?", maxSplits: 1).first.map(String.init) ?? path
        return !pathOnly.contains { $0.isWhitespace }
    }

    static func normalizePath(_ path: String) -> String {
        guard !path.isEmpty else { return "/" }
        return path.hasPrefix("/") ? path : "/" + path
    }

    static func looksLikeConsoleInput(_ input: String) -> Bool {
        parse(input) != nil
    }
}

// A console `GET /collections/:c/documents/search` read a page at a time: the window it asked for, by `page` and
// `per_page` or by `offset` and `limit`, and the path for any page of it.
struct TypesenseSearchPaging: Equatable {
    static let defaultCount = 10

    let offset: Int
    let count: Int
    private let route: String
    private let keptItems: [String]

    // Nil for anything else: another request, a grouped search, a window the server would refuse, or one named both
    // ways at once.
    init?(method: String, path: String) {
        guard method.uppercased() == "GET" else { return nil }
        let parts = path.split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false)
        let route = String(parts.first ?? "")
        let segments = route.split(separator: "/")
        guard segments.count == 4, segments[0] == "collections", segments[2] == "documents", segments[3] == "search"
        else { return nil }

        var numbers: [String: Int] = [:]
        var kept: [String] = []
        if parts.count == 2 {
            for item in parts[1].split(separator: "&", omittingEmptySubsequences: true) {
                let pair = item.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false)
                let name = String(pair[0])
                switch name {
                case "page", "per_page", "offset", "limit":
                    guard pair.count == 2, let number = Int(pair[1]) else { return nil }
                    numbers[name] = number
                case "group_by":
                    return nil
                default:
                    kept.append(String(item))
                }
            }
        }
        if numbers["offset"] != nil, numbers["page"] != nil { return nil }
        if numbers["limit"] != nil, numbers["per_page"] != nil { return nil }
        let count = numbers["limit"] ?? numbers["per_page"] ?? Self.defaultCount
        guard count > 0, count <= TypesenseQueryBuilder.maxHitsPerRequest else { return nil }
        let offset: Int
        if let given = numbers["offset"] {
            offset = given
        } else {
            let (skipped, overflowed) = (max(numbers["page"] ?? 1, 1) - 1).multipliedReportingOverflow(by: count)
            guard !overflowed else { return nil }
            offset = skipped
        }
        // Each page starts inside the window, so once its end fits in an Int no later page offset overflows.
        guard offset >= 0, !offset.addingReportingOverflow(count).overflow else { return nil }
        self.offset = offset
        self.count = count
        self.route = route
        keptItems = kept
    }

    func path(offset: Int, limit: Int) -> String {
        route + "?" + (keptItems + ["offset=\(offset)", "limit=\(limit)"]).joined(separator: "&")
    }
}
