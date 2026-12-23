using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Views;

// What a table or definition tab shows; a table tab's kind is left open, since everything that has rows reads alike.
internal readonly record struct ShownObject(string? Schema, string Name, ObjectKind? Kind, string? ParentTable)
{
    // The kind its folder in the tree is for.
    public ObjectKind Listed { get; private init; } = Kind ?? ObjectKind.Table;

    public static ShownObject? Of(object? content) => content switch
    {
        TableTabView table => new ShownObject(table.Model.Table.Schema, table.Model.Table.Name, null, null)
        {
            Listed = table.Model.ObjectKind,
        },
        DefinitionTabView definition =>
            new ShownObject(definition.Entry.Schema, definition.Entry.Name, definition.Entry.Kind, definition.Entry.ParentTable),
        _ => null,
    };

    // A key too, which the tree lists; the cleanup of gone objects leaves keys alone, since only some are listed.
    public static ShownObject? InTree(object? content) => content is KeyTabView key
        ? new ShownObject(null, key.Key, ObjectKind.Key, null)
        : Of(content);

    // A tab opened from the tree and one restored can spell the default schema apart, so a name with no schema on
    // either side is the same object; a trigger is its table's.
    public bool Is(ObjectEntry entry) =>
        entry.Name == Name
        && (Kind is null ? ObjectFolders.HasRows(entry.Kind) : (entry.Kind == Kind && entry.ParentTable == ParentTable))
        && (entry.Schema is null || Schema is null || entry.Schema == Schema);
}
