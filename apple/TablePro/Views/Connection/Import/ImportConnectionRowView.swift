import SwiftUI
import TableProImport

internal struct ImportConnectionRowView: View {
    @ObservedObject var review: ImportReview
    let row: ConnectionRow

    var body: some View {
        let isSelected = review.isSelected(row)
        HStack(spacing: 8) {
            Toggle(row.settings.name, isOn: Binding(
                get: { review.isSelected(row) },
                set: { review.setSelected($0, row) }
            ))
            .toggleStyle(.checkbox)
            .labelsHidden()
            .accessibilityIdentifier("import-connection-\(row.ref.rawValue)")

            DatabaseType(rawValue: row.settings.type).iconImage
                .frame(width: 18, height: 18)

            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: row.settings.name)
                    .font(.body)
                    .lineLimit(1)
                Group {
                    Text(verbatim: row.settings.displaySubtitle)
                    if let placement = Self.placement(of: row) {
                        Text(verbatim: placement)
                    }
                    if let duplicate = row.duplicate {
                        Text(verbatim: String(format: String(localized: "Matches “%@”"), duplicate.name))
                    }
                    let notes = Self.notes(for: row)
                    if let note = notes.first {
                        Text(verbatim: note)
                            .help(notes.joined(separator: "\n"))
                    }
                }
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .lineLimit(1)
            }

            Spacer()

            if row.duplicate != nil {
                if isSelected {
                    resolutionControl
                }
            } else if row.unsupportedTypeId != nil {
                Image(systemName: NoticeSeverity.warning.symbolName)
                    .font(.callout)
                    .foregroundStyle(NoticeSeverity.warning.tint)
                    .accessibilityLabel(String(localized: "Unsupported"))
            }
        }
        .padding(.vertical, 2)
    }

    // A pop-up only where there is a choice; one way to add reads as text, never a dimmed control.
    @ViewBuilder
    private var resolutionControl: some View {
        let offered = review.offeredResolutions(for: row)
        if offered.count < 2 {
            Text(verbatim: Self.title(for: review.resolution(for: row)))
                .font(.callout)
                .foregroundStyle(.secondary)
                .accessibilityIdentifier("import-resolution-\(row.ref.rawValue)")
        } else {
            Picker(String(localized: "If the connection is already there"), selection: Binding(
                get: { review.resolution(for: row) },
                set: { review.setResolution($0, for: row) }
            )) {
                ForEach(offered, id: \.self) { resolution in
                    Text(verbatim: Self.title(for: resolution)).tag(resolution)
                }
            }
            .pickerStyle(.menu)
            .controlSize(.small)
            .labelsHidden()
            .fixedSize()
            .accessibilityIdentifier("import-resolution-\(row.ref.rawValue)")
        }
    }

    // Where the connection lands: its group path and tags, so a big file can be reviewed without opening each one.
    static func placement(of row: ConnectionRow) -> String? {
        let parts = [row.groupPath.joined(separator: " / ")] + row.tagNames
        let shown = parts.filter { !$0.isEmpty }
        return shown.isEmpty ? nil : shown.joined(separator: ", ")
    }

    static func title(for resolution: ConnectionResolution) -> String {
        switch resolution {
        case .add:
            String(localized: "Add")
        case .addCopy:
            String(localized: "Add as Copy")
        case .replace:
            String(localized: "Replace")
        case .keepExisting:
            String(localized: "Keep Existing, Add Queries")
        }
    }

    static func notes(for row: ConnectionRow) -> [String] {
        let unsupported = row.unsupportedTypeId.map {
            String(format: String(localized: "TablePro doesn't support “%@” connections"), $0)
        }
        return [unsupported].compactMap { $0 } + row.warnings
    }
}

internal struct ImportRowTag: View {
    let text: String

    var body: some View {
        Text(verbatim: text)
            .font(.caption)
            .foregroundStyle(.secondary)
    }
}
