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

        foreach (var item in Tabs.TabItems.OfType<TabViewItem>())
        {
            if (item.Content is DiagramTabView view && view.Shows(schema))
            {
                Tabs.SelectedItem = item;
                return;
            }
        }

        var diagram = new DiagramTabView(share, TabContext, schema, null);
        var tabItem = new TabViewItem
        {
            Header = diagram.Title,
            IconSource = new FontIconSource { Glyph = DiagramGlyph },
            Content = diagram,
        };
        Take(tabItem);
        diagram.Load();
    }
}
