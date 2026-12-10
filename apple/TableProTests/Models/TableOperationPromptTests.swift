//
//  TableOperationPromptTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct TableOperationPromptTests {
    private func prompt(
        _ operationType: TableOperationType,
        tableName: String = "users",
        tableCount: Int = 1,
        cascadeSupported: Bool = false,
        foreignKeyDisableSupported: Bool = false
    ) -> TableOperationPrompt {
        TableOperationPrompt(
            operationType: operationType,
            tableName: tableName,
            tableCount: tableCount,
            cascadeSupported: cascadeSupported,
            foreignKeyDisableSupported: foreignKeyDisableSupported
        )
    }

    // MARK: - Message Text

    @Test("Drop single table names the table")
    func dropSingleTableMessage() {
        #expect(prompt(.drop).messageText == "Drop the Table “users”?")
    }

    @Test("Drop multiple tables counts them")
    func dropMultipleTablesMessage() {
        #expect(prompt(.drop, tableCount: 3).messageText == "Drop 3 Tables?")
    }

    @Test("Truncate single table names the table")
    func truncateSingleTableMessage() {
        #expect(prompt(.truncate, tableName: "orders").messageText == "Delete All Rows from “orders”?")
    }

    @Test("Truncate multiple tables counts them")
    func truncateMultipleTablesMessage() {
        #expect(prompt(.truncate, tableCount: 5).messageText == "Delete All Rows from 5 Tables?")
    }

    // MARK: - Informative Text

    @Test("A single table's message says the change waits for Save")
    func singleTableInformativeText() {
        #expect(prompt(.drop).informativeText == "Nothing changes in the database until you save.")
    }

    @Test("Multiple tables explain that options are shared")
    func multipleTablesInformativeText() {
        #expect(prompt(.drop, tableCount: 2).informativeText.isEmpty == false)
    }

    // MARK: - Buttons

    @Test("Confirm button carries the operation verb")
    func confirmButtonTitles() {
        #expect(prompt(.drop).confirmButtonTitle == "Drop")
        #expect(prompt(.truncate).confirmButtonTitle == "Delete All Rows")
    }

    // MARK: - Cascade

    @Test("Cascade is enabled only when the driver supports it")
    func cascadeEnablement() {
        #expect(prompt(.drop, cascadeSupported: true).isCascadeEnabled)
        #expect(prompt(.drop, cascadeSupported: false).isCascadeEnabled == false)
        #expect(prompt(.truncate, cascadeSupported: true).isCascadeEnabled)
        #expect(prompt(.truncate, cascadeSupported: false).isCascadeEnabled == false)
    }

    @Test("Drop cascade description explains the dependency")
    func dropCascadeDescription() {
        #expect(prompt(.drop, cascadeSupported: true).cascadeDescription.contains("depend on this table"))
    }

    @Test("Truncate cascade description explains foreign keys when supported")
    func truncateCascadeDescriptionSupported() {
        #expect(prompt(.truncate, cascadeSupported: true).cascadeDescription.contains("foreign keys"))
    }

    @Test("Truncate cascade description says unsupported when it is")
    func truncateCascadeDescriptionUnsupported() {
        #expect(prompt(.truncate, cascadeSupported: false).cascadeDescription.contains("Not supported"))
    }

    // MARK: - Ignore Foreign Keys

    @Test("Ignore foreign keys is enabled only when the driver supports it")
    func ignoreForeignKeysEnablement() {
        #expect(prompt(.drop, foreignKeyDisableSupported: true).isIgnoreForeignKeysEnabled)
        #expect(prompt(.drop, foreignKeyDisableSupported: false).isIgnoreForeignKeysEnabled == false)
    }

    @Test("Supported drivers show no explanation")
    func ignoreForeignKeysDescriptionSupported() {
        #expect(prompt(.drop, foreignKeyDisableSupported: true).ignoreForeignKeysDescription == nil)
    }

    @Test("Unsupported drivers that cascade point at CASCADE")
    func ignoreForeignKeysDescriptionSuggestsCascade() {
        let description = prompt(.drop, cascadeSupported: true, foreignKeyDisableSupported: false)
            .ignoreForeignKeysDescription
        #expect(description?.contains("CASCADE") == true)
    }

    @Test("Unsupported drivers without cascade say only that")
    func ignoreForeignKeysDescriptionPlain() {
        let description = prompt(.drop, cascadeSupported: false, foreignKeyDisableSupported: false)
            .ignoreForeignKeysDescription
        #expect(description != nil)
        #expect(description?.contains("CASCADE") == false)
    }

    // MARK: - Options Clamping

    @Test("A checked box on an unsupported option never reaches the driver")
    func optionsClampToSupportedCapabilities() {
        let unsupported = prompt(.drop, cascadeSupported: false, foreignKeyDisableSupported: false)
        let options = unsupported.options(ignoreForeignKeys: true, cascade: true)
        #expect(options.ignoreForeignKeys == false)
        #expect(options.cascade == false)
    }

    @Test("Supported options pass through")
    func optionsPassThroughWhenSupported() {
        let supported = prompt(.drop, cascadeSupported: true, foreignKeyDisableSupported: true)
        let options = supported.options(ignoreForeignKeys: true, cascade: true)
        #expect(options.ignoreForeignKeys)
        #expect(options.cascade)
    }

    @Test("Unchecked boxes stay off")
    func optionsRespectUncheckedBoxes() {
        let supported = prompt(.drop, cascadeSupported: true, foreignKeyDisableSupported: true)
        #expect(supported.options(ignoreForeignKeys: false, cascade: false) == TableOperationOptions())
    }

    @Test("Each option is clamped independently")
    func optionsClampIndependently() {
        let cascadeOnly = prompt(.drop, cascadeSupported: true, foreignKeyDisableSupported: false)
        let options = cascadeOnly.options(ignoreForeignKeys: true, cascade: true)
        #expect(options.ignoreForeignKeys == false)
        #expect(options.cascade)
    }

    // MARK: - TableOperationOptions

    @Test("Default options are both off")
    func defaultOptions() {
        let options = TableOperationOptions()
        #expect(options.ignoreForeignKeys == false)
        #expect(options.cascade == false)
    }

    // MARK: - TableOperationType

    @Test("TableOperationType raw values are stable")
    func operationTypeRawValues() {
        #expect(TableOperationType.truncate.rawValue == "truncate")
        #expect(TableOperationType.drop.rawValue == "drop")
    }
}
