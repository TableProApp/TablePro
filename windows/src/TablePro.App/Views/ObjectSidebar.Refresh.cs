using Microsoft.UI.Xaml;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// A refresh reads what is open into rows of its own and merges them in one go, so a row that stays keeps its place, the
// focus and the selection.
public sealed partial class ObjectSidebar
{
    private async Task RefreshRowsAsync(DatabaseSession session, List<SchemaEntry> shown, CancellationToken token)
    {
        var single = shown.Count <= 1;
        var defaultSchema = shown.FirstOrDefault(schema => schema.IsDefault)?.Name;
        var only = shown.Count == 1 ? shown[0].Name : null;
        List<ObjectNode> next = [];
        if (single)
        {
            var objects = await session.RefreshObjectsAsync(ObjectScope.DefaultSchema, token).ConfigureAwait(true);
            // The core may answer after the cancel, and its answer then is the replaced load's.
            token.ThrowIfCancellationRequested();
            // The filter reads the same list where there is one schema.
            _staleCatalog = false;
            var folders = await GroupAsync(objects).ConfigureAwait(true);
            token.ThrowIfCancellationRequested();
            next.AddRange(folders.Select(folder => FolderNode(only, folder)));
            // The first objects of an empty database show as they do when it opens.
            if (Objects.Count == 0 && next.FirstOrDefault(node => node.Folder?.Kind == FolderKind.Tables) is { } tables)
            {
                _openRows.Add(tables.RowKey);
            }
        }
        else
        {
            foreach (var schema in shown.OrderByDescending(schema => schema.IsDefault))
            {
                _stale.Add(schema.Name);
                next.Add(SchemaNode(schema.Name));
            }

            // A second schema puts schema rows above the folders, and the schema they listed stays open.
            if (SingleSchema && (Objects.FirstOrDefault()?.Schema ?? defaultSchema) is { } kept)
            {
                _openRows.Add(SchemaNode(kept).RowKey);
            }
        }

        // The person can open a row meanwhile, so what is open is asked again after each read.
        HashSet<ObjectNode> read = [];
        List<ObjectReadFailure> failures = [];
        while (NextOpen(next, read) is { } row)
        {
            read.Add(row);
            switch (row.Kind)
            {
                case ObjectNodeKind.Schema:
                    await RefreshSchemaAsync(session, row, failures, token).ConfigureAwait(true);
                    break;
                case ObjectNodeKind.Item:
                    await ReadStructureAsync(row).ConfigureAwait(true);
                    break;
                default:
                    RealizeFolder(row);
                    break;
            }

            token.ThrowIfCancellationRequested();
        }

        MarkOpen(next);
        MarkPending(next);
        _defaultSchema = defaultSchema;
        SingleSchema = single;
        _onlySchema = only;
        // A filter typed during the reads may have read the other scope.
        ForgetCatalog();
        _picked ??= (ObjectTree.SelectedItem as ObjectNode)?.RowKey;
        _treeRebuilds++;
        try
        {
            var focus = RowList.Merge(ObjectTree, Objects, next, ObjectFilter);
            _focus = focus?.Over(_focus) ?? _focus;
        }
        finally
        {
            _treeRebuilds--;
        }

        _reads.TreeRead(isEmpty: Objects.Count == 0);
        failures.ForEach(_reads.Fail);
        OpenRows(Objects);
        SelectFollowed();
        if (_treeRebuilds == 0)
        {
            SettleRows();
        }
    }

    private async Task RefreshSchemaAsync(
        DatabaseSession session, ObjectNode row, List<ObjectReadFailure> failures, CancellationToken token)
    {
        var schema = row.Schema!;
        try
        {
            var objects = await session.RefreshObjectsAsync(ObjectScope.Schema(schema), token).ConfigureAwait(true);
            AddFolders(row.Children, schema, await GroupAsync(objects).ConfigureAwait(true));
            row.HasUnrealizedChildren = false;
            _stale.Remove(schema);
        }
        catch (TableProException exception) when (!token.IsCancellationRequested)
        {
            // What the schema showed stays until it can be read.
            foreach (var child in Objects.FirstOrDefault(shown => shown.RowKey == row.RowKey)?.Children ?? [])
            {
                row.Children.Add(child);
            }

            failures.Add(new ObjectReadFailure(
                ObjectReadKind.Schema,
                schema,
                Strings.Error(exception.Error),
                () => Objects.FirstOrDefault(shown => shown.RowKey == row.RowKey) is { } shown
                    ? RetrySchemaAsync(shown)
                    : Task.CompletedTask));
        }
    }

    private ObjectNode? NextOpen(IEnumerable<ObjectNode> rows, HashSet<ObjectNode> read)
    {
        foreach (var row in rows.Where(row => _openRows.Contains(row.RowKey)))
        {
            if (row.HasUnrealizedChildren && !read.Contains(row))
            {
                return row;
            }

            if (NextOpen(row.Children, read) is { } below)
            {
                return below;
            }
        }

        return null;
    }

    private void MarkOpen(IEnumerable<ObjectNode> rows)
    {
        foreach (var row in rows)
        {
            row.StartsExpanded = _openRows.Contains(row.RowKey);
            MarkOpen(row.Children);
        }
    }

    // The tree moves the focus and drops the selection of rows whose place changed, so both are set once more.
    private void SettleRows()
    {
        SelectPicked();
        if (_treeRebuilds > 0 || _focus is not { } place)
        {
            return;
        }

        _focus = null;
        if (RowList.FocusedRow(ObjectTree) is { } row && RowList.FocusedKey<ObjectNode>(ObjectTree) is { } on
            && place.Target(on, (ObjectTree.SelectedItem as ObjectNode)?.RowKey, key => RowOf(key, Objects) is not null) is { } wanted
            && RowOf(wanted, Objects) is { } target)
        {
            RowList.Focus(ObjectTree, target, row.FocusState);
        }
    }
}
