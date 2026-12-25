//
//  TypeField.swift
//  TablePro
//

import SwiftUI

// The types a column can take, grouped as the engine groups them, with the database's own types first.
struct TypeSuggestions: Equatable {
    struct Group: Equatable, Identifiable {
        let name: String
        let types: [String]

        var id: String { name }
    }

    let groups: [Group]

    init(groups: [Group]) {
        self.groups = groups
    }

    init(engine categories: [String: [String]], userDefined: [String]) {
        var groups = categories
            .sorted { $0.key.localizedStandardCompare($1.key) == .orderedAscending }
            .map { Group(name: $0.key, types: $0.value) }
        if !userDefined.isEmpty {
            groups.insert(Group(name: String(localized: "User-Defined"), types: userDefined), at: 0)
        }
        self.groups = groups.filter { !$0.types.isEmpty }
    }

    // Matches anywhere in the name, groups kept in order and emptied ones dropped.
    func filtered(_ query: String) -> TypeSuggestions {
        let trimmed = query.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty else { return self }
        return TypeSuggestions(groups: groups.compactMap { group in
            let types = group.types.filter { $0.range(of: trimmed, options: [.caseInsensitive, .diacriticInsensitive]) != nil }
            return types.isEmpty ? nil : Group(name: group.name, types: types)
        })
    }

    var isEmpty: Bool { groups.isEmpty }

    var count: Int { groups.reduce(0) { $0 + $1.types.count } }

    // The catalog spells a user type with its schema ("public.order_status") where a column may read without it.
    static func isCurrent(_ type: String, current: String) -> Bool {
        let value = current.trimmingCharacters(in: .whitespaces)
        guard !value.isEmpty else { return false }
        if type.caseInsensitiveCompare(value) == .orderedSame { return true }
        let bare = { (name: String) in name.split(separator: ".").last.map(String.init) ?? name }
        let unquoted = { (name: String) in name.trimmingCharacters(in: CharacterSet(charactersIn: "\"`")) }
        return unquoted(bare(type)).caseInsensitiveCompare(unquoted(bare(value))) == .orderedSame
            && (type.contains(".") != value.contains("."))
    }
}

// One type field for the inspectors and the type sheets (SC-15): free text, with the types offered as the system's
// suggestions while typing. Before macOS 15 the same list is a pull-down beside the field.
struct TypeField: View {
    let label: String
    let value: String
    let revision: Int
    let identifier: String
    let databaseType: DatabaseType
    let scope: DatabaseScope?
    var prompt = ""
    let onType: (String) -> Void
    let onPick: (String) -> Void
    let onEnd: () -> Void

    var body: some View {
        UserDefinedTypeAwarePicker(scope: scope) { userDefinedTypes in
            let suggestions = TypeSuggestions(
                engine: PluginManager.shared.columnTypesByCategory(for: databaseType),
                userDefined: userDefinedTypes
            )
            if #available(macOS 15.0, *) {
                StructureInspectorTextField(
                    label: label,
                    value: value,
                    revision: revision,
                    prompt: prompt,
                    suggestions: suggestions,
                    onType: onType,
                    onEnd: onEnd
                )
                .accessibilityLabel(label)
                .accessibilityIdentifier(identifier)
            } else {
                StructureInspectorSuggestionField(
                    label: label,
                    value: value,
                    revision: revision,
                    identifier: identifier,
                    groups: Self.menuGroups(suggestions),
                    prompt: prompt,
                    onType: onType,
                    onPick: onPick,
                    onEnd: onEnd
                )
            }
        }
    }

    static func menuGroups(_ suggestions: TypeSuggestions) -> [StructureInspectorChoices.ItemGroup] {
        var nextID = 0
        return suggestions.groups.enumerated().map { offset, group in
            let items = group.types.map { type in
                defer { nextID += 1 }
                return StructureInspectorChoices.Item(id: nextID, title: type, value: type)
            }
            return StructureInspectorChoices.ItemGroup(id: offset, header: group.name, items: items)
        }
    }
}

extension TypeField {
    // A sheet's draft takes the text as it is typed; an inspector folds the typing into one undo step instead.
    init(
        label: String,
        text: Binding<String>,
        identifier: String,
        databaseType: DatabaseType,
        scope: DatabaseScope?,
        prompt: String
    ) {
        self.init(
            label: label,
            value: text.wrappedValue,
            revision: 0,
            identifier: identifier,
            databaseType: databaseType,
            scope: scope,
            prompt: prompt,
            onType: { text.wrappedValue = $0 },
            onPick: { text.wrappedValue = $0 },
            onEnd: {}
        )
    }
}

@available(macOS 15.0, *)
struct TypeSuggestionList: View {
    let suggestions: TypeSuggestions

    // The system list scrolls; a cap keeps a long engine list from building hundreds of rows per keystroke.
    private static let limit = 200

    var body: some View {
        ForEach(Self.capped(suggestions).groups) { group in
            Section(group.name) {
                ForEach(group.types, id: \.self) { type in
                    Text(type)
                        .textInputCompletion(type)
                }
            }
        }
    }

    static func capped(_ suggestions: TypeSuggestions) -> TypeSuggestions {
        var remaining = limit
        return TypeSuggestions(groups: suggestions.groups.compactMap { group in
            guard remaining > 0 else { return nil }
            let types = Array(group.types.prefix(remaining))
            remaining -= types.count
            return TypeSuggestions.Group(name: group.name, types: types)
        })
    }
}

extension View {
    // The one place the suggestions' macOS 15 check lives; before it the field takes typing alone.
    @ViewBuilder
    func typeSuggestions(_ suggestions: TypeSuggestions?, query: String) -> some View {
        if #available(macOS 15.0, *), let suggestions {
            textInputSuggestions {
                TypeSuggestionList(suggestions: suggestions.filtered(query))
            }
        } else {
            self
        }
    }
}
