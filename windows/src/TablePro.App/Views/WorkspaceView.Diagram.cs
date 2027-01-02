using Microsoft.UI.Xaml.Controls;
using TablePro.Interop;

namespace TablePro.App.Views;

public sealed partial class WorkspaceView
{
    private const string DiagramGlyph = "\uE9D9";

    public void OpenDiagram(string? schema)
    {
        foreach (var item in _tabManager.TabItems)
        {
            if (_tabManager.ContentOf(item) is DiagramTabView view && view.Shows(schema))
            {
                _tabManager.SelectedItem = item;
                return;
            }
        }

        AddDiagram(schema, null);
    }

    private void OnDiagramOpenTable(object? sender, TableName table) => OpenTable(EntryOf(table));

    private void OnDiagramShowStructure(object? sender, TableName table) => OpenTable(EntryOf(table))?.ShowStructure();

    private static ObjectEntry EntryOf(TableName table) => new(table.Schema, table.Name, ObjectKind.Table, null);

    private void AddDiagram(string? schema, IReadOnlyDictionary<string, DiagramPoint>? places, int? index = null)
    {
        if (_share is not { } share)
        {
            return;
        }

        var diagram = new DiagramTabView(share, TabContext, schema, places);
        var source = new FontIconSource { Glyph = DiagramGlyph };
        if (diagram is IPaneContent pane && ConnectionColorBrush(pane) is { } brush)
        {
            source.Foreground = brush;
        }

        _tabManager.AddTab(diagram, source, index);
        diagram.Load();
    }
}
