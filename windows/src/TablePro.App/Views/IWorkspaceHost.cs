using Microsoft.UI;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Views;

// The window a workspace shows in, which moves its tabs between windows.
internal interface IWorkspaceHost
{
    // The window that holds the rail; TabView hides and closes the window whose last tab is dragged away.
    bool IsPrimary { get; }

    // False for a window kept hidden for the next drag, which no tab may be dropped into.
    bool AcceptsTabs { get; }

    bool CanMoveTabs { get; }

    // The window the user works in now.
    bool IsInFront { get; }

    // Whether the window's shared strip shows this workspace's selection, not another connection's.
    bool Shows(WorkspaceView workspace);

    // Takes one workspace's tabs out of the shared strip without selecting another connection's.
    void RemoveTabs(IReadOnlyList<TabViewItem> tabs);

    WindowId TearOutWindow(OpenConnection connection);

    void TearOut(TabViewItem tab, WindowId window);

    void MoveToNewWindow(TabViewItem tab);

    // At once and on this thread, before a table tab's save sends anything; a refused write is logged.
    bool WriteSessionNow();

    // Brings the tab that edits this one's query together already to the front. False when there is none.
    bool ShowShared(QueryTabView query);

    // Settings on one of its pages, in the window with the rail.
    void ShowSettings(SettingsPage page);

    // A query tab's run finished without an error: the one moment the license ask may come (docs/decisions/0032).
    void NoteQueryFinished();

    // The open connections of every window, each session once.
    IReadOnlyList<CompareSource> CompareSources();

    // A connection opened or closed, so the lists made of them are out of date.
    void OpenSessionsChanged();

    // Every window's workspace on this session, whose query tabs number as one strip, as macOS numbers a connection's.
    IEnumerable<WorkspaceView> WorkspacesOf(DatabaseSession session);
}
