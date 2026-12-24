import SwiftUI
import TableProTheme
import TableProUIModels

// The window is chrome, so only the preview wears the theme.
internal struct ThemeEditorView: View {
    @ObservedObject internal var model: ThemeEditorModel
    internal let onDuplicate: () -> Void

    @FocusState private var focusedField: Field?

    private enum Field: Hashable {
        case name
        case author
    }

    internal var body: some View {
        VStack(spacing: 0) {
            ThemeEditorPreview(scope: model.previewScope, appearance: model.draft.appearance)

            Divider()

            Form {
                if model.isReadOnly {
                    builtInSection
                }
                generalSection
                ForEach(ThemeSlotSection.allCases, id: \.self) { section in
                    slotSection(section)
                }
            }
            .formStyle(.grouped)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("theme-editor-slots")
        }
        .onChange(of: focusedField) { field in
            if field != .name { model.commitName() }
            if field != .author { model.commitAuthor() }
        }
        .messageAlert($model.alert) { [model] alert in
            Self.request(for: alert, model: model)
        }
    }

    private var builtInSection: some View {
        Section {
            HStack {
                Text("Built-in themes can't be changed.")
                Spacer()
                Button(String(localized: "Duplicate"), action: onDuplicate)
                    .accessibilityIdentifier("theme-editor-duplicate")
            }
        }
    }

    private var generalSection: some View {
        Section(String(localized: "General")) {
            TextField(String(localized: "Name"), text: $model.nameText)
                .focused($focusedField, equals: .name)
                .onSubmit { model.commitName() }
                .accessibilityIdentifier("theme-editor-name")
            if let error = model.nameError {
                fieldError(error, identifier: "theme-editor-name-error")
            }

            Picker(String(localized: "Appearance"), selection: appearanceBinding) {
                Text(ThemeLibraryModel.appearanceLabel(.light)).tag(ThemeAppearance.light)
                Text(ThemeLibraryModel.appearanceLabel(.dark)).tag(ThemeAppearance.dark)
            }
            .accessibilityIdentifier("theme-editor-appearance")

            TextField(String(localized: "Author"), text: $model.authorText)
                .focused($focusedField, equals: .author)
                .onSubmit { model.commitAuthor() }
                .accessibilityIdentifier("theme-editor-author")
            if let error = model.authorError {
                fieldError(error, identifier: "theme-editor-author-error")
            }
        }
        .disabled(!model.isEditable)
    }

    private func slotSection(_ section: ThemeSlotSection) -> some View {
        Section {
            ForEach(section.slots, id: \.self) { slot in
                ThemeSlotRow(
                    presentation: ThemeSlotPresentation(slot: slot, theme: model.draft),
                    isEditable: model.isEditable,
                    onSet: { model.setColor($0, for: slot) },
                    onReset: { model.reset(slot) }
                )
            }
        } header: {
            Text(section.label)
        } footer: {
            FormFooter {
                sectionFooter(section)
            }
        }
    }

    @ViewBuilder
    private func sectionFooter(_ section: ThemeSlotSection) -> some View {
        if section == .window {
            Text("With Increase Contrast on, the window uses the system background.")
        } else if section == .values {
            ThemeValuesSectionFooter(contrastNote: ThemeContrastNote.message(for: section, in: model.draft))
        } else if let note = ThemeContrastNote.message(for: section, in: model.draft) {
            Text(note)
                .accessibilityIdentifier("theme-editor-contrast-\(section.rawValue)")
        }
    }

    private func fieldError(_ message: String, identifier: String) -> some View {
        NoticeLabel(message, severity: .error)
            .font(.callout)
            .accessibilityIdentifier(identifier)
    }

    private var appearanceBinding: Binding<ThemeAppearance> {
        Binding(
            get: { model.draft.appearance },
            set: { model.setAppearance($0) }
        )
    }

    // Escape closes the editor of a deleted theme, as Close does; a question that ends with its window closes nothing.
    // The close waits a turn, since the sheet that asked is still on the window while it answers.
    internal static func request(for alert: ThemeEditorModel.Alert, model: ThemeEditorModel) -> MessageAlertRequest {
        switch alert {
        case .changedOnDisk:
            return .acknowledgement(alert.title, message: alert.message)
        case .saveFailed:
            return .failure(ErrorPresentation(title: alert.title, message: alert.message))
        case .unreadableOnDisk:
            let content = AlertContent(
                title: alert.title,
                message: alert.message,
                kind: .acknowledge(String(localized: "Close"))
            )
            return .answered(content) { result in
                guard !result.withdrawn else { return }
                Task { model.requestClose() }
            }
        case .deletedOnDisk:
            let content = AlertContent(
                title: alert.title,
                message: alert.message,
                kind: .command(String(localized: "Keep Theme"), cancel: String(localized: "Close"))
            )
            return .answered(content) { result in
                guard !result.withdrawn else { return }
                if result.answer == 0 {
                    model.keepAsNewTheme()
                } else {
                    Task { model.requestClose() }
                }
            }
        }
    }
}

// Observes the value colors slice itself, so a change re-renders this footer and not the editor or its preview.
private struct ThemeValuesSectionFooter: View {
    let contrastNote: String?
    @ObservedObject private var valueColors = AppSettingsManager.shared.valueColorsSlice

    var body: some View {
        let settingNote = ThemeValueColorsNote.message(
            for: .values,
            colorsValuesByType: valueColors.value.colorsValuesByType
        )
        if contrastNote != nil || settingNote != nil {
            VStack(alignment: .leading, spacing: 4) {
                if let contrastNote {
                    Text(contrastNote)
                        .accessibilityIdentifier("theme-editor-contrast-values")
                }
                if let settingNote {
                    Text(settingNote)
                        .accessibilityIdentifier("theme-editor-values-setting-note")
                }
            }
        }
    }
}

internal extension ThemeEditorModel.Alert {
    var title: String {
        switch self {
        case let .changedOnDisk(name), let .unreadableOnDisk(name):
            return String(format: String(localized: "“%@” Changed on Disk"), name)
        case let .deletedOnDisk(name):
            return String(format: String(localized: "“%@” Can't Be Found"), name)
        case let .saveFailed(name, _):
            return String(format: String(localized: "Couldn't Save “%@”"), name)
        }
    }

    var message: String {
        switch self {
        case .changedOnDisk:
            return String(localized: "It was changed outside TablePro. The editor now shows the newer version.")
        case .unreadableOnDisk:
            return String(localized: "It was changed outside TablePro and no longer loads. Settings > Appearance > Manage Themes lists it under Couldn't Load with the reason.")
        case .deletedOnDisk:
            return String(localized: "The file was removed outside TablePro, possibly on another Mac.")
        case let .saveFailed(_, reason):
            return reason
        }
    }
}
