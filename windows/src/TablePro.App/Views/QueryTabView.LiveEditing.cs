using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Editor;
using TablePro.Editor.Model;
using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.App.Views;

// Editing a vault's query together (docs/decisions/0070-editing-a-query-together.md): the bar under the editor, what it
// has to say above the text, and the others' carets.
public sealed partial class QueryTabView
{
    private (LiveNotice? Notice, bool OffersAgain) _shownLiveNotice;
    private LivePeopleAnnouncer? _livePeople;

    // Set by the workspace: opens a text in a tab that doesn't come to the front, and says whether it could.
    internal Func<string, string, object?>? OpensLooseTab { get; set; }

    internal Action<object>? ClosesLooseTab { get; set; }

    internal Func<bool>? WritesSession { get; set; }

    // Set by the workspace: brings the tab that edits this query together already to the front, in any window.
    internal Func<QueryTabView, bool>? ShowsShared { get; set; }

    internal bool CanEditTogether => _model.ShowsLiveBar;

    internal bool IsEditingTogether => _model.IsEditingTogether;

    internal bool Shares(QueryTabView other) =>
        !ReferenceEquals(this, other) && IsEditingTogether && _model.TeamQuery is { } mine && other._model.TeamQuery is { } theirs
        && mine.TeamId == theirs.TeamId && mine.Id == theirs.Id;

    private LiveQuerySession? Live => _model.Live?.Session;

    internal async void ToggleEditTogether()
    {
        if (Live is not null)
        {
            _model.Live!.Leave();
        }
        else if (ShowsShared?.Invoke(this) != true)
        {
            await _model.EditTogetherAsync().ConfigureAwait(true);
        }
    }

    string ILiveQueryView.LiveText => SqlText.Document.Snapshot();

    IReadOnlyList<LiveSelection> ILiveQueryView.LiveSelections =>
        [.. SqlText.Model.Selections.Select(selection => new LiveSelection(selection.Anchor, selection.Active))];

    void ILiveQueryView.ApplyLive(IReadOnlyList<SharedEdit> edits) => SqlText.ApplyRemote(edits);

    void ILiveQueryView.SetLiveHistory(ISharedHistory? history) => SqlText.Model.SharedHistory = history;

    void ILiveQueryView.ShowLivePeople(IReadOnlyList<LivePerson> people)
    {
        SqlText.People =
        [
            .. people.Select(person => new EditorPerson(
                LiveName(person.Account),
                person.Color,
                [.. person.Selections.Select(selection => new Selection(selection.Anchor, selection.Head))])),
        ];
    }

    private void AnnounceLive()
    {
        if (Live is not { State: var state })
        {
            _livePeople?.Forget();
            return;
        }

        _livePeople ??= new LivePeopleAnnouncer(
            (phase, people) => SqlText.AnnounceQuietly(LiveText.Status(phase, people)),
            (joined, left) => SqlText.AnnounceQuietly(LiveText.ComeAndGone(joined, left)));
        _livePeople.Follow(state.Phase, state.People
            .DistinctBy(person => person.Account)
            .ToDictionary(person => person.Account, person => LiveName(person.Account)));
    }

    object? ILiveQueryView.OpenLooseTab(string text) => OpensLooseTab?.Invoke(text, LiveText.LooseTab(_model.Title));

    bool ILiveQueryView.WriteSession() => WritesSession?.Invoke() == true;

    void ILiveQueryView.CloseLooseTab(object tab) => ClosesLooseTab?.Invoke(tab);

    Task<bool> ILiveQueryView.ConfirmLiveRunAsync(LiveRunWarning warning) => KeyDialogs.ConfirmAsync(
        Owner,
        LiveText.RunTitle(warning),
        LiveText.RunMessage(warning),
        Strings.Get("ConfirmRunButton"),
        "LiveRunDialog");

    private LiveQueryEditing LiveEditing() => new(
        _workbench.TeamLibrary.GetCallsAsync,
        this,
        work => DispatcherQueue.TryEnqueueUi(() =>
        {
            if (!_closed)
            {
                work();
            }
        }));

    private void FollowLiveEditing()
    {
        if (_model.Live is not { } live)
        {
            return;
        }

        live.Changed += (_, _) =>
        {
            if (!_closed)
            {
                ShowLive();
                StateChanged?.Invoke(this, EventArgs.Empty);
            }
        };
        SqlText.Model.SelectionsChanged += (_, _) => Live?.EditorChanged();
        ShowLive();
    }

    private string LiveName(string account)
    {
        var vaults = _workbench.TeamVaults;
        var person = vaults.Teams
            .SelectMany(team => vaults.People(team.Id))
            .FirstOrDefault(each => each.Person.Account == account)?.Person;
        return VaultText.Name(person ?? new VaultPerson(account, null, null, false));
    }

    private bool ManagesVault =>
        _model.TeamQuery is { } query && _workbench.TeamLibrary.Team(query.TeamId)?.Role is TeamRole.Owner or TeamRole.Admin;

    private void ShowLive()
    {
        if (_model.Live is not { } live)
        {
            return;
        }

        var shows = CanEditTogether;
        if (!shows && HoldsFocus(LiveBar))
        {
            SqlText.Focus(FocusState.Programmatic);
        }

        LiveBar.Visibility = shows ? Visibility.Visible : Visibility.Collapsed;
        if (shows)
        {
            ShowLiveBar(live);
        }

        ShowLiveNotice(live.Notice);
        AnnounceLive();
    }

    private void ShowLiveBar(LiveQueryEditing live)
    {
        LiveRing.IsActive = live.IsJoining;
        LiveRing.Visibility = live.IsJoining ? Visibility.Visible : Visibility.Collapsed;
        LiveButton.Content = Strings.Get(live.Session is null ? "LiveJoin" : "LiveLeave");
        LiveButton.IsEnabled = !live.IsJoining;
        ToolTipService.SetToolTip(LiveButton, Strings.Get(live.Session is null ? "LiveJoinTip" : "LiveLeaveTip"));
        // Somebody with the query open on two devices is one person.
        IReadOnlyList<LivePerson> people = [.. (live.Session?.State.People ?? []).DistinctBy(person => person.Account)];
        var names = people.Select(person => LiveName(person.Account)).ToList();
        var status = live.Notice is LiveNotice.Stopped { HadJoined: false } ? string.Empty
            : live.Session is { } session ? LiveText.Status(session.State.Phase, names)
            : live.IsJoining ? Strings.Get("LiveJoining")
            : string.Empty;
        var listsPeople = people.Count > 0 && live.Session?.State.Phase is LivePhase.Together;
        LivePeopleButton.Visibility = listsPeople ? Visibility.Visible : Visibility.Collapsed;
        LiveStatus.Visibility = listsPeople ? Visibility.Collapsed : Visibility.Visible;
        LivePeopleButton.Content = status;
        LiveStatus.Text = status;
    }

    // The list is read as it opens, since a caret moves with each key.
    private void OnLivePeopleOpening(object sender, object e)
    {
        LivePeopleMenu.Items.Clear();
        foreach (var person in (Live?.State.People ?? []).DistinctBy(person => person.Account))
        {
            var item = new MenuFlyoutItem
            {
                Text = Strings.Format("LiveGoTo", LiveName(person.Account)),
                IsEnabled = person.Selections.Count > 0,
            };
            item.Click += (_, _) => GoToLive(person.Session);
            LivePeopleMenu.Items.Add(item);
        }
    }

    private void GoToLive(string session)
    {
        Live?.Sync();
        if (Live?.State.People.FirstOrDefault(person => person.Session == session)?.Selections is [var first, ..])
        {
            SqlText.GoTo(first.Head);
            SqlText.Focus(FocusState.Programmatic);
        }
    }

    private void ShowLiveNotice(LiveNotice? notice)
    {
        var shown = (notice, _model.OffersLiveAgain);
        if (shown == _shownLiveNotice)
        {
            return;
        }

        _shownLiveNotice = shown;
        var hadFocus = HoldsFocus(LiveNoticeBar);
        if (hadFocus)
        {
            // Its button goes with it.
            SqlText.Focus(FocusState.Programmatic);
        }

        LiveNoticeBar.IsOpen = false;
        if (notice is null)
        {
            LiveNoticeBar.Visibility = Visibility.Collapsed;
            return;
        }

        var (title, message) = LiveText.Notice(notice, _model.Title, ManagesVault, LiveName);
        LiveNoticeBar.Title = title;
        LiveNoticeBar.Message = message;
        LiveNoticeBar.Severity = LiveText.Severity(notice);
        LiveNoticeBar.IsClosable = notice.CanDismiss;
        var button = LiveAction(notice) is var (text, act) ? ActionButton(text, act) : null;
        LiveNoticeBar.ActionButton = button;
        LiveNoticeBar.Visibility = Visibility.Visible;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        LiveNoticeBar.IsOpen = true;
        if (hadFocus && button is not null)
        {
            // A Space meant for the last button would be typed into the query. The new one takes no focus before a layout.
            LiveNoticeBar.UpdateLayout();
            button.Focus(FocusState.Programmatic);
        }
    }

    private bool HoldsFocus(DependencyObject part)
    {
        var element = XamlRoot is { } root ? FocusManager.GetFocusedElement(root) as DependencyObject : null;
        while (element is not null && !ReferenceEquals(element, part))
        {
            element = VisualTreeHelper.GetParent(element);
        }

        return element is not null;
    }

    private static Button ActionButton(string text, Action act)
    {
        var button = new Button { Content = Strings.Get(text) };
        AutomationProperties.SetAutomationId(button, "LiveNoticeAction");
        button.Click += (_, _) => act();
        return button;
    }

    private (string Text, Action Act)? LiveAction(LiveNotice notice) => notice switch
    {
        LiveNotice.Ended when !_model.OffersLiveAgain => null,
        LiveNotice.Ended { Code: "sync.live.snapshot" } => ManagesVault ? ("LiveStartOver", StartOverTogether) : null,
        LiveNotice.Ended { HadJoined: true } => ("LiveJoinAgain", ToggleEditTogether),
        LiveNotice.Ended => ("AccountTryAgain", ToggleEditTogether),
        LiveNotice.Stopped stopped => (stopped.HadJoined ? "LiveJoinAgain" : "AccountTryAgain", () => Live?.JoinAgain()),
        LiveNotice.Conflict => ("LiveCompare", SettleLiveConflict),
        LiveNotice.OlderKey => ("LiveKeepText", () => _model.Live?.Acknowledge(notice)),
        LiveNotice.SendingStopped => ("AccountTryAgain", () => Live?.ResumeSending()),
        _ => null,
    };

    private void OnLiveNoticeClosed(InfoBar sender, InfoBarClosedEventArgs args)
    {
        if (args.Reason == InfoBarCloseReason.CloseButton && _shownLiveNotice.Notice is { } notice)
        {
            _model.Live?.Acknowledge(notice);
        }
    }

    private void OnLiveButton(object sender, RoutedEventArgs e) => ToggleEditTogether();

    private async void StartOverTogether()
    {
        if (await KeyDialogs.ConfirmAsync(
                Owner,
                Strings.Format("LiveStartOverTitle", _model.Title),
                Strings.Get("LiveStartOverMessage"),
                Strings.Get("LiveStartOverButton"),
                "LiveStartOverDialog").ConfigureAwait(true) && !_closed)
        {
            await _model.StartOverTogetherAsync().ConfigureAwait(true);
        }
    }

    // Again when somebody saved another text while the person read this one.
    private async void SettleLiveConflict()
    {
        while (Live is { ConflictingText: { } saved } session)
        {
            var choice = await AskAboutSavedAsync(saved).ConfigureAwait(true);
            if (choice == ContentDialogResult.None
                || session.SettleConflict(saved, takeSaved: choice == ContentDialogResult.Secondary))
            {
                return;
            }
        }
    }

    private async Task<ContentDialogResult> AskAboutSavedAsync(string saved)
    {
        var dialog = KeyDialogs.Dialog(Owner, "LiveConflictDialog");
        dialog.Title = Strings.Format("LiveConflictChoice", _model.Title);
        var body = new StackPanel { Spacing = 12 };
        body.Children.Add(KeyDialogs.Paragraph(Strings.Get("LiveConflictExplained")));
        var text = new TextBox
        {
            // Before Text, which a box that takes no line break cuts at the first one.
            AcceptsReturn = true,
            Text = saved,
            Header = Strings.Get("LiveConflictSaved"),
            IsReadOnly = true,
            TextWrapping = TextWrapping.Wrap,
            MaxHeight = 280,
            FontFamily = new FontFamily("Cascadia Mono, Consolas"),
        };
        AutomationProperties.SetAutomationId(text, "LiveConflictSaved");
        body.Children.Add(text);
        dialog.Content = body;
        dialog.PrimaryButtonText = Strings.Get("LiveConflictKeep");
        dialog.SecondaryButtonText = Strings.Get("LiveConflictTake");
        dialog.CloseButtonText = Strings.Get("TeamDecideLater");
        // Each of the other two drops a text, so neither takes Return.
        dialog.DefaultButton = ContentDialogButton.Close;
        return await WindowDialogs.ShowAsync(dialog, Owner).ConfigureAwait(true);
    }
}
