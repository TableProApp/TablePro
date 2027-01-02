using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Views;

// What the object pane's rows and menus ask of the workspace around it.
internal interface IObjectCommands
{
    CatalogAbilities Abilities { get; }

    SqlTransfer Transfer { get; }

    bool CanBackUpDatabase { get; }

    bool CanRestoreDatabase { get; }

    // An export, an import, a catalog change or a save of the waiting ones runs now.
    bool IsBusy { get; }

    bool IsSavingPending { get; }

    bool CanTruncate(ObjectEntry entry);

    bool CanDrop(ObjectEntry entry);

    // False for an object with nothing to open.
    bool Open(ObjectEntry entry);

    void OpenInNewTab(ObjectEntry entry);

    void ShowStructure(ObjectEntry entry);

    void ShowDdl(ObjectEntry entry);

    void OpenDiagram(string? schema);

    void NewTable(string? schema);

    void PickDatabase(DatabaseSession session, string name);

    Task NewDatabaseAsync();

    Task NewSchemaAsync();

    Task DropDatabaseAsync(string database);

    Task DropSchemaAsync(string schema);

    Task TruncateAsync(ObjectEntry entry);

    Task DropAsync(ObjectEntry entry);

    Task MaintainAsync(ObjectEntry entry, MaintenanceOpInfo info);

    Task ImportCsvAsync(ObjectEntry entry);

    Task ImportCsvNewTableAsync(string? schema);

    Task ExportDatabaseAsync(string? schema, string? database);

    Task ImportSqlFileAsync(string? database);

    Task BackUpDatabaseAsync();

    Task RestoreDatabaseAsync();
}
