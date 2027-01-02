using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.App.Views;

// Where the shown tab's object, or the row last picked, sits: database, schema, folder and name.
public sealed partial class ObjectSidebar
{
    // The tab in front changed. The tree selects its object where that row is open already, and opens nothing for it.
    internal void Follow(ShownObject? shown)
    {
        _followed = shown;
        _picked = null;
        SelectFollowed();
    }

    // After a refresh the row picked before it goes first, as long as the tree still shows it.
    private bool SelectPicked()
    {
        if (_picked is not { } key || RowOf(key, Objects) is not { } node)
        {
            return false;
        }

        if (ObjectTree.SelectedItem is ObjectNode now && now.RowKey != key)
        {
            // The user went elsewhere in the meantime.
            _picked = null;
            return false;
        }

        // A row can have no container until the rows above it have settled, so OpenRows selects it once more then.
        if (_treeRebuilds == 0)
        {
            _picked = null;
        }

        if (Followed is { } shown && !(node is { Kind: ObjectNodeKind.Item, Entry: { } entry } && shown.Is(entry)))
        {
            _followed = null;
        }

        Select(node);
        ShowPath(PathOf(node));
        return true;
    }

    private ObjectNode? RowOf(string key, IEnumerable<ObjectNode> rows)
    {
        foreach (var row in rows)
        {
            if (row.RowKey == key)
            {
                return row;
            }

            if (_openRows.Contains(row.RowKey) && RowOf(key, row.Children) is { } found)
            {
                return found;
            }
        }

        return null;
    }

    private ShownObject? Followed => _followed is { } shown
        ? shown with { Schema = SchemaOf(shown.Schema, shown.Kind) }
        : null;

    // What names no schema is in the default one, and another schema can hold the same name. A function that names
    // none belongs to the server.
    private string? SchemaOf(string? schema, ObjectKind? kind) =>
        schema ?? (SingleSchema || kind == ObjectKind.Function ? null : _defaultSchema);

    // The filter's list, or a whole folder's, stands in for the tree.
    private void SelectFollowedInList()
    {
        var row = Followed is { } shown && ObjectList.ItemsSource is IEnumerable<ObjectNode> listed
            ? listed.FirstOrDefault(node => node.Entry is { } entry && shown.Is(entry)
                && (SingleSchema || SchemaOf(entry.Schema, entry.Kind) == shown.Schema))
            : null;
        ObjectList.SelectedItem = row;
        if (row is not null)
        {
            ObjectList.ScrollIntoView(row);
        }
    }

    private void SelectFollowed()
    {
        SelectFollowedInList();
        if (SelectPicked())
        {
            return;
        }

        if (Followed is not { } shown)
        {
            ObjectTree.SelectedItem = null;
            ShowPath([]);
            return;
        }

        if (RowOf(shown) is { } node)
        {
            Select(node);
            ShowPath(PathOf(node));
            return;
        }

        ObjectTree.SelectedItem = null;
        List<BreadcrumbItem> path = [];
        if (!SingleSchema && shown.Schema is { } schema)
        {
            path.Add(new BreadcrumbItem(schema, BreadcrumbPlace.Schema, schema, null));
        }

        if (FolderOf(shown) is { } folder)
        {
            path.Add(new BreadcrumbItem(folder.Title, BreadcrumbPlace.Row, shown.Schema, folder));
        }
        else if (path.Count > 0 || shown.Kind == ObjectKind.Function)
        {
            // Its schema has not been read, so there is no folder to go to yet, only the schema that has it. A
            // server's own function has no schema either.
            var title = Strings.Get("Folder_" + ObjectFolders.Folder(shown.Listed));
            path.Add(new BreadcrumbItem(title, BreadcrumbPlace.Schema, shown.Schema, null));
        }

        path.Add(new BreadcrumbItem(shown.Name, BreadcrumbPlace.Object, shown.Schema, null));
        ShowPath(path);
    }

    // Only for what just opened, or opening one schema would jump to the shown tab's object in another.
    private void SelectFollowedIn(ObjectNode opened)
    {
        if (SelectPicked())
        {
            return;
        }

        if (Followed is { } shown && FolderOf(shown) is { } folder
            && (ReferenceEquals(folder, opened) || opened.Children.Contains(folder)))
        {
            SelectFollowed();
        }
    }

    // The tree makes the rows after it says one is opening.
    private void SelectFollowedSoon(ObjectNode opened) =>
        DispatcherQueue.TryEnqueueUi(() => SelectFollowedIn(opened));

    // The engine can list the default schema's objects with no schema, so the schema row they sit under decides.
    private IEnumerable<ObjectNode> SchemasOf(ShownObject shown) =>
        Objects.Where(schema => shown.Schema is null || schema.Schema == shown.Schema);

    private ObjectNode? RowOf(ShownObject shown)
    {
        var folders = SingleSchema
            ? Objects
            : SchemasOf(shown).Where(schema => _openRows.Contains(schema.RowKey)).SelectMany(schema => schema.Children);
        return folders
            .Where(folder => _openRows.Contains(folder.RowKey))
            .SelectMany(folder => folder.Children)
            .FirstOrDefault(node => node is { Kind: ObjectNodeKind.Item, Entry: { } entry } && shown.Is(entry));
    }

    // A closed folder knows its objects without its rows, as does one longer than the rows it shows.
    private ObjectNode? FolderOf(ShownObject shown) =>
        (SingleSchema ? Objects : SchemasOf(shown).SelectMany(schema => schema.Children))
            .FirstOrDefault(folder => folder.Folder?.Objects.Any(shown.Is) == true);

    private void Select(ObjectNode node)
    {
        if (!ReferenceEquals(ObjectTree.SelectedItem, node))
        {
            ObjectTree.SelectedItem = node;
        }

        if (ObjectTree.ContainerFromItem(node) is TreeViewItem row)
        {
            row.StartBringIntoView();
        }
    }

    private List<BreadcrumbItem> PathOf(ObjectNode node)
    {
        List<BreadcrumbItem> path = [];
        var entry = node.Entry ?? node.Owner;
        if (!SingleSchema && SchemaOf(node.Schema, entry?.Kind) is { } schema)
        {
            path.Add(new BreadcrumbItem(schema, BreadcrumbPlace.Schema, schema, null));
        }

        if (FolderOf(node, entry) is { } folder)
        {
            path.Add(new BreadcrumbItem(folder.Title, BreadcrumbPlace.Row, folder.Schema, folder));
        }

        if (entry is not null)
        {
            path.Add(new BreadcrumbItem(entry.Name, BreadcrumbPlace.Object, entry.Schema, null));
        }

        return path;
    }

    private ObjectNode? FolderOf(ObjectNode node, ObjectEntry? entry)
    {
        if (node.Kind == ObjectNodeKind.Folder)
        {
            return node;
        }

        var folders = SingleSchema
            ? Objects
            : Objects.FirstOrDefault(schema => schema.Schema == SchemaOf(node.Schema, entry?.Kind))?.Children ?? [];
        return entry is null
            ? folders.FirstOrDefault(folder => folder.Folder is { } listed && ReferenceEquals(listed, node.Folder))
            : folders.FirstOrDefault(folder => folder.Folder?.Objects.Contains(entry) == true);
    }

    private void ShowPath(List<BreadcrumbItem> path)
    {
        _path.Clear();
        if (path.Count > 0 && _session is { Layout: DatabaseLayout.WithSchemas } && _database.Current is { } database)
        {
            _path.Add(new BreadcrumbItem(database, BreadcrumbPlace.Database, null, null));
        }

        foreach (var item in path)
        {
            _path.Add(item);
        }

        ObjectBreadcrumb.Visibility = _path.Count > 1
            ? Microsoft.UI.Xaml.Visibility.Visible
            : Microsoft.UI.Xaml.Visibility.Collapsed;
    }

    private async void OnBreadcrumbItemClicked(BreadcrumbBar sender, BreadcrumbBarItemClickedEventArgs args)
    {
        switch (args.Item)
        {
            case BreadcrumbItem { Place: BreadcrumbPlace.Database }:
                await ShowDatabaseMenuAsync().ConfigureAwait(true);
                break;
            case BreadcrumbItem { Place: BreadcrumbPlace.Schema, Schema: { } schema }:
                RevealSchema(schema);
                break;
            case BreadcrumbItem { Row: { } row }:
                ObjectFilter.Text = string.Empty;
                ShowTree();
                _followed = null;
                _picked = null;
                if (Objects.FirstOrDefault(schema => schema.Children.Contains(row)) is { } parent
                    && ObjectTree.ContainerFromItem(parent) is TreeViewItem { IsExpanded: false } closed)
                {
                    closed.IsExpanded = true;
                    ObjectTree.UpdateLayout();
                }

                Select(row);
                ShowPath(PathOf(row));
                break;
            default:
                break;
        }
    }
}

internal enum BreadcrumbPlace
{
    Database,
    Schema,
    Row,
    Object,
}

internal sealed record BreadcrumbItem(string Label, BreadcrumbPlace Place, string? Schema, ObjectNode? Row)
{
    public override string ToString() => Label;
}
