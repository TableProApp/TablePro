import Foundation

// One filter condition as both apps lay it out: what it tests, and which value controls follow the operator.
public struct ConditionRow: Equatable, Sendable {
    public enum Subject: Equatable, Sendable {
        case column(String)
        case anyColumn
        case clause
    }

    public enum OperatorArity: Equatable, Sendable {
        case none
        case single
        case pair
    }

    public enum Operand: Equatable, Sendable {
        case none
        case text
        case choice([String])
        case range
        case clause
    }

    public let subject: Subject
    public let operand: Operand

    public init(
        subject: Subject,
        arity: OperatorArity,
        comparesEquality: Bool = false,
        choices: [String] = []
    ) {
        self.subject = subject
        switch subject {
        case .clause:
            operand = .clause
        case .anyColumn:
            operand = .text
        case .column:
            switch arity {
            case .none:
                operand = .none
            case .pair:
                operand = .range
            case .single:
                operand = comparesEquality && !choices.isEmpty ? .choice(choices) : .text
            }
        }
    }

    public var offersOperatorChoice: Bool {
        if case .column = subject { return true }
        return false
    }

    public var columnName: String? {
        if case .column(let name) = subject { return name }
        return nil
    }
}
