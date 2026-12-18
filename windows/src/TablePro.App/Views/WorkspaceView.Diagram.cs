using Microsoft.UI.Xaml.Controls;

namespace TablePro.App.Views;

public sealed partial class WorkspaceView
{
    private const string DiagramGlyph = "\uE9D9";

    public void OpenDiagram(string? schema)
    {
        if (_share is not { } share)
        {
            return;
        }

        foreach (var item in _tabManager.TabItems)
        {
            if (_tabManager.ContentOf(item) is DiagramTabView view && view.Shows(schema))
            {
                _tabManager.SelectedItem = item;
                return;
            }
        }

        var diagram = new DiagramTabView(share, TabContext, schema, null);
        var source = new FontIconSource { Glyph = DiagramGlyph };
        if (diagram is IPaneContent pane && ConnectionColorBrush(pane) is { } brush)
        {
            source.Foreground = brush;
        }

        var tabItem = new TabViewItem
        {
            Header = diagram.Title,
            IconSource = source,
            Content = diagram,
        };
        Take(tabItem);
        diagram.Load();
    }
}
