//
//  WelcomeOutlineRows.swift
//  TablePro
//

import SwiftUI
import TableProConnectionLibrary

internal struct WelcomeOutlineRow: View {
    let model: WelcomeRowModel
    var resolveTeamLibraryConflicts: () -> Void = {}

    var body: some View {
        switch model {
        case .section(let title):
            WelcomeSectionHeaderRow(title: title)
        case .teamLibrarySection(let title):
            TeamLibraryHeader(
                title: title,
                font: .subheadline.weight(.semibold),
                resolveConflicts: resolveTeamLibraryConflicts
            )
        case .group(let group):
            WelcomeGroupRow(model: group)
        case .connection(let connection):
            WelcomeConnectionRow(model: connection)
        case .empty:
            Color.clear
        }
    }
}

internal struct ConnectionTile: View {
    let type: DatabaseType
    var iconName: String?
    let identityColor: ConnectionColor?
    var size: CGFloat = 28

    var body: some View {
        glyph
            .frame(width: size, height: size)
            .background {
                RoundedRectangle(cornerRadius: ConnectionTileMetrics.cornerRadius(for: size), style: .continuous)
                    .fill(fill)
            }
            .accessibilityHidden(true)
    }

    @ViewBuilder
    private var glyph: some View {
        let image = LibraryGlyph.connectionImage(type: type, iconName: iconName)
            .renderingMode(.template)
            .scaledToFit()
            .font(.system(size: ConnectionTileMetrics.glyphPointSize(for: size), weight: .medium))
            .frame(
                width: ConnectionTileMetrics.glyphSide(for: size),
                height: ConnectionTileMetrics.glyphSide(for: size)
            )
        if let identityColor {
            image.foregroundStyle(Color.legibleForeground(on: identityColor.color))
        } else {
            image.selectionAwareTint(Color(nsColor: ConnectionTileMetrics.glyphColor(brand: NSColor(type.themeColor))))
        }
    }

    private var fill: AnyShapeStyle {
        guard let identityColor else { return AnyShapeStyle(.quaternary) }
        return AnyShapeStyle(identityColor.color)
    }
}

private struct WelcomeSectionHeaderRow: View {
    let title: String

    var body: some View {
        Text(title)
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityAddTraits(.isHeader)
    }
}

private struct WelcomeGroupRow: View {
    let model: WelcomeGroupRowModel

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: model.symbolName)
                .selectionAwareTint(model.color.isDefault ? .secondary : model.color.color)
                .accessibilityHidden(true)
            Text(model.name)
                .lineLimit(1)
            Spacer(minLength: 8)
            Text(model.connectionCount, format: .number)
                .font(.callout)
                .monospacedDigit()
                .foregroundStyle(.secondary)
        }
        .padding(.trailing, 8)
        .accessibilityElement(children: .combine)
    }
}

internal struct WelcomeConnectionRow: View {
    let model: WelcomeConnectionRowModel

    var body: some View {
        HStack(spacing: 10) {
            ConnectionTile(type: model.type, iconName: model.iconName, identityColor: model.identityColor)

            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(model.name)
                        .font(.body)
                        .lineLimit(1)
                    Spacer(minLength: 6)
                    WelcomeConnectionAccessories(model: model)
                }

                if model.hasSecondLine {
                    HStack(spacing: 8) {
                        Text(model.detail)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Spacer(minLength: 6)
                        WelcomeConnectionLabels(model: model)
                    }
                }
            }
        }
        .padding(.trailing, 8)
        .help(model.tooltip)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(model.accessibilityLabel))
        .accessibilityValue(Text(model.accessibilityValue))
    }
}

private struct WelcomeConnectionAccessories: View {
    let model: WelcomeConnectionRowModel

    var body: some View {
        HStack(spacing: 6) {
            ConnectionEnvironmentLabel(environment: model.environment)

            if model.isDriverRejected {
                Image(systemName: "exclamationmark.triangle.fill")
                    .imageScale(.small)
                    .selectionAwareTint(.yellow)
                    .help(String(localized: "Driver plugin not loaded. Open Settings to update."))
                    .accessibilityLabel(String(localized: "Plugin not loaded"))
            }

            // Not an iCloud symbol: those may only stand for iCloud, and the flag means the same on TablePro Sync.
            if model.isLocalOnly {
                Image(systemName: "laptopcomputer")
                    .imageScale(.small)
                    .foregroundStyle(.secondary)
                    .help(WelcomeRowPresentation.localOnlyNote)
                    .accessibilityLabel(String(localized: "Local only"))
            }

            ConnectionStatusMark(presentation: ConnectionStatusPresentation(model.status))
        }
    }
}

private struct WelcomeConnectionLabels: View {
    let model: WelcomeConnectionRowModel

    var body: some View {
        HStack(spacing: 8) {
            if let group = model.groupLabel {
                ConnectionSymbolLabel(label: group)
            }
            ForEach(model.tags, id: \.self) { tag in
                ConnectionSymbolLabel(label: tag)
            }
            if model.hiddenTagCount > 0 {
                Text(String(format: String(localized: "+%lld"), Int64(model.hiddenTagCount)))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .fixedSize()
    }
}

internal struct ConnectionEnvironmentLabel: View {
    let environment: ConnectionEnvironment

    var body: some View {
        if let symbolName = environment.symbolName, let spokenName = environment.accessibilityName {
            HStack(spacing: 3) {
                Image(systemName: symbolName)
                    .imageScale(.small)
                    .selectionAwareTint(environment.tint)
                    .accessibilityHidden(true)
                Text(environment.displayName)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            .fixedSize()
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text(spokenName))
        }
    }
}

internal struct ConnectionSymbolLabel: View {
    let label: WelcomeTagLabel

    var body: some View {
        HStack(spacing: 3) {
            Image(systemName: label.symbolName)
                .imageScale(.small)
                .selectionAwareTint(label.color.isDefault ? .secondary : label.color.color)
                .accessibilityHidden(true)
            Text(label.name)
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
    }
}
