//
//  AcknowledgementsView.swift
//  TablePro
//

import Combine
import SwiftUI

// The window's search, which the detail's toolbar field writes and the sidebar's list reads.
@MainActor
final class AcknowledgementsSearch: ObservableObject {
    @Published var text = ""

    static func matches(_ component: ThirdPartyComponent, query: String) -> Bool {
        let trimmed = query.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty else { return true }
        return component.name.localizedStandardContains(trimmed) || component.spdx.localizedStandardContains(trimmed)
    }
}

struct AcknowledgementsSidebar: View {
    let inventory: ThirdPartyLicenseInventory?
    @ObservedObject var selection: SidebarSelection<ThirdPartyComponent.ID>
    @ObservedObject var search: AcknowledgementsSearch

    var body: some View {
        if let inventory {
            let attributed = inventory.attributed.filter { AcknowledgementsSearch.matches($0, query: search.text) }
            let unresolved = inventory.unresolved.filter { AcknowledgementsSearch.matches($0, query: search.text) }
            List(selection: $selection.value) {
                if !attributed.isEmpty {
                    Section(String(localized: "Open Source Libraries")) {
                        ForEach(attributed) { component in
                            row(for: component)
                        }
                    }
                }
                if !unresolved.isEmpty {
                    Section(String(localized: "License Not Yet Confirmed")) {
                        ForEach(unresolved) { component in
                            row(for: component)
                        }
                    }
                }
            }
            .listStyle(.sidebar)
            .accessibilityLabel(String(localized: "Open Source Libraries"))
            .overlay {
                if attributed.isEmpty, unresolved.isEmpty {
                    UnavailableStateView.search(text: search.text)
                }
            }
        } else {
            UnavailableStateView(
                String(localized: "No License Information"),
                systemImage: "doc.text.magnifyingglass",
                description: Text(String(localized: "The list of open source libraries is missing from this build."))
            )
        }
    }

    // The license under the name; the version reads in the detail, where a vendored commit is not the first thing seen.
    private func row(for component: ThirdPartyComponent) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(component.name)
            if !component.isUnverified {
                Text(component.spdx)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
        }
        .tag(component.id)
    }
}

struct AcknowledgementsDetail: View {
    let inventory: ThirdPartyLicenseInventory?
    @ObservedObject var selection: SidebarSelection<ThirdPartyComponent.ID>
    @ObservedObject var search: AcknowledgementsSearch

    var body: some View {
        Group {
            if let inventory, let component = selectedComponent(in: inventory) {
                ComponentLicenseDetail(component: component, text: inventory.licenseText(for: component))
            } else {
                UnavailableStateView(
                    String(localized: "Select a Library"),
                    systemImage: "sidebar.left",
                    description: Text(String(localized: "TablePro includes these open source libraries. Pick one to read its license."))
                )
            }
        }
        .searchable(text: $search.text, placement: .toolbar, prompt: Text(String(localized: "Search Libraries")))
    }

    private func selectedComponent(in inventory: ThirdPartyLicenseInventory) -> ThirdPartyComponent? {
        guard let id = selection.value else { return nil }
        return inventory.components.first { $0.id == id }
    }
}

private struct ComponentLicenseDetail: View {
    let component: ThirdPartyComponent
    let text: String?

    private var unverifiedExplanation: String {
        String(
            localized: """
            This library's own project publishes no license file, so TablePro cannot state one \
            for it. It is listed here so the gap stays visible instead of looking settled.
            """
        )
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                header
                if !component.copyrights.isEmpty {
                    copyrightBlock
                }
                licenseBlock
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(20)
        }
        .textSelection(.enabled)
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(component.name)
                .font(.title2.weight(.semibold))
            HStack(spacing: 8) {
                if let version = AcknowledgementsText.displayVersion(component.version) {
                    Text(version)
                }
                if !component.isUnverified {
                    Text(component.spdx)
                }
                if component.patched {
                    Text(String(localized: "Modified"))
                }
            }
            .font(.callout)
            .foregroundStyle(.secondary)
            links
        }
    }

    private var links: some View {
        HStack(spacing: 14) {
            if let url = URL(string: component.homepageURL) {
                Link(String(localized: "Homepage"), destination: url)
            }
            if let url = URL(string: component.licenseTextURL) {
                Link(String(localized: "License"), destination: url)
            }
        }
        .font(.callout)
    }

    private var copyrightBlock: some View {
        VStack(alignment: .leading, spacing: 3) {
            ForEach(component.copyrights, id: \.self) { line in
                Text(line)
                    .font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    @ViewBuilder
    private var licenseBlock: some View {
        if let text {
            Text(AcknowledgementsText.reflowed(text))
                .font(.body)
                .fixedSize(horizontal: false, vertical: true)
        } else if component.isUnverified {
            Text(unverifiedExplanation)
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        } else {
            Text(String(localized: "The license text is missing from this build."))
                .font(.callout)
                .foregroundStyle(.secondary)
        }
    }
}

// License files wrap at a fixed column. Joined back into paragraphs they wrap at the window's width; a blank line and a
// list item ("-", "*", "1.", "(a)") keep their break, so lists and sections stay as written.
enum AcknowledgementsText {
    static func reflowed(_ text: String) -> String {
        let lines = text.replacingOccurrences(of: "\r\n", with: "\n", options: .literal).components(separatedBy: "\n")
        var paragraphs: [String] = []
        var current = ""
        for raw in lines {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.isEmpty {
                if !current.isEmpty { paragraphs.append(current) }
                current = ""
            } else if current.isEmpty {
                current = line
            } else {
                current += (startsListItem(line) ? "\n" : " ") + line
            }
        }
        if !current.isEmpty { paragraphs.append(current) }
        return paragraphs.joined(separator: "\n\n")
    }

    // A release number reads as one token; a vendored copy's provenance note ("vendored at 1fa4d3c3f, …") is for the
    // inventory file, not for people reading the license.
    static func displayVersion(_ version: String) -> String? {
        let trimmed = version.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, trimmed.rangeOfCharacter(from: .whitespaces) == nil else { return nil }
        return trimmed
    }

    static func startsListItem(_ line: String) -> Bool {
        if let first = line.first, "-*•".contains(first) { return true }
        return line.range(of: #"^\(?[0-9a-z]{1,3}[.)]\s"#, options: .regularExpression) != nil
    }
}
