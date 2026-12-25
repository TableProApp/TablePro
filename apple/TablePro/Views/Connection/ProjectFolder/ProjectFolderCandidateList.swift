//
//  ProjectFolderCandidateList.swift
//  TablePro
//

import SwiftUI
import TableProConnectionLibrary
import TableProPluginKit

struct ProjectFolderCandidateList: View {
    let candidates: [ScannedConnectionCandidate]
    let projectRoot: URL
    @Binding var selection: UUID?

    var body: some View {
        List(selection: $selection) {
            ForEach(candidates) { candidate in
                ProjectFolderCandidateRow(candidate: candidate, projectRoot: projectRoot)
                    .tag(candidate.id)
            }
        }
        .listStyle(.bordered(alternatesRowBackgrounds: false))
        .accessibilityLabel(String(localized: "Connections"))
    }
}

struct ProjectFolderCandidateRow: View {
    let candidate: ScannedConnectionCandidate
    let projectRoot: URL

    var body: some View {
        HStack(spacing: 8) {
            candidate.parsedURL.type.iconImage
                .frame(width: 16, height: 16)

            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: destination)
                    .font(.body)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(helpText)
                Text(verbatim: provenance)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                if let notes = Self.notes(for: candidate) {
                    Text(verbatim: notes)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
            }

            Spacer(minLength: 8)
        }
        .padding(.vertical, 2)
    }

    // What the scan noticed, said in the row rather than as colored marks with their meaning in a tooltip.
    static func notes(for candidate: ScannedConnectionCandidate) -> String? {
        var notes: [String] = []
        if candidate.hasPassword {
            notes.append(String(localized: "Password found"))
        }
        if candidate.placeholderSuspected {
            notes.append(String(localized: "Looks like a placeholder value"))
        }
        notes += candidate.warnings.prefix(1)
        return notes.isEmpty ? nil : ListFormatter.localizedString(byJoining: notes)
    }

    private var snapshot: PluginMetadataSnapshot? {
        PluginMetadataRegistry.shared.snapshot(for: candidate.parsedURL.type)
    }

    private var typeName: String {
        snapshot?.displayName ?? candidate.parsedURL.type.rawValue
    }

    private var destination: String {
        let parsed = candidate.parsedURL
        switch snapshot?.connectionMode ?? .network {
        case .fileBased:
            return displayPath(parsed.database)
        case .apiOnly:
            return parsed.host.isEmpty ? typeName : parsed.host
        case .network:
            if let multiHost = parsed.multiHost, multiHost.contains(",") {
                return multiHost
            }
            guard !parsed.host.isEmpty else {
                return parsed.database.isEmpty ? typeName : parsed.database
            }
            return parsed.port.map { HostListEndpoint(host: parsed.host, port: $0).entry } ?? parsed.host
        }
    }

    private var provenance: String {
        [typeName, candidate.sourceRelativePath, candidate.sourceKey].joined(separator: ", ")
    }

    private var helpText: String {
        let parsed = candidate.parsedURL
        guard (snapshot?.connectionMode ?? .network) == .fileBased, !parsed.database.isEmpty else {
            return provenance
        }
        return parsed.database
    }

    private func displayPath(_ path: String) -> String {
        guard !path.isEmpty else {
            return typeName
        }
        let root = projectRoot.standardizedFileURL.path
        if path.hasPrefix(root + "/") {
            return String(path.dropFirst(root.count + 1))
        }
        return (path as NSString).abbreviatingWithTildeInPath
    }
}
