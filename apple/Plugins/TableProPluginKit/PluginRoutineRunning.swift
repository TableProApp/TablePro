import Foundation

// A driver that can call a routine with values someone types into a form. The app shows the form, then runs the text
// the driver writes the way it runs any statement in a query tab, so Safe Mode, Manual Commit and history apply.
public protocol PluginRoutineRunning: Sendable {
    // Answers without I/O. False hides the command, for a routine no statement can call or no form can fill in.
    func canRunRoutine(_ routine: PluginRoutineInfo) -> Bool
    func routineCallForm(for routine: PluginRoutineInfo) async throws -> PluginRoutineCallForm
}

public struct PluginRoutineCallForm: Sendable {
    // One entry per parameter: the marker the app binds its value to, or nil for one that takes no value or that the
    // person left at its default. The markers are plain names after a colon, never a value.
    public typealias StatementBuilder = @Sendable (_ markers: [String?]) throws -> String

    public let parameters: [PluginRoutineParameter]
    // True only when the engine says the routine changes nothing, so the app may run the call again to sort its rows.
    public let isRepeatable: Bool
    public let statement: StatementBuilder

    public init(parameters: [PluginRoutineParameter], isRepeatable: Bool, statement: @escaping StatementBuilder) {
        self.parameters = parameters
        self.isRepeatable = isRepeatable
        self.statement = statement
    }
}

public struct PluginRoutineParameter: Sendable, Hashable {
    // As the engine shows it: `amount`, `@amount`, or `$1` for one without a name.
    public let name: String
    public let typeName: String
    public let takesValue: Bool
    public let defaultValue: PluginRoutineParameterDefault
    // An output the engine also reads on the way in, which starts out as NULL rather than waiting for a value.
    public let startsNull: Bool

    public init(
        name: String,
        typeName: String,
        takesValue: Bool = true,
        defaultValue: PluginRoutineParameterDefault = .none,
        startsNull: Bool = false
    ) {
        self.name = name
        self.typeName = typeName
        self.takesValue = takesValue
        self.defaultValue = defaultValue
        self.startsNull = startsNull
    }
}

public enum PluginRoutineParameterDefault: String, Sendable, Hashable {
    case none
    case declared
    // The catalog doesn't say whether there is one, so the person may leave the value out and the server decides.
    case unknown
}

public enum PluginRoutineRunError: PluginDriverError, Equatable {
    case notFound(routine: String)
    case notCallable(routine: String)
    case unsupportedParameter(name: String, typeName: String)

    public var pluginErrorMessage: String {
        switch self {
        case .notFound(let routine):
            return String(format: String(localized: "%@ no longer exists"), routine)
        case .notCallable(let routine):
            return String(format: String(localized: "%@ can't be called from a query."), routine)
        case .unsupportedParameter(let name, let typeName):
            return String(
                format: String(localized: "%1$@ takes a %2$@, which a form can't fill in. Write the call in a query tab."),
                name,
                typeName
            )
        }
    }
}
