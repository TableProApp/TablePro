// A trigger staged on the Structure view waits for Save with the table's other changes.

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct StagedTriggerChangesTests {
    private let create = "CREATE TRIGGER trg_new BEFORE INSERT ON users FOR EACH ROW SET NEW.x = 1"

    @Test("The name comes from the CREATE TRIGGER header, past OR REPLACE, the schema and quotes")
    func namesTheTrigger() {
        #expect(StagedTriggerChanges.name(in: create, databaseType: .mysql) == "trg_new")
        #expect(StagedTriggerChanges.name(in: "CREATE OR REPLACE TRIGGER \"public\".\"Audit\" AFTER UPDATE ON t", databaseType: .postgresql) == "Audit")
        let function = """
            CREATE OR REPLACE FUNCTION public.trigger_function() RETURNS trigger AS $$ BEGIN RETURN NEW; END $$ LANGUAGE plpgsql;
            CREATE TRIGGER orders_audit AFTER INSERT ON public.orders FOR EACH ROW EXECUTE FUNCTION public.trigger_function();
            """
        #expect(StagedTriggerChanges.name(in: function, databaseType: .postgresql) == "orders_audit")
        #expect(StagedTriggerChanges.name(in: "select 1", databaseType: .mysql) == String(localized: "New Trigger"))
        #expect(StagedTriggerChanges.name(in: "CREATE DEFINER=`root`@`%` TRIGGER `trg` BEFORE INSERT ON t", databaseType: .mysql) == "trg")
        #expect(StagedTriggerChanges.name(in: "-- CREATE TRIGGER nope\nCREATE TRIGGER [dbo].[real] ON t AFTER INSERT", databaseType: .mssql) == "real")
        #expect(StagedTriggerChanges.name(in: "CREATE DEFINER=CURRENT_USER TRIGGER audit BEFORE INSERT ON t", databaseType: .mysql) == "audit")
        #expect(StagedTriggerChanges.name(in: "CREATE DEFINER='root'@'localhost' TRIGGER audit BEFORE INSERT ON t", databaseType: .mysql) == "audit")
        #expect(StagedTriggerChanges.name(in: "CREATE DEFINER = `root`@`%` TRIGGER audit BEFORE INSERT ON t", databaseType: .mysql) == "audit")
        #expect(StagedTriggerChanges.name(in: "CREATE TRIGGER \"a\"\"b\" AFTER UPDATE ON t", databaseType: .postgresql) == "a\"b")
        #expect(StagedTriggerChanges.name(in: "CREATE TRIGGER [a]] b] ON dbo.orders AFTER INSERT AS SELECT 1", databaseType: .mssql) == "a] b")
        #expect(StagedTriggerChanges.name(in: "CREATE TRIGGER [dbo].[a]].b] ON dbo.orders AFTER INSERT AS SELECT 1", databaseType: .mssql) == "a].b")
        #expect(TriggerStatementShape.timing(in: function) == "AFTER")
        #expect(TriggerStatementShape.events(in: "CREATE TRIGGER t BEFORE INSERT OR UPDATE ON x") == "INSERT, UPDATE")
        let sqlServer = "CREATE OR ALTER TRIGGER [dbo].[trg] ON [dbo].[orders] AFTER INSERT, UPDATE AS BEGIN SET NOCOUNT ON; END"
        #expect(TriggerStatementShape.timing(in: sqlServer) == "AFTER")
        #expect(TriggerStatementShape.events(in: sqlServer) == "INSERT, UPDATE")
        #expect(TriggerStatementShape.events(in: "CREATE TRIGGER trg ON orders FOR DELETE AS SELECT 1") == "DELETE")
        #expect(TriggerStatementShape.events(in: "CREATE TRIGGER t AFTER UPDATE ON orders FOR EACH ROW EXECUTE FUNCTION delete_row()") == "UPDATE")
    }

    @Test("Editing a staged create keeps it a create with the new text")
    func editingACreateStaysACreate() throws {
        let staged = StagedTriggerChanges.creating(create, databaseType: .mysql, in: [])
        let entry = try #require(staged.first)
        let edited = StagedTriggerChanges.editing(
            entry.id, existing: nil, originalDefinition: "", sql: create + " -- v2", databaseType: .mysql, in: staged
        )
        #expect(edited.count == 1)
        #expect(edited.first?.kind == .create)
        #expect(edited.first?.sql.hasSuffix("-- v2") == true)
        #expect(edited.first?.id == entry.id)
    }

    @Test("An existing trigger keeps the definition first read through later edits")
    func editKeepsTheFirstDefinition() throws {
        let first = StagedTriggerChanges.editing(
            nil, existing: "trg_a", originalDefinition: "ORIGINAL", sql: "CREATE TRIGGER trg_a v1", databaseType: .mysql, in: []
        )
        let entry = try #require(first.first)
        let second = StagedTriggerChanges.editing(
            entry.id, existing: nil, originalDefinition: "", sql: "CREATE TRIGGER trg_a v2", databaseType: .mysql, in: first
        )
        #expect(second.count == 1)
        #expect(second.first?.kind == .edit(originalName: "trg_a", originalDefinition: "ORIGINAL"))
        #expect(second.first?.sql == "CREATE TRIGGER trg_a v2")
    }

    @Test("Dropping a staged create stages nothing; dropping an edited trigger replaces the edit")
    func dropping() throws {
        let created = StagedTriggerChanges.creating(create, databaseType: .mysql, in: [])
        let createdID = try #require(created.first?.id)
        #expect(StagedTriggerChanges.dropping("trg_new", entryID: createdID, in: created).isEmpty)

        let edited = StagedTriggerChanges.editing(
            nil, existing: "trg_a", originalDefinition: "ORIGINAL", sql: "CREATE TRIGGER trg_a v1", databaseType: .mysql, in: []
        )
        let dropped = StagedTriggerChanges.dropping("trg_a", entryID: edited.first?.id, in: edited)
        #expect(dropped.count == 1)
        #expect(dropped.first?.kind == .drop)
        #expect(dropped.first?.name == "trg_a")
    }

    @Test("The list shows a staged create as added, an edit as edited, a drop as removed, and a drop with a create of its name as one replaced trigger")
    func mergedList() {
        let loaded = [
            TriggerInfo(name: "trg_a", timing: "BEFORE", event: "INSERT", statement: "", table: "users"),
            TriggerInfo(name: "trg_b", timing: "AFTER", event: "UPDATE", statement: "", table: "users"),
            TriggerInfo(name: "trg_c", timing: "AFTER", event: "DELETE", statement: "", table: "users")
        ]
        var staged = StagedTriggerChanges.creating(create, databaseType: .mysql, in: [])
        staged = StagedTriggerChanges.editing(nil, existing: "trg_a", originalDefinition: "X", sql: "CREATE TRIGGER trg_a v2", databaseType: .mysql, in: staged)
        staged = StagedTriggerChanges.dropping("trg_b", entryID: nil, in: staged)
        staged = StagedTriggerChanges.dropping("trg_c", entryID: nil, in: staged)
        staged = StagedTriggerChanges.creating("CREATE TRIGGER trg_c AFTER INSERT ON users", databaseType: .mysql, in: staged)

        let list = TriggerStagedList.merge(loaded: loaded, staged: staged, table: "users", schema: nil, databaseType: .mysql)

        #expect(list.triggers.map(\.name) == ["trg_a", "trg_b", "trg_c", "trg_new"])
        #expect(list.changes[loaded[0].id] == .edited)
        #expect(list.changes[loaded[1].id] == .removed)
        #expect(list.changes[loaded[2].id] == .edited)
        #expect(list.triggers[0].definition == "CREATE TRIGGER trg_a v2")
        let added = list.triggers[3]
        #expect(list.changes[added.id] == .added)
        #expect(added.timing == "BEFORE")
        #expect(added.event == "INSERT")
    }

    @Test("The pending changes bar counts a staged trigger as added, edited or deleted")
    @MainActor
    func summaryCountsTriggers() {
        let manager = StructureChangeManager()
        var staged = StagedTriggerChanges.creating(create, databaseType: .mysql, in: [])
        staged = StagedTriggerChanges.dropping("trg_b", entryID: nil, in: staged)
        manager.stageTriggers(staged, actionName: "Test")

        #expect(manager.hasChanges)
        #expect(manager.pendingChangeCount == 2)
        #expect(manager.changeSummary.added == 1)
        #expect(manager.changeSummary.deleted == 1)

        manager.undo()
        #expect(!manager.hasChanges)
        manager.redo()
        #expect(manager.stagedTriggers.count == 2)

        manager.discardChanges()
        #expect(manager.stagedTriggers.isEmpty)
        #expect(!manager.hasChanges)
    }
}
