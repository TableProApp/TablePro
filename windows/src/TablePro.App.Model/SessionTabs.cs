namespace TablePro.App.Model;

public static class SessionTabs
{
    // Definition, key, new table, terminal, processes, diagram and compare tabs are left out: an older build reads an
    // unknown TabKind as a broken file and loses the session, and a terminal's program does not outlive the app.
    public static (IReadOnlyList<SessionTab> Tabs, int Selected) Persisted(
        IReadOnlyList<SessionTab> tabs,
        int selected) =>
        Without(tabs, selected, tab => tab.Kind is TabKind.Definition or TabKind.Key or TabKind.NewTable or TabKind.Terminal
            or TabKind.Processes or TabKind.Diagram or TabKind.Compare);

    // What a reconnect brings back, in place: every tab but a client's terminal, whose program ended with the old session.
    public static (IReadOnlyList<SessionTab> Tabs, int Selected) Reconnected(
        IReadOnlyList<SessionTab> tabs,
        int selected) =>
        Without(tabs, selected, tab => tab is { Kind: TabKind.Terminal, KeepsRunning: false });

    // A second tab on the same thing. Its name, its file or team query, the unsaved edits and the open transaction stay
    // with the first.
    public static SessionTab Copy(SessionTab tab)
    {
        ArgumentNullException.ThrowIfNull(tab);
        return tab with
        {
            CustomTitle = null,
            FilePath = null,
            FileStamp = null,
            FileUnsaved = false,
            TeamQuery = null,
            RecoverFile = false,
            Edits = null,
            HeldTransaction = false,
        };
    }

    private static (IReadOnlyList<SessionTab> Tabs, int Selected) Without(
        IReadOnlyList<SessionTab> tabs,
        int selected,
        Func<SessionTab, bool> leftOut)
    {
        ArgumentNullException.ThrowIfNull(tabs);
        List<SessionTab> kept = [];
        var keptSelected = 0;
        for (var index = 0; index < tabs.Count; index++)
        {
            if (leftOut(tabs[index]))
            {
                continue;
            }

            // A left-out tab that was selected hands the selection to the nearest kept tab before it.
            if (index <= selected)
            {
                keptSelected = kept.Count;
            }

            kept.Add(tabs[index]);
        }

        return (kept, keptSelected);
    }
}
