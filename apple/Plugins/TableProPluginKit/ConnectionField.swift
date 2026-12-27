import Foundation

@frozen
public enum FieldSection: String, Codable, Sendable {
    case authentication
    case advanced
    case connection
}

public enum DynamicFieldOptions: String, Codable, Sendable {
    case awsProfiles
}

public struct FieldVisibilityRule: Codable, Sendable, Equatable {
    public let fieldId: String
    public let values: [String]

    public init(fieldId: String, values: [String]) {
        self.fieldId = fieldId
        self.values = values
    }
}

public struct ConnectionField: Codable, Sendable {
    public struct IntRange: Codable, Sendable, Equatable {
        public let lowerBound: Int
        public let upperBound: Int

        public init(_ range: ClosedRange<Int>) {
            self.lowerBound = range.lowerBound
            self.upperBound = range.upperBound
        }

        public init(lowerBound: Int, upperBound: Int) {
            precondition(lowerBound <= upperBound, "IntRange: lowerBound must be <= upperBound")
            self.lowerBound = lowerBound
            self.upperBound = upperBound
        }

        public var closedRange: ClosedRange<Int> { lowerBound...upperBound }

        private enum CodingKeys: String, CodingKey {
            case lowerBound, upperBound
        }

        public init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            let lower = try container.decode(Int.self, forKey: .lowerBound)
            let upper = try container.decode(Int.self, forKey: .upperBound)
            guard lower <= upper else {
                throw DecodingError.dataCorrupted(
                    DecodingError.Context(
                        codingPath: container.codingPath,
                        debugDescription: "IntRange lowerBound (\(lower)) must be <= upperBound (\(upper))"
                    )
                )
            }
            self.lowerBound = lower
            self.upperBound = upper
        }

        public func encode(to encoder: Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encode(lowerBound, forKey: .lowerBound)
            try container.encode(upperBound, forKey: .upperBound)
        }
    }

    @frozen
    public enum FieldType: Codable, Sendable, Equatable {
        case text
        case secure
        case dropdown(options: [DropdownOption])
        case number
        case toggle
        case stepper(range: IntRange)
        case hostList
    }

    /// What the stored string holds, when it is more than text the field edits directly. The host
    /// renders such a field with its own editor and applies the rules that come with the content,
    /// so a plugin declares the content instead of choosing a control.
    public enum Content: String, Codable, Sendable {
        case plain
        case loadableExtensions
        case attachedDatabases
    }

    public struct DropdownOption: Codable, Sendable, Equatable {
        public let value: String
        public let label: String

        public init(value: String, label: String) {
            self.value = value
            self.label = label
        }
    }

    public let id: String
    public let label: String
    public let placeholder: String
    public let isRequired: Bool
    public let defaultValue: String?
    public let fieldType: FieldType
    public let section: FieldSection
    public let hidesPassword: Bool
    public let visibleWhen: FieldVisibilityRule?
    public var dynamicOptions: DynamicFieldOptions?
    public var hidesUsername: Bool = false
    public var content: Content = .plain
    // Shown below the field where a routine is about to be debugged. The connection form has no place for it.
    public var note: String?

    /// Backward-compatible convenience: true when fieldType is .secure
    public var isSecure: Bool {
        if case .secure = fieldType { return true }
        return false
    }

    public init(
        id: String,
        label: String,
        placeholder: String = "",
        required: Bool = false,
        secure: Bool = false,
        defaultValue: String? = nil,
        fieldType: FieldType? = nil,
        section: FieldSection = .advanced,
        hidesPassword: Bool = false,
        visibleWhen: FieldVisibilityRule? = nil
    ) {
        self.id = id
        self.label = label
        self.placeholder = placeholder
        self.isRequired = required
        self.defaultValue = defaultValue
        self.fieldType = fieldType ?? (secure ? .secure : .text)
        self.section = section
        self.hidesPassword = hidesPassword
        self.visibleWhen = visibleWhen
    }

    public func withDynamicOptions(_ options: DynamicFieldOptions?) -> ConnectionField {
        var copy = self
        copy.dynamicOptions = options
        return copy
    }

    public func withHidesUsername(_ hides: Bool) -> ConnectionField {
        var copy = self
        copy.hidesUsername = hides
        return copy
    }

    public func withContent(_ content: Content) -> ConnectionField {
        var copy = self
        copy.content = content
        return copy
    }

    public func withNote(_ note: String?) -> ConnectionField {
        var copy = self
        copy.note = note
        return copy
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        label = try container.decode(String.self, forKey: .label)
        placeholder = try container.decodeIfPresent(String.self, forKey: .placeholder) ?? ""
        isRequired = try container.decodeIfPresent(Bool.self, forKey: .isRequired) ?? false
        defaultValue = try container.decodeIfPresent(String.self, forKey: .defaultValue)
        fieldType = try container.decode(FieldType.self, forKey: .fieldType)
        section = try container.decodeIfPresent(FieldSection.self, forKey: .section) ?? .advanced
        hidesPassword = try container.decodeIfPresent(Bool.self, forKey: .hidesPassword) ?? false
        visibleWhen = try container.decodeIfPresent(FieldVisibilityRule.self, forKey: .visibleWhen)
        dynamicOptions = try container.decodeIfPresent(DynamicFieldOptions.self, forKey: .dynamicOptions)
        hidesUsername = try container.decodeIfPresent(Bool.self, forKey: .hidesUsername) ?? false
        content = try container.decodeIfPresent(Content.self, forKey: .content) ?? .plain
        note = try container.decodeIfPresent(String.self, forKey: .note)
    }

    private enum CodingKeys: String, CodingKey {
        case id, label, placeholder, isRequired, defaultValue, fieldType, section, hidesPassword, visibleWhen
        case dynamicOptions, hidesUsername, content, note
    }
}
