using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// A table's row opens into its columns, indexes and foreign keys, read once per expand through the structure the
// Structure view reads; a view shows its columns, and indexes where the engine keeps some on it.
public sealed partial class WorkspaceView
{
    private static bool HasStructure(ObjectEntry entry) => ObjectFolders.HasRows(entry.Kind);

    private static bool IsTableKind(ObjectKind kind) => kind is ObjectKind.Table or ObjectKind.PartitionedTable;

    private async Task RealizeStructureAsync(ObjectNode node)
    {
        if (node.Entry is not { } entry || _session is not { } session)
        {
            return;
        }

        node.HasUnrealizedChildren = false;
        TableStructure structure;
        try
        {
            structure = await session.GetStructureAsync(new TableName(entry.Schema, entry.Name), entry.Kind)
                .ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            // Expanding the row again reads it again.
            node.Children.Clear();
            node.Children.Add(new ObjectNode(ObjectNodeKind.Note, Strings.Error(exception.Error)) { Icon = Symbol.Important });
            node.HasUnrealizedChildren = true;
            return;
        }
        catch (ObjectDisposedException)
        {
            return;
        }

        if (!Holds(session))
        {
            return;
        }

        node.Children.Clear();
        node.Children.Add(StructureFolder(entry, "StructureColumns", structure.Columns.Select(column => ColumnNode(entry, column))));
        if (IsTableKind(entry.Kind) || structure.Indexes.Count > 0)
        {
            node.Children.Add(StructureFolder(entry, "StructureIndexes", structure.Indexes.Select(index => IndexNode(entry, index))));
        }

        if (IsTableKind(entry.Kind) || structure.ForeignKeys.Count > 0)
        {
            node.Children.Add(StructureFolder(
                entry, "StructureForeignKeys", structure.ForeignKeys.Select(key => ForeignKeyNode(entry, key))));
        }
    }

    private static ObjectNode StructureFolder(ObjectEntry owner, string title, IEnumerable<ObjectNode> parts)
    {
        var folder = new ObjectNode(ObjectNodeKind.StructureFolder, Strings.Get(title))
        {
            Icon = Symbol.Folder,
            Owner = owner,
            Schema = owner.Schema,
        };
        foreach (var part in parts)
        {
            folder.Children.Add(part);
        }

        folder.Detail = folder.Children.Count.ToString(CultureInfo.CurrentCulture);
        return folder;
    }

    private static ObjectNode ColumnNode(ObjectEntry owner, StructureColumn column) =>
        new(ObjectNodeKind.Column, column.Name)
        {
            Icon = column.PrimaryKey ? Symbol.Permissions : Symbol.Document,
            Owner = owner,
            Schema = owner.Schema,
            Detail = column.PrimaryKey
                ? Strings.Format("StructureColumnPrimaryKey", column.TypeName)
                : column.TypeName,
        };

    private static ObjectNode IndexNode(ObjectEntry owner, StructureIndex index) =>
        new(ObjectNodeKind.Index, index.Name)
        {
            Icon = Symbol.Bookmarks,
            Owner = owner,
            Schema = owner.Schema,
            Detail = Strings.Format(
                index.Primary ? "StructureIndexPrimary" : index.Unique ? "StructureIndexUnique" : "StructureIndexOn",
                Strings.List(index.Keys)),
        };

    private static ObjectNode ForeignKeyNode(ObjectEntry owner, StructureForeignKey key) =>
        new(ObjectNodeKind.ForeignKey, key.Name)
        {
            Icon = Symbol.Link,
            Owner = owner,
            Schema = owner.Schema,
            Detail = Strings.Format(
                "StructureForeignKeyDetail",
                Strings.List(key.Columns),
                key.ReferencedSchema is { } schema && !string.Equals(schema, owner.Schema, StringComparison.Ordinal)
                    ? $"{schema}.{key.ReferencedTable}"
                    : key.ReferencedTable,
                Strings.List(key.ReferencedColumns)),
        };

    // A column, index or key copies its name, and its table opens on Structure.
    private void ShowStructureMenu(FrameworkElement row, ObjectEntry owner, ObjectNode part, ContextRequestedEventArgs args)
    {
        var menu = new MenuFlyout();
        menu.Items.Add(ObjectMenuItem("ObjectMenuShowStructure", Symbol.List, () => OpenTable(owner)?.ShowStructure()));
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(ObjectMenuItem("ObjectMenuCopyName", Symbol.Copy, () => AppClipboard.Copy(part.Title, row)));
        ShowMenu(menu, row, args);
    }
}
