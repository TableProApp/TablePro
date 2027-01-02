using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Each team's vaults, which lead to a page of their own, and the unsent changes of a vault this account lost. Nothing of
// it shows while a team has one vault and can't make another.
public sealed partial class TeamKeysView
{
    private (string Title, string Message)? _keptFailure;

    // What the rows show, for Shown.
    private IEnumerable<string> VaultRows(VaultTeam team)
    {
        var vaults = _workbench.TeamVaults;
        var titles = vaults.Titles(team.Id);
        return vaults.Offers(team.Id)
            ?
            [
                .. vaults.List(team.Id)!.Vaults.Select(vault => $"{vault.Id}\t{titles[vault.Id]}\t{VaultText.Detail(vault)}"),
                $"{vaults.CanMake(team.Id)}\t{vaults.ReachedLimit(team.Id)}",
            ]
            : vaults.FailureOf(team.Id) is { } failure ? [team.Id + failure.Code] : [];
    }

    private void AddVaults()
    {
        var vaults = _workbench.TeamVaults;
        foreach (var team in vaults.Teams)
        {
            var name = TeamText.Team(team.Name);
            if (vaults.Offers(team.Id) && vaults.List(team.Id) is { } list)
            {
                TeamsHost.Children.Add(Heading(vaults.Teams.Count > 1 ? Strings.Format("VaultsOf", name) : Strings.Get("VaultsHeading")));
                var titles = vaults.Titles(team.Id);
                foreach (var vault in list.Vaults)
                {
                    TeamsHost.Children.Add(VaultCard(team, vault, titles[vault.Id] ?? vault.Name));
                }

                AddNewVault(team, list);
            }
            else if (vaults.FailureOf(team.Id) is { } failure)
            {
                TeamsHost.Children.Add(Card(
                    "VaultsFailed",
                    Strings.Format("VaultsFailed", name),
                    VaultText.Failure(failure),
                    ActionButton("VaultsTryAgain", "AccountTryAgain", () => ReadVaultsAsync(team.Id))));
            }
        }

        if (vaults.Offered.Count > 0 && _models.Count > 0)
        {
            TeamsHost.Children.Add(Heading(Strings.Get("TeamKeysHeading")));
        }
    }

    private void AddNewVault(VaultTeam team, TeamVaultList list)
    {
        var vaults = _workbench.TeamVaults;
        if (vaults.CanMake(team.Id))
        {
            TeamsHost.Children.Add(Card(
                "NewVaultCard",
                Strings.Get("NewVaultCard"),
                Strings.Get("NewVaultMessage"),
                ActionButton("NewVault", "NewVaultButton", () => NewVaultDialog.ShowAsync(this, _workbench, _shell, team))));
        }
        else if (vaults.ReachedLimit(team.Id) is { } limit)
        {
            TeamsHost.Children.Add(VaultDialogs.Note(Strings.Format("VaultLimitNote", TeamText.Team(team.Name), limit)));
        }
        else if (list.CanMake && vaults.IsPaused(team.Id))
        {
            TeamsHost.Children.Add(VaultDialogs.Note(Strings.Get("VaultListPausedNote")));
        }
    }

    private ClickableSettingsCard VaultCard(VaultTeam team, TeamVault vault, string title)
    {
        var card = new ClickableSettingsCard { Header = title, Description = VaultText.Detail(vault) };
        card.Invoked += (_, _) => _shell.ShowVault(team, vault.Id);
        AutomationProperties.SetAutomationId(card, "VaultCard");
        AutomationProperties.SetName(card, Strings.List([title, VaultText.Detail(vault)]));
        return card;
    }

    internal static TextBlock Heading(string text)
    {
        var heading = KeyDialogs.Heading(text);
        heading.Margin = new Thickness(1, 24, 0, 4);
        AutomationProperties.SetHeadingLevel(heading, AutomationHeadingLevel.Level2);
        return heading;
    }

    // Edits to a vault or a team this account lost. The core keeps them until they are discarded (core ADR 0051).
    private void AddKept()
    {
        var library = _workbench.TeamLibrary;
        if (_keptFailure is { } failure)
        {
            TeamsHost.Children.Add(EncryptionBar(InfoBarSeverity.Error, failure.Title, failure.Message));
        }

        foreach (var kept in library.Kept)
        {
            var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
            if (library.IsCopied(kept))
            {
                actions.Children.Add(new TextBlock
                {
                    Text = Strings.Get("VaultKeptCopied"),
                    VerticalAlignment = VerticalAlignment.Center,
                });
            }
            else if (kept.Copyable.Count > 0)
            {
                actions.Children.Add(ActionButton("VaultKeptCopy", "VaultKeptCopy", () => CopyKeptAsync(kept)));
            }

            actions.Children.Add(ActionButton("VaultKeptDiscard", "TeamDiscardEllipsis", () => DiscardKeptAsync(kept)));
            var expander = new CommunityToolkit.WinUI.Controls.SettingsExpander
            {
                Header = kept.Name is { } name ? Strings.Format("VaultKeptTitle", name) : Strings.Get("VaultKeptTitleUnnamed"),
                Description = Strings.Sentences(
                    Strings.Get("VaultKeptMessage"),
                    kept.Edits.Any(edit => edit.Item.Kind == TeamItemKind.Connection) ? Strings.Get("VaultKeptConnections") : null),
                Content = actions,
                IsExpanded = true,
            };
            AutomationProperties.SetAutomationId(expander, "VaultKept");
            foreach (var edit in kept.Edits)
            {
                var kind = Strings.Get("VaultKeptKind_" + edit.Item.Kind);
                expander.Items.Add(Card(
                    "VaultKeptItem",
                    string.IsNullOrEmpty(edit.Name) ? Strings.Get("VaultKeptUnnamed") : edit.Name,
                    edit.Deletion ? Strings.Format("VaultKeptDeleted", kind) : kind,
                    null));
            }

            TeamsHost.Children.Add(expander);
        }
    }

    // Text typed together that never reached the others and can't go out from here any more (core ADR 0164).
    private void AddKeptLiveTexts()
    {
        foreach (var kept in _workbench.TeamLibrary.KeptLiveTexts)
        {
            var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
            if (kept.Text is not null)
            {
                actions.Children.Add(ActionButton("LiveKeptMove", "LiveKeptMove", () => MoveLiveTextAsync(kept)));
            }

            actions.Children.Add(ActionButton("LiveKeptDiscard", "TeamDiscardEllipsis", () => DiscardLiveTextAsync(kept)));
            TeamsHost.Children.Add(Card(
                "LiveKept",
                LiveText.Title(kept),
                Strings.Sentences(kept.Blocked is { } blocked ? LiveText.Blocked(blocked) : null, Strings.Get("LiveKeptMessage")),
                actions));
        }
    }

    // It leaves the core only once My Queries has it.
    private async Task MoveLiveTextAsync(UnsentLiveText kept)
    {
        if (kept.Text is not { } text || await _workbench.GetSavedQueriesAsync().ConfigureAwait(true) is not { } store)
        {
            _keptFailure = (Strings.Get("LiveKeptMoveFailed"), Strings.Get("LiveKeptStillHere"));
            return;
        }

        try
        {
            await store.AddAsync(LiveText.Title(kept), text).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            ShowKept("LiveKeptMoveFailed", exception.Error);
            return;
        }

        ShowKept("LiveKeptDiscardFailed", await _workbench.TeamLibrary.DiscardLiveTextAsync(kept).ConfigureAwait(true));
    }

    private async Task DiscardLiveTextAsync(UnsentLiveText kept)
    {
        if (await KeyDialogs.ConfirmAsync(
                this,
                Strings.Get("LiveKeptDiscardTitle"),
                Strings.Get("LiveKeptDiscardMessage"),
                Strings.Get("TeamDiscardButton"),
                "LiveKeptDiscardDialog").ConfigureAwait(true))
        {
            ShowKept("LiveKeptDiscardFailed", await _workbench.TeamLibrary.DiscardLiveTextAsync(kept).ConfigureAwait(true));
        }
    }

    private async Task CopyKeptAsync(KeptTeamEdits kept) =>
        ShowKept("VaultKeptCopyFailed", await _workbench.TeamLibrary.CopyKeptAsync(kept).ConfigureAwait(true));

    private async Task DiscardKeptAsync(KeptTeamEdits kept)
    {
        var library = _workbench.TeamLibrary;
        if (library.Owner is not { } owner)
        {
            return;
        }

        var message = !library.IsCopied(kept) ? "VaultKeptDiscardAll"
            : kept.Copyable.Count == kept.Edits.Count ? "VaultKeptDiscardCopied"
            : "VaultKeptDiscardRest";
        if (await KeyDialogs.ConfirmAsync(
                this,
                Strings.Plural("VaultKeptDiscardTitle", kept.Edits.Count, kept.Edits.Count),
                Strings.Get(message),
                Strings.Get("TeamDiscardButton"),
                "VaultKeptDiscardDialog").ConfigureAwait(true))
        {
            ShowKept("VaultKeptDiscardFailed", await library.DiscardKeptAsync(kept, owner).ConfigureAwait(true));
        }
    }

    private void ShowKept(string title, CoreError? failure) =>
        _keptFailure = failure is null ? null : (Strings.Get(title), Strings.Error(failure));
}
