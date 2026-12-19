import Foundation
import Testing

@testable import TableProDamengCore

struct DamengDDLStatementsTests {
    private let table = "\"S\".\"T\""

    private func quote(_ name: String) -> String {
        "\"" + name.replacingOccurrences(of: "\"", with: "\"\"") + "\""
    }

    private func literal(_ text: String) -> String {
        "'" + text.replacingOccurrences(of: "'", with: "''") + "'"
    }

    private func modify(_ old: DamengDDLColumn, _ new: DamengDDLColumn) -> [String] {
        DamengDDLStatements.modifyColumn(from: old, to: new, table: table, quote: quote, literal: literal)
    }

    // MARK: - Column definition

    @Test func columnDefinitionWritesEveryClauseInDM8Order() {
        let column = DamengDDLColumn(
            name: "Id", dataType: "bigint", defaultValue: nil, isNullable: false, autoIncrement: true, isPrimaryKey: true
        )
        #expect(
            DamengDDLStatements.columnDefinition(column, inlinePrimaryKey: true, quote: quote)
                == "\"Id\" BIGINT IDENTITY(1,1) NOT NULL PRIMARY KEY"
        )
        #expect(
            DamengDDLStatements.columnDefinition(column, inlinePrimaryKey: false, quote: quote)
                == "\"Id\" BIGINT IDENTITY(1,1) NOT NULL"
        )
    }

    @Test func columnDefinitionQuotesAQuoteInTheName() {
        let column = DamengDDLColumn(name: "a\"b", dataType: "VARCHAR(10)", defaultValue: "'x'")
        #expect(
            DamengDDLStatements.columnDefinition(column, inlinePrimaryKey: false, quote: quote)
                == "\"a\"\"b\" VARCHAR(10) DEFAULT 'x'"
        )
    }

    // MARK: - Add column

    @Test func addColumnCarriesItsComment() {
        let column = DamengDDLColumn(name: "c", dataType: "INT", comment: "it's 中文;x")
        #expect(DamengDDLStatements.addColumn(column, table: table, quote: quote, literal: literal) == [
            "ALTER TABLE \"S\".\"T\" ADD \"c\" INT",
            "COMMENT ON COLUMN \"S\".\"T\".\"c\" IS 'it''s 中文;x'"
        ])
    }

    @Test func addColumnWithoutACommentIsOneStatement() {
        let column = DamengDDLColumn(name: "c", dataType: "INT", comment: "")
        #expect(DamengDDLStatements.addColumn(column, table: table, quote: quote, literal: literal).count == 1)
    }

    // MARK: - Modify column

    @Test func droppingNotNullSaysNull() {
        let old = DamengDDLColumn(name: "b", dataType: "BIGINT", isNullable: false)
        let new = DamengDDLColumn(name: "b", dataType: "BIGINT", isNullable: true)
        #expect(modify(old, new) == ["ALTER TABLE \"S\".\"T\" MODIFY \"b\" BIGINT NULL"])
    }

    @Test func droppingTheDefaultSaysDefaultNull() {
        let old = DamengDDLColumn(name: "c", dataType: "VARCHAR(10)", defaultValue: "'d'", isNullable: false)
        let new = DamengDDLColumn(name: "c", dataType: "VARCHAR(10)", defaultValue: nil, isNullable: true)
        #expect(modify(old, new) == ["ALTER TABLE \"S\".\"T\" MODIFY \"c\" VARCHAR(10) DEFAULT NULL NULL"])
    }

    @Test func anEmptyDefaultIsNoDefault() {
        let old = DamengDDLColumn(name: "c", dataType: "INT", defaultValue: "")
        let new = DamengDDLColumn(name: "c", dataType: "INT", defaultValue: nil)
        #expect(modify(old, new).isEmpty)
    }

    @Test func typeCaseAloneIsNoChange() {
        let old = DamengDDLColumn(name: "c", dataType: "varchar(10)")
        let new = DamengDDLColumn(name: "c", dataType: "VARCHAR(10)")
        #expect(modify(old, new).isEmpty)
    }

    @Test func aNullableColumnStaysQuietAboutNull() {
        let old = DamengDDLColumn(name: "c", dataType: "INT")
        let new = DamengDDLColumn(name: "c", dataType: "BIGINT", defaultValue: "0", isNullable: false)
        #expect(modify(old, new) == ["ALTER TABLE \"S\".\"T\" MODIFY \"c\" BIGINT DEFAULT 0 NOT NULL"])
    }

    @Test func modifyNeverWritesIdentity() {
        let old = DamengDDLColumn(name: "Id", dataType: "INT", isNullable: false, autoIncrement: true)
        let new = DamengDDLColumn(name: "Id", dataType: "BIGINT", isNullable: false, autoIncrement: true)
        let statements = modify(old, new)
        #expect(statements == ["ALTER TABLE \"S\".\"T\" MODIFY \"Id\" BIGINT NOT NULL"])
    }

    @Test func renameModifyAndCommentRunInThatOrderOnTheNewName() {
        let old = DamengDDLColumn(name: "a", dataType: "INT", comment: "old")
        let new = DamengDDLColumn(name: "b", dataType: "BIGINT", comment: "new")
        #expect(modify(old, new) == [
            "ALTER TABLE \"S\".\"T\" RENAME COLUMN \"a\" TO \"b\"",
            "ALTER TABLE \"S\".\"T\" MODIFY \"b\" BIGINT",
            "COMMENT ON COLUMN \"S\".\"T\".\"b\" IS 'new'"
        ])
    }

    @Test func clearingACommentWritesAnEmptyLiteral() {
        let old = DamengDDLColumn(name: "c", dataType: "INT", comment: "x")
        let new = DamengDDLColumn(name: "c", dataType: "INT", comment: nil)
        #expect(modify(old, new) == ["COMMENT ON COLUMN \"S\".\"T\".\"c\" IS ''"])
    }

    @Test func aMissingAndAnEmptyCommentAreTheSame() {
        let old = DamengDDLColumn(name: "c", dataType: "INT", comment: nil)
        let new = DamengDDLColumn(name: "c", dataType: "INT", comment: "")
        #expect(modify(old, new).isEmpty)
    }

    // MARK: - Check constraints

    @Test func checkConstraintIsNamedWhenItHasAName() {
        #expect(
            DamengDDLStatements.addCheckConstraint(name: "ck", expression: " \"a\" > 0 ", table: table, quote: quote)
                == "ALTER TABLE \"S\".\"T\" ADD CONSTRAINT \"ck\" CHECK (\"a\" > 0)"
        )
        #expect(
            DamengDDLStatements.addCheckConstraint(name: "", expression: "\"b\" < 1000", table: table, quote: quote)
                == "ALTER TABLE \"S\".\"T\" ADD CHECK (\"b\" < 1000)"
        )
    }

    @Test func checkConstraintNeedsAnExpression() {
        #expect(DamengDDLStatements.addCheckConstraint(name: "ck", expression: "  ", table: table, quote: quote) == nil)
    }

    @Test func constraintDropAndRenameNeedNames() {
        #expect(
            DamengDDLStatements.dropConstraint(name: "ck", table: table, quote: quote)
                == "ALTER TABLE \"S\".\"T\" DROP CONSTRAINT \"ck\""
        )
        #expect(DamengDDLStatements.dropConstraint(name: "", table: table, quote: quote) == nil)
        #expect(
            DamengDDLStatements.renameConstraint(from: "a", to: "b", table: table, quote: quote)
                == "ALTER TABLE \"S\".\"T\" RENAME CONSTRAINT \"a\" TO \"b\""
        )
        #expect(DamengDDLStatements.renameConstraint(from: "a", to: "", table: table, quote: quote) == nil)
    }

    // MARK: - Triggers, routines, sequences

    @Test func triggerTemplateReplacesInTheTablesSchema() {
        let template = DamengDDLStatements.triggerTemplate(schema: "S", table: "T", quote: quote)
        #expect(template.hasPrefix("CREATE OR REPLACE TRIGGER \"S\".\"TRIGGER_NAME\"\nBEFORE INSERT ON \"S\".\"T\""))
        #expect(template.hasSuffix("END;"))
    }

    @Test func dropTriggerAndRoutineAreSchemaQualified() {
        #expect(DamengDDLStatements.dropTrigger(name: "tr", schema: "S", quote: quote) == "DROP TRIGGER IF EXISTS \"S\".\"tr\"")
        #expect(
            DamengDDLStatements.dropRoutine(name: "f", schema: "S", isFunction: true, quote: quote)
                == "DROP FUNCTION IF EXISTS \"S\".\"f\""
        )
        #expect(
            DamengDDLStatements.dropRoutine(name: "p", schema: "S", isFunction: false, quote: quote)
                == "DROP PROCEDURE IF EXISTS \"S\".\"p\""
        )
    }

    @Test func sequenceTemplateIsOneStatement() {
        #expect(DamengDDLStatements.sequenceTemplate.hasPrefix("CREATE SEQUENCE sequence_name"))
        #expect(DamengDDLStatements.sequenceTemplate.filter { $0 == ";" }.count == 1)
    }

    @Test("A type or default that holds more than one SQL fragment is not taken as a column's")
    func columnFragments() {
        #expect(DamengDDLStatements.isSingleFragment(type: "VARCHAR(50)", defaultValue: "'a;b'"))
        #expect(DamengDDLStatements.isSingleFragment(type: "TIMESTAMP(6) WITH TIME ZONE", defaultValue: "SYSDATE"))
        #expect(DamengDDLStatements.isSingleFragment(type: "INT", defaultValue: nil))
        #expect(!DamengDDLStatements.isSingleFragment(type: "INT", defaultValue: "1); DROP TABLE T; --"))
        #expect(!DamengDDLStatements.isSingleFragment(type: "INT); DROP TABLE T; --", defaultValue: nil))
    }
}
