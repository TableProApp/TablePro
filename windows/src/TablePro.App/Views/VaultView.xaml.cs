using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Settings > Sync > Team keys > a vault (docs/decisions/0066-a-page-for-each-vault.md): its people, its key on this
// computer, its name and the way out, as the macOS app's VaultPage shows them.
public sealed partial class VaultView : UserControl
{
    private readonly Workbench _workbench;
    private readonly IShell _shell;
    private readonly TeamKeyCards _cards;
    // The page's buttons by what they do, so the keyboard finds its place again on a page drawn anew.
    private readonly Dictionary<string, Control> _places = new(StringComparer.Ordinal);
    private VaultPageModel? _model;
    private ItemHistoryAccess.Available? _history;
    private string? _session;

    internal VaultView(Workbench workbench, IShell shell)
    {
        _workbench = workbench;
        _shell = shell;
        _cards = new TeamKeyCards(this, workbench, KeyButton);
        InitializeComponent();
        Loaded += (_, _) =>
        {
            Unfollow();
            _workbench.SyncChanged += OnSyncChanged;
            _workbench.SyncKeysChanged += OnSyncChanged;
            _workbench.AccountChanged += OnSyncChanged;
            _workbench.TeamVaults.Changed += OnVaultsChanged;
            _workbench.TeamLibraryChanged += OnLibraryChanged;
            BackButton.Focus(FocusState.Programmatic);
        };
        Unloaded += (_, _) => Unfollow();
    }

    internal void Open(VaultTeam team, string vault)
    {
        _session = _workbench.SignInSession;
        if (_model is { } old)
        {
            old.Changed -= OnModelChanged;
        }

        var session = _session;
        _model = new VaultPageModel(
            team,
            vault,
            _workbench.TeamVaults,
            () => _workbench.SignInSession == session
                ? _workbench.Sync.GetTeamCallsAsync()
                : Task.FromException<ITeamCalls>(new TableProException(KeyErrors.Changed)),
            _workbench.StepUp,
            () => _workbench.TeamLibrary.Unsent.Count(edit => edit.TeamId == vault));
        _model.Changed += OnModelChanged;
        Scroller.ChangeView(null, 0, null, disableAnimation: true);
        Render();
        _ = _model.LoadAsync();
    }

    private void Unfollow()
    {
        _workbench.SyncChanged -= OnSyncChanged;
        _workbench.SyncKeysChanged -= OnSyncChanged;
        _workbench.AccountChanged -= OnSyncChanged;
        _workbench.TeamVaults.Changed -= OnVaultsChanged;
        _workbench.TeamLibraryChanged -= OnLibraryChanged;
    }

    private void OnSyncChanged(object? sender, EventArgs e)
    {
        if (_workbench.SignInSession != _session)
        {
            _shell.ShowTeamKeys();
            return;
        }

        _ = _model?.FollowChangeAsync();
    }

    // A plan that ended or came back changes what this page offers.
    private void OnVaultsChanged(object? sender, EventArgs e) => Render();

    // Of the library, the page draws only what the vault's history allows.
    private void OnLibraryChanged(object? sender, EventArgs e)
    {
        if (_model is { } model && _workbench.TeamLibrary.HistoryOf(model.VaultId) != _history)
        {
            Render();
        }
    }

    private void OnModelChanged(object? sender, EventArgs e)
    {
        if (_model is { IsGone: true } && IsLoaded)
        {
            _shell.ShowTeamKeys();
            return;
        }

        Render();
    }

    private void OnBack(object sender, RoutedEventArgs e) => _shell.ShowTeamKeys();

    private string? FocusedPlace() => XamlRoot is { } root && FocusManager.GetFocusedElement(root) is FrameworkElement element
        ? element.Tag as string
        : null;

    private void FocusPlace(string? place)
    {
        if (place is null || _model is { InFlow: true })
        {
            return;
        }

        if (_places.TryGetValue(place, out var control))
        {
            control.Loaded += (_, _) => control.Focus(FocusState.Programmatic);
        }
        else
        {
            // What had it is gone, such as the row of someone just removed.
            BackButton.Focus(FocusState.Programmatic);
        }
    }

    // Drawn again whole, and the control that had the keyboard gets it back.
    private void Render()
    {
        if (_model is not { } model)
        {
            return;
        }

        var focused = FocusedPlace();
        _places.Clear();
        var team = TeamText.Team(model.Team.Name);
        VaultName.Text = model.Title;
        VaultTeamName.Text = model.Vault is null ? string.Empty : Strings.Format("VaultOfTeam", team);
        Host.Children.Clear();
        AddFailures(model);
        if (model.Vault is not { } vault)
        {
            if (!model.HasLoaded)
            {
                Host.Children.Add(KeyDialogs.Working(Strings.Get("VaultLoading")));
            }
            else if (model.LoadFailure is null)
            {
                Host.Children.Add(TeamKeyCards.Card("VaultGone", Strings.Get("VaultGone"), null, null));
            }

            return;
        }

        AddNotes(model, team);
        AddPeople(model, vault, team);
        AddKeyDetails(model);
        AddSettings(model, vault);
        FocusPlace(focused);
    }

    private void AddFailures(VaultPageModel model)
    {
        if (model.Failure is { } failure)
        {
            Host.Children.Add(Bar(
                "VaultFailure",
                InfoBarSeverity.Error,
                VaultText.FailureTitle(failure, model.Title),
                VaultText.Failure(failure.Error, failure.Person, failure.Work == VaultWork.Renaming)));
        }

        if (model.Keys?.Failure is { } keys)
        {
            Host.Children.Add(Bar(
                "VaultKeysFailure",
                InfoBarSeverity.Error,
                Strings.Format("TeamKeysFailedTitle", model.Title),
                TeamText.KeysFailure(keys)));
        }

        if (model.ShownLoadFailure is { } load)
        {
            var bar = Bar("VaultLoadFailure", InfoBarSeverity.Warning, string.Empty, VaultText.Failure(load));
            bar.ActionButton = ActionButton("VaultTryAgain", "AccountTryAgain", model.LoadAsync);
            Host.Children.Add(bar);
        }
    }

    private void AddNotes(VaultPageModel model, string team)
    {
        if (model.Note is { } note)
        {
            var bar = Bar(
                "VaultKeyNote",
                note.Tone switch
                {
                    VaultNoteTone.Info => InfoBarSeverity.Informational,
                    VaultNoteTone.Warning => InfoBarSeverity.Warning,
                    _ => InfoBarSeverity.Error,
                },
                string.Empty,
                VaultText.Say(note.Lines));
            if (note.Act is { } act)
            {
                bar.ActionButton = ActionButton("VaultKeyAction", VaultText.ActKey(act), () => ActAsync(model, act));
            }

            Host.Children.Add(bar);
        }

        var (id, text) = model switch
        {
            { Role: null } => ("VaultNotInIt", Strings.Format("VaultNotInItNote", team)),
            { HasSeat: false } => ("VaultNoSeat", Strings.Format("VaultNoSeatNote", team)),
            { Manages: true, IsPaused: true } => ("VaultPaused", Strings.Get("VaultPausedNote")),
            _ => (string.Empty, string.Empty),
        };
        if (text.Length > 0)
        {
            Host.Children.Add(Bar(id, InfoBarSeverity.Informational, string.Empty, text));
        }

        if (model.Keys is { } keys)
        {
            foreach (var notice in keys.Notices)
            {
                Host.Children.Add(_cards.Notice(keys, notice, notice.Account is { } account && model.MustCompare(account)));
            }
        }
    }

    private async Task ActAsync(VaultPageModel model, VaultKeyAct act)
    {
        if (model.Keys is not { } keys)
        {
            return;
        }

        switch (act)
        {
            case VaultKeyAct.CreateKey:
                await model.CreateKeyAsync().ConfigureAwait(true);
                break;
            case VaultKeyAct.CreateTeamKeys:
                await keys.CreateKeysAsync().ConfigureAwait(true);
                await model.LoadAsync().ConfigureAwait(true);
                break;
            case VaultKeyAct.CompareWords compare:
                await model.CompareAsync(compare, comparison => CompareAsync(model, keys, comparison)).ConfigureAwait(true);
                break;
            case VaultKeyAct.ShowMyWords:
                await TeamDialogs.OwnWordsAsync(this, _workbench).ConfigureAwait(true);
                break;
            case VaultKeyAct.CheckAgain:
                await keys.CheckAgainAsync().ConfigureAwait(true);
                break;
            case VaultKeyAct.CompareRestart:
                await TeamDialogs.HeldRestartAsync(this, _workbench, keys).ConfigureAwait(true);
                break;
            case VaultKeyAct.ChangeWithoutThem without:
                await ChangeWithoutAsync(keys, without.Members).ConfigureAwait(true);
                break;
            default:
                break;
        }
    }

    private Task<bool> CompareAsync(VaultPageModel model, TeamKeysModel keys, VaultComparison comparison)
    {
        var (member, newKeys, left) = comparison;
        var gone = VaultText.Say(left);
        return newKeys
            ? TeamDialogs.KeyChangeAsync(
                this,
                _workbench,
                keys,
                member,
                gone is not null || model.MustCompare(member.Account),
                gone)
            : TeamDialogs.ConfirmMemberAsync(this, _workbench, keys, member, gone);
    }

    private async Task ChangeWithoutAsync(TeamKeysModel keys, IReadOnlyList<MemberKeys> members)
    {
        if (await KeyDialogs.ConfirmAsync(
                this,
                Strings.Format("VaultChangeWithoutTitle", Strings.ListAnd([.. members.Select(TeamText.MemberName)])),
                Strings.Get("VaultChangeWithoutMessage"),
                Strings.Get("VaultChangeKeyButton"),
                "VaultChangeWithoutDialog").ConfigureAwait(true))
        {
            await keys.RotateAsync([.. members.Select(member => member.Account)]).ConfigureAwait(true);
        }
    }

    private void AddPeople(VaultPageModel model, TeamVault vault, string team)
    {
        Host.Children.Add(TeamKeysView.Heading(Strings.Get("VaultPeopleHeading")));
        foreach (var member in vault.People)
        {
            var keys = model.Keys?.Snapshot?.Members.FirstOrDefault(each => each.Account == member.Person.Account);
            var controls = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
            if (model.Keys is { } teamKeys && keys is not null
                && _cards.MemberButton(teamKeys, keys, model.MustCompare(keys.Account)) is { } compare)
            {
                Place(compare, "key " + keys.Account);
                controls.Children.Add(compare);
            }

            AddPermission(controls, model, member);
            Host.Children.Add(TeamKeyCards.Card(
                "VaultPerson",
                VaultText.Title(member.Person),
                VaultText.Say(model.Status(member, team)),
                controls));
        }

        Host.Children.Add(TeamKeyCards.Card(
            "VaultAddPeople",
            Strings.Get(model.TakesChanges ? "VaultAddCard" : "VaultPermissionsCard"),
            VaultText.PeopleNote(vault),
            model.TakesChanges
                ? ActionButton("VaultAdd", "VaultAddButton", () => VaultDialogs.AddPeopleAsync(this, _workbench, model))
                : null));
    }

    private void AddPermission(StackPanel controls, VaultPageModel model, VaultMember member)
    {
        var name = VaultText.Name(member.Person);
        var place = "person " + member.Person.Account;
        if (model.WorkAccount == member.Person.Account)
        {
            controls.Children.Add(new ProgressRing { Width = 20, Height = 20, IsActive = true });
            return;
        }

        if (!model.CanChangeRole(member))
        {
            controls.Children.Add(new TextBlock
            {
                Text = VaultText.Permission(member),
                VerticalAlignment = VerticalAlignment.Center,
            });
            if (model.CanRemove(member))
            {
                var remove = ActionButton("VaultRemovePerson", "VaultRemoveButton", () => RemoveAsync(model, member));
                Place(remove, place);
                AutomationProperties.SetName(remove, Strings.Format("VaultRemoveName", name));
                controls.Children.Add(remove);
            }

            return;
        }

        var menu = new MenuFlyout();
        foreach (var role in VaultDraft.Roles)
        {
            var item = new RadioMenuFlyoutItem
            {
                Text = VaultText.Role(role),
                GroupName = "VaultPermission",
                IsChecked = role == member.Role,
                Tag = place,
            };
            item.Click += async (_, _) => await RunAsync(() => model.SetRoleAsync(member, role)).ConfigureAwait(true);
            menu.Items.Add(item);
        }

        menu.Items.Add(new MenuFlyoutSeparator());
        var takeOut = new MenuFlyoutItem { Text = Strings.Get("VaultRemoveFromVault"), Tag = place };
        takeOut.Click += async (_, _) => await RunAsync(() => RemoveAsync(model, member)).ConfigureAwait(true);
        menu.Items.Add(takeOut);
        var button = new DropDownButton
        {
            Content = VaultText.Role(member.Role),
            Flyout = menu,
            IsEnabled = !model.InFlow,
        };
        Place(button, place);
        AutomationProperties.SetAutomationId(button, "VaultPermission");
        AutomationProperties.SetName(button, Strings.Format("VaultPermissionFor", name, VaultText.Role(member.Role)));
        controls.Children.Add(button);
    }

    private void AddKeyDetails(VaultPageModel model)
    {
        if (model.Keys is not { } keys)
        {
            return;
        }

        foreach (var card in _cards.ToRotate(keys))
        {
            Host.Children.Add(card);
        }

        if (model.Manages && keys.Snapshot is { } snapshot)
        {
            foreach (var device in snapshot.Stopped)
            {
                Host.Children.Add(_cards.Stopped(keys, device));
            }
        }
    }

    private void AddSettings(VaultPageModel model, TeamVault vault)
    {
        List<SettingsCard> cards = [];
        if (model.TakesChanges)
        {
            cards.Add(TeamKeyCards.Card(
                "VaultRename",
                Strings.Get("VaultRenameCard"),
                vault.Name,
                ActionButton("VaultRenameButton", "VaultRenameButton", () => VaultDialogs.RenameAsync(this, _workbench, model))));
        }

        _history = _workbench.TeamLibrary.HistoryOf(vault.Id);
        if (ItemHistoryDialogs.Card(_workbench, _shell, this, vault.Id, ActionButton) is { } history)
        {
            cards.Add(history);
        }

        if (model.CanLeave)
        {
            cards.Add(TeamKeyCards.Card(
                "VaultLeave",
                Strings.Get("VaultLeaveCard"),
                null,
                ActionButton("VaultLeaveButton", "VaultLeaveButton", () => LeaveAsync(model))));
        }

        if (vault.CanDelete)
        {
            cards.Add(TeamKeyCards.Card(
                "VaultDelete",
                Strings.Get("VaultDeleteCard"),
                null,
                ActionButton("VaultDeleteButton", "VaultDeleteButton", () => VaultDialogs.DeleteAsync(this, _workbench, model))));
        }

        if (cards.Count == 0)
        {
            return;
        }

        Host.Children.Add(TeamKeysView.Heading(Strings.Get("VaultSettingsHeading")));
        foreach (var card in cards)
        {
            Host.Children.Add(card);
        }
    }

    private async Task RemoveAsync(VaultPageModel model, VaultMember member)
    {
        while (await model.AskToRemoveAsync(member).ConfigureAwait(true) is { } removal
            && await KeyDialogs.ConfirmAsync(
                this,
                Strings.Format("VaultRemoveTitle", VaultText.Name(member.Person), model.Title),
                VaultText.Removal(removal),
                Strings.Get("VaultRemoveConfirm"),
                "VaultRemoveDialog").ConfigureAwait(true)
            && await model.RemoveAsync(removal).ConfigureAwait(true))
        {
            // The danger came up after the question, so it is asked again with the warning.
        }
    }

    private async Task LeaveAsync(VaultPageModel model)
    {
        while (await model.AskToLeaveAsync().ConfigureAwait(true) is { } leaving
            && await KeyDialogs.ConfirmAsync(
                this,
                Strings.Format("VaultLeaveTitle", model.Title),
                VaultText.Leaving(leaving),
                Strings.Get("VaultLeaveConfirm"),
                "VaultLeaveDialog").ConfigureAwait(true)
            && await model.LeaveAsync(leaving).ConfigureAwait(true))
        {
            // As RemoveAsync.
        }
    }

    private Button ActionButton(string automationId, string text, Func<Task> run)
    {
        var button = new Button { Content = Strings.Get(text), IsEnabled = _model is not { InFlow: true } };
        Place(button, automationId);
        AutomationProperties.SetAutomationId(button, automationId);
        button.Click += async (_, _) => await RunAsync(run).ConfigureAwait(true);
        return button;
    }

    // What someone's key change comes to shows in the vault's own key too.
    private Button KeyButton(string automationId, string text, Func<Task> run) =>
        ActionButton(automationId, text, async () =>
        {
            await run().ConfigureAwait(true);
            if (_model is { } model)
            {
                await model.LoadAsync().ConfigureAwait(true);
            }
        });

    private void Place(Control control, string place)
    {
        control.Tag = place;
        _places[place] = control;
    }

    private async Task RunAsync(Func<Task> run)
    {
        if (_model is not { InFlow: false } model)
        {
            return;
        }

        var focused = FocusedPlace();
        try
        {
            await model.RunFlowAsync(run).ConfigureAwait(true);
        }
        finally
        {
            Render();
            FocusPlace(focused);
        }

        if (model is { Failure: not null } or { Keys.Failure: not null })
        {
            Scroller.ChangeView(null, 0, null);
        }
    }

    private static InfoBar Bar(string automationId, InfoBarSeverity severity, string title, string message)
    {
        var bar = new InfoBar { Title = title, Message = message, Severity = severity, IsClosable = false, IsOpen = true };
        AutomationProperties.SetAutomationId(bar, automationId);
        return bar;
    }
}
