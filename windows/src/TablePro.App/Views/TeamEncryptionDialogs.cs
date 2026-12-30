using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Views;

// The dialogs of a team's encryption (core ADR 0152), each closing once another sign-in holds the account.
internal static class TeamEncryptionDialogs
{
    private static readonly FontFamily Monospace = new("Cascadia Mono, Consolas, Courier New");

    // A publish to an empty team that isn't encrypted asks its owner to turn encryption on, then goes out.
    public static async Task<TeamPublishOutcome> PublishAsync(
        FrameworkElement owner,
        Workbench workbench,
        TeamDestination destination,
        Func<Task<TeamPublishOutcome>> publish)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(destination);
        ArgumentNullException.ThrowIfNull(publish);
        var outcome = await publish().ConfigureAwait(true);
        return outcome is TeamPublishOutcome.NeedsEncryption { CanTurnOn: true }
            && workbench.TeamLibrary.Team(destination.TeamId) is { } team
            && await TurnOnAsync(owner, workbench, team, beforePublish: true).ConfigureAwait(true)
            ? await publish().ConfigureAwait(true)
            : outcome;
    }

    // True once the start was taken; the rest runs in the core, and the Team keys page shows how far it got.
    public static async Task<bool> TurnOnAsync(
        FrameworkElement owner,
        Workbench workbench,
        TeamView team,
        bool beforePublish = false)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(team);
        var dialog = KeyDialogs.Dialog(owner, "TeamTurnOnDialog");
        dialog.CloseButtonText = Strings.Get("Cancel");
        using var guard = new KeyDialogs.SessionGuard(workbench, dialog);
        var flow = new TeamTurnOnFlow(team, guard.TeamAsync, workbench.StepUp);
        dialog.Title = Strings.Format(flow.IsAgain ? "TeamTurnOnAgainTitle" : "TeamTurnOnTitle", TeamText.Team(team.Name));

        void Render()
        {
            var body = new StackPanel { Spacing = 12, MaxWidth = 520 };
            AddTurnOn(body, flow, beforePublish);
            if (flow.Failure is { } failure)
            {
                KeyDialogs.AddFailure(body, TeamText.Failure(failure));
                if (failure.Code == TeamProblems.SeatRequired)
                {
                    body.Children.Add(ManageTeam(workbench, team));
                }
            }

            if (flow.IsWorking)
            {
                body.Children.Add(KeyDialogs.Working(Strings.Get(
                    flow.Step == TeamTurnOnStep.Checking ? "TeamTurnOnChecking" : "TeamTurnOnWorking")));
            }

            dialog.Content = Scrolls(body, 520);
            ShowTurnOnButtons(dialog, flow);
        }

        flow.Changed += (_, _) => Render();
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            var deferral = args.GetDeferral();
            try
            {
                await flow.TurnOnAsync().ConfigureAwait(true);
                args.Cancel = flow.Step != TeamTurnOnStep.Started;
            }
            finally
            {
                deferral.Complete();
            }
        };
        dialog.SecondaryButtonClick += async (_, args) =>
        {
            args.Cancel = true;
            await (flow.NeedsFirstKey ? flow.CreateKeysAsync() : flow.CheckAsync()).ConfigureAwait(true);
        };
        Render();
        var shown = WindowDialogs.ShowAsync(dialog, owner);
        await flow.CheckAsync().ConfigureAwait(true);
        await shown.ConfigureAwait(true);
        if (flow.Step != TeamTurnOnStep.Started)
        {
            return false;
        }

        workbench.RefreshTeamLibrary();
        return true;
    }

    private static void ShowTurnOnButtons(ContentDialog dialog, TeamTurnOnFlow flow)
    {
        var started = flow.Step == TeamTurnOnStep.Started;
        dialog.PrimaryButtonText = flow.Step != TeamTurnOnStep.Review || flow.IsUnavailable
            ? string.Empty
            : Strings.Get(flow.HasPeopleAtRisk
                ? "TeamTurnOnAnyway"
                : flow.IsAgain ? "TeamTurnOnAgainButton" : "TeamTurnOnButton");
        dialog.IsPrimaryButtonEnabled = flow.CanTurnOn;
        // People losing the library is not what Enter should do.
        dialog.DefaultButton = flow.HasPeopleAtRisk || flow.IsAgain || !flow.CanTurnOn
            ? ContentDialogButton.Close
            : ContentDialogButton.Primary;
        dialog.SecondaryButtonText = flow switch
        {
            { NeedsFirstKey: true } => Strings.Get("TeamCreateKeys"),
            { Step: TeamTurnOnStep.Unread } or { Step: TeamTurnOnStep.Review, IsBlocked: true }
                or { Step: TeamTurnOnStep.Review, IsUnavailable: true } =>
                Strings.Get("TeamTurnOnCheckAgain"),
            _ => string.Empty,
        };
        dialog.IsSecondaryButtonEnabled = !flow.IsWorking;
        dialog.CloseButtonText = Strings.Get(started ? "TeamClose" : "Cancel");
    }

    private static void AddTurnOn(StackPanel body, TeamTurnOnFlow flow, bool beforePublish)
    {
        if (flow.Step == TeamTurnOnStep.Started)
        {
            body.Children.Add(KeyDialogs.Paragraph(Strings.Get("TeamTurnOnAlready")));
            return;
        }

        if (flow.IsUnavailable)
        {
            body.Children.Add(Bar(
                InfoBarSeverity.Warning,
                TeamText.Problem(flow.Readiness?.State == TeamEncryptionState.ServerTooOld
                    ? TeamProblems.ServerTooOld
                    : TeamProblems.EncryptionUnavailable),
                "TeamTurnOnUnavailable"));
            return;
        }

        if (beforePublish)
        {
            body.Children.Add(KeyDialogs.Paragraph(Strings.Get("TeamTurnOnBeforePublish")));
        }

        if (flow.IsAgain)
        {
            body.Children.Add(Bar(InfoBarSeverity.Warning, Strings.Get("TeamTurnOnAfterRestore"), "TeamTurnOnAfterRestore"));
        }

        body.Children.Add(KeyDialogs.Paragraph(Strings.Get("TeamTurnOnExplain")));
        if (flow.Readiness is not { } readiness || flow.Step != TeamTurnOnStep.Review)
        {
            return;
        }

        if (readiness.Unsealed > 0)
        {
            body.Children.Add(KeyDialogs.Paragraph(Strings.Sentences(
                Strings.Plural("TeamTurnOnItems", readiness.Unsealed, readiness.Unsealed),
                flow.HasPeopleAtRisk ? null : Strings.Get("TeamTurnOnKeepWorking"))));
        }

        if (flow.FoundMore)
        {
            body.Children.Add(Bar(InfoBarSeverity.Informational, Strings.Get("TeamTurnOnFoundMore"), "TeamTurnOnFoundMore"));
        }

        if (flow.IsBlocked)
        {
            var blockers = new StackPanel { Spacing = 8 };
            AutomationProperties.SetAutomationId(blockers, "TeamTurnOnBlockers");
            blockers.Children.Add(KeyDialogs.Heading(Strings.Get("TeamTurnOnFixFirst")));
            foreach (var blocker in readiness.Blockers)
            {
                blockers.Children.Add(KeyDialogs.Paragraph(TeamEncryptionText.Blocker(blocker, flow.NeedsFirstKey)));
            }

            body.Children.Add(blockers);
        }

        if (flow.HasPeopleAtRisk)
        {
            AddPeople(body, flow, readiness.People);
        }

        if (readiness.SoleHolder)
        {
            body.Children.Add(Bar(InfoBarSeverity.Informational, Strings.Get("TeamTurnOnSoleHolder"), "TeamTurnOnSoleHolder"));
        }
    }

    private static void AddPeople(StackPanel body, TeamTurnOnFlow flow, IReadOnlyList<TeamPersonAtRisk> people)
    {
        body.Children.Add(Bar(
            InfoBarSeverity.Warning,
            Strings.Plural("TeamTurnOnPeople", people.Count, people.Count),
            "TeamTurnOnPeopleWarning"));
        body.Children.Add(KeyDialogs.Paragraph(Strings.Get("TeamTurnOnPeopleEmail")));
        var list = new StackPanel { Spacing = 12 };
        AutomationProperties.SetAutomationId(list, "TeamTurnOnPeople");
        foreach (var person in people)
        {
            var row = new StackPanel { Spacing = 2 };
            row.Children.Add(KeyDialogs.Heading(TeamEncryptionText.Person(person, flow)));
            foreach (var reason in person.Reasons)
            {
                row.Children.Add(Caption(TeamEncryptionText.Reason(reason)));
            }

            foreach (var device in person.Devices)
            {
                row.Children.Add(Caption(TeamEncryptionText.Device(device)));
            }

            list.Children.Add(row);
        }

        body.Children.Add(list);
    }

    // The owner gives themselves a seat on the web, then turns it on here.
    private static Button ManageTeam(Workbench workbench, TeamView team)
    {
        var link = new Uri(workbench.Portal, "teams/" + Uri.EscapeDataString(team.TeamId));
        var manage = new Button { Content = Strings.Get("KeysManageTeam") };
        AutomationProperties.SetAutomationId(manage, "TeamTurnOnManageTeam");
        manage.Click += async (_, _) => await Launcher.LaunchUriAsync(link);
        return manage;
    }

    // The items the owner answers for, a page at a time until none is left or the person decides later. The rest of the
    // library keeps converting meanwhile, so an item can change while the dialog is open.
    public static async Task ReviewItemsAsync(FrameworkElement owner, Workbench workbench, TeamEncryptionModel model)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(model);
        var decisions = new TeamItemDecisions();
        decisions.Follow(model.Conversion?.Undecided ?? []);
        if (decisions.Shown.Count == 0)
        {
            return;
        }

        var dialog = KeyDialogs.Dialog(owner, "TeamDecisionsDialog");
        dialog.Title = Strings.Get("TeamDecisionTitle");
        dialog.CloseButtonText = Strings.Get("TeamDecideLater");
        dialog.DefaultButton = ContentDialogButton.Close;
        using var guard = new KeyDialogs.SessionGuard(workbench, dialog);
        var asked = false;
        var answering = false;
        List<Button> tries = [];

        void ShowButtons()
        {
            foreach (var again in tries)
            {
                again.IsEnabled = model.Work is null;
            }

            dialog.PrimaryButtonText = TeamEncryptionText.Apply(decisions);
            dialog.IsPrimaryButtonEnabled = decisions.CanApply && model.Work is null;
        }

        async Task TryAgainAsync()
        {
            asked = true;
            if (!await model.ResumeAsync().ConfigureAwait(true) && decisions.Shown.Count > 0)
            {
                Render();
            }
        }

        void Render()
        {
            tries.Clear();
            var body = new StackPanel { Spacing = 20, MaxWidth = 560 };
            body.Children.Add(KeyDialogs.Paragraph(Strings.Get("TeamDecisionMessage")));
            if (asked && model.Failure is { } failure)
            {
                KeyDialogs.AddFailure(body, TeamText.Failure(failure));
            }

            foreach (var item in decisions.Shown)
            {
                var row = DecisionRow(item, decisions, ShowButtons);
                body.Children.Add(row);
                if (TeamItemDecisions.CanTryAgain(item))
                {
                    var again = new Button { Content = Strings.Get("TeamEncryptionAction_TryAgain") };
                    AutomationProperties.SetName(
                        again,
                        Strings.Format("TeamDecisionTryAgainName", TeamEncryptionText.ItemName(item.Name)));
                    AutomationProperties.SetAutomationId(again, "TeamDecisionTryAgain");
                    again.Click += async (_, _) => await TryAgainAsync().ConfigureAwait(true);
                    tries.Add(again);
                    row.Children.Add(again);
                }
            }

            if (decisions.Later > 0)
            {
                body.Children.Add(Caption(Strings.Plural("TeamDecisionLater", decisions.Later, decisions.Later)));
            }

            dialog.Content = Scrolls(body, 520);
            ShowButtons();
        }

        void OnChanged(object? sender, EventArgs e)
        {
            var changed = decisions.Follow(model.Conversion?.Undecided ?? []);
            if (decisions.Shown.Count == 0)
            {
                // The click that answered the last one closes the dialog itself.
                if (answering)
                {
                    return;
                }

                dialog.Hide();
            }
            else if (changed)
            {
                Render();
            }
            else
            {
                ShowButtons();
            }
        }

        dialog.PrimaryButtonClick += async (_, args) =>
        {
            var deferral = args.GetDeferral();
            try
            {
                asked = true;
                answering = true;
                var applied = await model.DecideAsync(decisions.Decisions).ConfigureAwait(true);
                args.Cancel = !applied || decisions.Shown.Count > 0;
                if (args.Cancel)
                {
                    Render();
                }
            }
            finally
            {
                answering = false;
                deferral.Complete();
            }
        };
        model.Changed += OnChanged;
        try
        {
            Render();
            await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        }
        finally
        {
            model.Changed -= OnChanged;
        }
    }

    private static StackPanel DecisionRow(TeamUndecidedItem item, TeamItemDecisions decisions, Action chosen)
    {
        var name = TeamEncryptionText.ItemName(item.Name);
        var row = new StackPanel { Spacing = 4 };
        AutomationProperties.SetAutomationId(row, "TeamDecisionItem");
        row.Children.Add(KeyDialogs.Heading(name));
        row.Children.Add(Caption(TeamEncryptionText.ItemReason(item, decisions.Overtaken(item))));
        AddContents(row, item, name);
        var keep = new RadioButton { Content = Strings.Get("TeamDecisionKeep") };
        AutomationProperties.SetName(keep, Strings.Format("TeamDecisionKeepName", name));
        AutomationProperties.SetAutomationId(keep, "TeamDecisionKeep");
        var remove = new RadioButton
        {
            Content = new TextBlock
            {
                Text = Strings.Get("TeamDecisionRemove"),
                Style = ThemedStyles.CriticalText,
            },
        };
        AutomationProperties.SetName(remove, Strings.Format("TeamDecisionRemoveName", name));
        AutomationProperties.SetAutomationId(remove, "TeamDecisionRemove");
        var choice = new RadioButtons { MaxColumns = 2 };
        AutomationProperties.SetName(choice, Strings.Format("TeamDecisionChoiceName", name));
        if (TeamItemDecisions.CanKeep(item))
        {
            choice.Items.Add(keep);
        }

        choice.Items.Add(remove);
        choice.SelectedItem = decisions.ChoiceOf(item) switch
        {
            true => keep,
            false => remove,
            null => null,
        };
        choice.SelectionChanged += (_, _) =>
        {
            if (choice.SelectedItem is { } picked)
            {
                decisions.Choose(item, ReferenceEquals(picked, keep));
                chosen();
            }
        };
        row.Children.Add(choice);
        return row;
    }

    // Never cut short: the owner vouches for all of it to the whole team.
    private static void AddContents(StackPanel row, TeamUndecidedItem item, string name)
    {
        if (item.Connection is { } connection)
        {
            foreach (var fact in TeamShownFacts.Of(connection))
            {
                row.Children.Add(Fact(TeamEncryptionText.Fact(fact)));
            }
        }

        if (!string.IsNullOrWhiteSpace(item.Query))
        {
            var box = new TextBox
            {
                // Before Text, which a box that takes no line break cuts at the first one.
                AcceptsReturn = true,
                Text = item.Query,
                IsReadOnly = true,
                TextWrapping = TextWrapping.Wrap,
                MaxHeight = 160,
                FontFamily = Monospace,
            };
            ScrollViewer.SetVerticalScrollBarVisibility(box, ScrollBarVisibility.Auto);
            AutomationProperties.SetName(box, Strings.Format("TeamDecisionDetailName", name));
            AutomationProperties.SetAutomationId(box, "TeamDecisionDetail");
            row.Children.Add(box);
        }

        if (item.Others.Count == 0)
        {
            return;
        }

        var others = new StackPanel { Spacing = 4 };
        foreach (var member in item.Others)
        {
            others.Children.Add(Fact(TeamEncryptionText.Member(member)));
        }

        var header = Strings.Plural("TeamDecisionOthers", item.Others.Count, item.Others.Count);
        var expander = new Expander
        {
            Header = header,
            Content = others,
            HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
        };
        AutomationProperties.SetName(expander, Strings.Format("TeamDecisionOthersName", header, name));
        AutomationProperties.SetAutomationId(expander, "TeamDecisionOthers");
        row.Children.Add(expander);
    }

    // The scroll bar draws over the content, so the text ends before it.
    private static ScrollViewer Scrolls(StackPanel body, double maxHeight)
    {
        body.Padding = new Thickness(0, 0, 16, 0);
        return new ScrollViewer { Content = body, MaxHeight = maxHeight };
    }

    private static TextBlock Fact(string text) => new()
    {
        Text = text,
        TextWrapping = TextWrapping.Wrap,
        IsTextSelectionEnabled = true,
    };

    // After a restore: what this computer holds and the server lost, sent as the person's own changes.
    public static async Task SendAgainAsync(FrameworkElement owner, Workbench workbench, TeamEncryptionModel model)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(model);
        var picked = model.SendAgain.Select(each => each.Item).ToHashSet();
        var dialog = KeyDialogs.Dialog(owner, "TeamSendAgainDialog");
        dialog.Title = Strings.Get("TeamSendAgainTitle");
        dialog.PrimaryButtonText = Strings.Get("TeamSendAgainButton");
        dialog.CloseButtonText = Strings.Get("Cancel");
        var body = new StackPanel { Spacing = 8, MaxWidth = 480 };
        body.Children.Add(KeyDialogs.Paragraph(Strings.Get("TeamSendAgainMessage")));
        foreach (var item in model.SendAgain)
        {
            var reference = item.Item;
            var box = new CheckBox
            {
                Content = Strings.List(
                [
                    TeamEncryptionText.ItemName(item.Name),
                    Strings.Get("TeamItemKindName_" + reference.Kind),
                ]),
                IsChecked = true,
            };
            AutomationProperties.SetAutomationId(box, "TeamSendAgainItem");
            box.Checked += (_, _) =>
            {
                picked.Add(reference);
                dialog.IsPrimaryButtonEnabled = true;
            };
            box.Unchecked += (_, _) =>
            {
                picked.Remove(reference);
                dialog.IsPrimaryButtonEnabled = picked.Count > 0;
            };
            body.Children.Add(box);
        }

        dialog.Content = Scrolls(body, 480);
        using (new KeyDialogs.SessionGuard(workbench, dialog))
        {
            if (await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) != ContentDialogResult.Primary)
            {
                return;
            }
        }

        await model.SendAgainAsync([.. picked]).ConfigureAwait(true);
    }

    public static async Task RemoveUnreadableAsync(FrameworkElement owner, Workbench workbench, TeamEncryptionModel model)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(model);
        if (await KeyDialogs.ConfirmAsync(
                owner,
                Strings.Get("TeamUnreadableTitle"),
                Strings.Plural("TeamUnreadableMessage", model.Unreadable, model.Unreadable),
                Strings.Get("TeamUnreadableRemove"),
                "TeamUnreadableDialog").ConfigureAwait(true)
            && await model.RemoveUnreadableAsync().ConfigureAwait(true))
        {
            workbench.RefreshTeamLibrary();
        }
    }

    // What starting the key over does to an encrypted library, shown before the owner confirms.
    public static void AddRestartPreview(StackPanel body, TeamRestartPreview preview)
    {
        ArgumentNullException.ThrowIfNull(body);
        ArgumentNullException.ThrowIfNull(preview);
        if (preview.LocalItems == 0)
        {
            body.Children.Add(Bar(InfoBarSeverity.Error, Strings.Get("TeamRestartLosesLibrary"), "TeamRestartLosesLibrary"));
        }
        else
        {
            body.Children.Add(KeyDialogs.Paragraph(
                Strings.Plural("TeamRestartLocal", preview.LocalItems, preview.LocalItems)));
        }

        if (preview.NewerOnServer > 0)
        {
            body.Children.Add(Bar(
                InfoBarSeverity.Warning,
                Strings.Plural("TeamRestartNewer", preview.NewerOnServer, preview.NewerOnServer),
                "TeamRestartNewer"));
        }

        if (preview.OnlyOnServer > 0)
        {
            body.Children.Add(Bar(
                InfoBarSeverity.Warning,
                Strings.Plural("TeamRestartUnreadable", preview.OnlyOnServer, preview.OnlyOnServer),
                "TeamRestartUnreadable"));
        }
    }

    // Accepting a stranger's keys opens whole libraries once a team is encrypted, so it is asked about on its own.
    public static async Task<bool> ConfirmUncomparedAsync(
        FrameworkElement owner,
        Workbench workbench,
        string name,
        UncomparedRisk risk)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        var dialog = KeyDialogs.Dialog(owner, "TeamUncomparedDialog");
        dialog.Title = Strings.Format("TeamUncomparedTitle", name);
        dialog.PrimaryButtonText = Strings.Get("TeamUncomparedAccept");
        dialog.CloseButtonText = Strings.Get("Cancel");
        dialog.DefaultButton = ContentDialogButton.Close;
        var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
        var warning = risk switch
        {
            UncomparedRisk.Library => "TeamUncomparedWarning",
            UncomparedRisk.Passwords => "TeamUncomparedWarningPasswords",
            _ => "TeamUncomparedWarningTrust",
        };
        body.Children.Add(Bar(InfoBarSeverity.Warning, Strings.Format(warning, name), "TeamUncomparedWarning"));
        body.Children.Add(KeyDialogs.Paragraph(Strings.Format("TeamUncomparedMessage", name)));
        dialog.Content = body;
        using var guard = new KeyDialogs.SessionGuard(workbench, dialog);
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    private static InfoBar Bar(InfoBarSeverity severity, string message, string automationId)
    {
        var bar = new InfoBar { Severity = severity, Message = message, IsClosable = false, IsOpen = true };
        AutomationProperties.SetAutomationId(bar, automationId);
        return bar;
    }

    private static TextBlock Caption(string text) => new()
    {
        Text = text,
        TextWrapping = TextWrapping.Wrap,
        Style = (Style)Application.Current.Resources["SecondaryCaptionTextBlockStyle"],
    };
}
