using TablePro.Interop;

namespace TablePro.App.Model;

// What a foreign key's dialog picks from: the tables of a schema and a table's columns, read through the tab's session.
public sealed class DesignReferences(ITabSession session)
{
    // The tables a key may reference, by name; a schema that cannot be read offers none and the name is typed.
    public async Task<IReadOnlyList<TableName>> TablesAsync(string? schema, CancellationToken cancellationToken)
    {
        try
        {
            var scope = schema is null ? ObjectScope.DefaultSchema : ObjectScope.Schema(schema);
            var objects = await session.GetObjectsAsync(scope, cancellationToken).ConfigureAwait(true);
            return
            [
                .. objects
                    .Where(entry => entry.Kind is ObjectKind.Table or ObjectKind.PartitionedTable)
                    .Select(entry => new TableName(entry.Schema ?? schema, entry.Name))
                    .OrderBy(table => table.Name, StringComparer.CurrentCultureIgnoreCase),
            ];
        }
        catch (Exception exception) when (Unread(exception))
        {
            return [];
        }
    }

    // A table that cannot be read leaves its columns to be typed.
    public async Task<IReadOnlyList<string>> ColumnsAsync(TableName table, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(table);
        try
        {
            var structure = await session.GetStructureAsync(table, ObjectKind.Table, cancellationToken).ConfigureAwait(true);
            return [.. structure.Columns.Select(column => column.Name)];
        }
        catch (Exception exception) when (Unread(exception))
        {
            return [];
        }
    }

    // A read the core refused, cancelled, or one the closed tab's session could not make all leave the name typed.
    private static bool Unread(Exception exception) =>
        exception is TableProException or OperationCanceledException or ObjectDisposedException;
}
