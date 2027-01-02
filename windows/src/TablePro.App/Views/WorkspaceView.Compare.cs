using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Views;

public sealed partial class WorkspaceView
{
    internal SessionShare<DatabaseSession>? OpenSession => _share;

    public bool CanCompareSchemas
    {
        get
        {
            try
            {
                return _session?.ComparesSchemas == true;
            }
            catch (ObjectDisposedException)
            {
                // The window let go of its session while its menu was brought up to date.
                return false;
            }
        }
    }

    // A second one goes beside the first: two comparisons are often read side by side.
    public void OpenCompare() => AddCompare(null);

    private void AddCompare(int? index)
    {
        if (_share is not { } share || !CanCompareSchemas)
        {
            return;
        }

        var view = new CompareTabView(share, TabContext);
        AddTab(view, Symbol.Switch, index);
        view.Load();
    }

    private IReadOnlyList<CompareSource> CompareSources() => Host?.CompareSources() ?? [];

    // A connection opened or closed in some window, so a comparison's choices changed.
    internal void CompareSourcesChanged()
    {
        foreach (var compare in _tabManager.TabItems.Select(_tabManager.ContentOf).OfType<CompareTabView>())
        {
            compare.ListSources();
        }
    }

    private void OnCompareScript(object? sender, ObjectSource script) =>
        OpenQueryIn(script.Sql, script.Database, stopsAtError: true);
}
