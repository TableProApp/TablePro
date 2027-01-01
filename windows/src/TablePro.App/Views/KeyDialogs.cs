using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Graphics;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Views;

public enum KeyDialogResult
{
    Closed,
    Done,

    // The flow ended where another device's approval is the way on.
    AskForApproval,

    // The cancel the dialog sent as it closed landed after the approval applied, so it was taken back.
    TakenBack,
}

// The end-to-end key flows' dialogs (docs/decisions/0030-end-to-end-encryption.md), one ContentDialog each, its content
// laid out again as the flow moves; the flow keeps the state and the core does the work.
internal static class KeyDialogs
{
    private static readonly FontFamily Monospace = new("Cascadia Mono, Consolas, Courier New");

    public static async Task<KeyDialogResult> RecoveryKeyAsync(
        FrameworkElement owner,
        Workbench workbench,
        RecoveryKeyPurpose purpose)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        var dialog = Dialog(owner, "RecoveryKeyDialog");
        using var guard = new SessionGuard(workbench, dialog);
        var flow = new RecoveryKeyFlow(purpose, guard.FlowsAsync);
        var result = KeyDialogResult.Closed;

        void Render()
        {
            var replace = purpose == RecoveryKeyPurpose.Replace;
            var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
            dialog.SecondaryButtonText = string.Empty;
            dialog.CloseButtonText = Strings.Get("Cancel");
            switch (flow.Step)
            {
                case RecoveryKeyStep.EnterCurrentKey:
                    dialog.Title = Strings.Get("KeysReplaceTitle");
                    body.Children.Add(Paragraph(Strings.Get("KeysReplaceMessage")));
                    body.Children.Add(KeyBox(flow.CurrentKey, text =>
                    {
                        flow.CurrentKey = text;
                        dialog.IsPrimaryButtonEnabled = flow.CanContinue;
                    }));
                    dialog.PrimaryButtonText = Strings.Get("KeysContinue");
                    break;
                case RecoveryKeyStep.ChooseDevices:
                    dialog.Title = Strings.Get("KeysKeepDevicesTitle");
                    body.Children.Add(Paragraph(Strings.Get("KeysKeepDevicesMessage")));
                    foreach (var device in flow.Devices)
                    {
                        body.Children.Add(KeepBox(device, RecoveryKeyFlow.CanKeep(device), flow.Keeps(device), kept =>
                            flow.SetKeep(device, kept)));
                    }

                    dialog.PrimaryButtonText = Strings.Get("KeysContinue");
                    break;
                case RecoveryKeyStep.ShowKey:
                    dialog.Title = Strings.Get(replace ? "KeysNewKeyTitle" : "KeysSetUpTitle");
                    body.Children.Add(Paragraph(Strings.Get("KeysSaveKeyMessage")));
                    if (flow.HasKey)
                    {
                        body.Children.Add(KeyGroups(flow.Groups));
                        body.Children.Add(CopyButton(string.Join('-', flow.Groups), flow.Groups));
                    }
                    else if (!flow.IsWorking && flow.Failure is not null)
                    {
                        body.Children.Add(Retry(() => _ = flow.StartAsync()));
                    }
                    else
                    {
                        body.Children.Add(Working(Strings.Get("KeysMakingKey")));
                    }

                    dialog.PrimaryButtonText = Strings.Get("KeysContinue");
                    break;
                case RecoveryKeyStep.TypeBack:
                    dialog.Title = Strings.Get("KeysConfirmKeyTitle");
                    body.Children.Add(Paragraph(KeysText.TypeBack(flow.Check)));
                    for (var position = 0; position < flow.Check.Count && position < 2; position++)
                    {
                        var index = position;
                        body.Children.Add(GroupBox(flow.Check[index], flow.Typed[index], text =>
                        {
                            flow.SetTyped(index, text);
                            dialog.IsPrimaryButtonEnabled = flow.CanContinue;
                        }));
                    }

                    dialog.SecondaryButtonText = Strings.Get("KeysShowKeyAgain");
                    dialog.PrimaryButtonText = Strings.Get(replace ? "KeysReplace" : "KeysSetUp");
                    break;
                case RecoveryKeyStep.AnotherDeviceWon:
                    dialog.Title = Strings.Get("KeysAnotherDeviceWonTitle");
                    body.Children.Add(Paragraph(Strings.Get("KeysAnotherDeviceWonMessage")));
                    dialog.PrimaryButtonText = Strings.Get("KeysAskAnotherDevice");
                    dialog.CloseButtonText = Strings.Get("KeysClose");
                    break;
                case RecoveryKeyStep.Queued:
                    // The key stays on screen: it is the one the account takes once the push goes through.
                    dialog.Title = Strings.Get("KeysQueuedTitle");
                    body.Children.Add(Paragraph(
                        Strings.Get(replace ? "KeysQueuedReplaceMessage" : "KeysQueuedSetUpMessage")));
                    body.Children.Add(KeyGroups(flow.Groups));
                    body.Children.Add(CopyButton(string.Join('-', flow.Groups)));
                    dialog.PrimaryButtonText = string.Empty;
                    dialog.CloseButtonText = Strings.Get("KeysDone");
                    break;
                default:
                    dialog.Title = Strings.Get(replace ? "KeysReplacedTitle" : "KeysSetUpDoneTitle");
                    body.Children.Add(Paragraph(Strings.Get(replace ? "KeysReplacedMessage" : "KeysSetUpDoneMessage")));
                    dialog.PrimaryButtonText = string.Empty;
                    dialog.CloseButtonText = Strings.Get("KeysDone");
                    break;
            }

            AddFailure(body, flow.Failure);
            if (flow.IsWorking && flow.Step != RecoveryKeyStep.ShowKey)
            {
                body.Children.Add(Working(Strings.Get("KeysWorking")));
            }

            dialog.Content = new ScrollViewer { Content = body, MaxHeight = 560 };
            dialog.IsPrimaryButtonEnabled = flow.CanContinue;
        }

        flow.Changed += (_, _) => Render();
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            if (flow.Step == RecoveryKeyStep.AnotherDeviceWon)
            {
                result = KeyDialogResult.AskForApproval;
                return;
            }

            args.Cancel = true;
            var deferral = args.GetDeferral();
            try
            {
                await flow.AdvanceAsync().ConfigureAwait(true);
            }
            finally
            {
                deferral.Complete();
            }
        };
        dialog.SecondaryButtonClick += (_, args) =>
        {
            args.Cancel = true;
            flow.ShowKeyAgain();
        };
        // A push that is out may apply whatever the dialog does after, so Cancel and Esc wait for its answer.
        dialog.Closing += (_, args) =>
        {
            if (args.Result == ContentDialogResult.None && !flow.CanCancel)
            {
                args.Cancel = true;
            }
        };
        dialog.Opened += async (_, _) => await flow.StartAsync().ConfigureAwait(true);
        Render();
        await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        var done = flow.Step == RecoveryKeyStep.Done;
        await flow.DiscardAsync().ConfigureAwait(true);
        return result == KeyDialogResult.AskForApproval ? result : done ? KeyDialogResult.Done : KeyDialogResult.Closed;
    }

    // Recovery with the recovery key, when no approved device is at hand.
    public static async Task<KeyDialogResult> RecoverAsync(FrameworkElement owner, Workbench workbench)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        var dialog = Dialog(owner, "RecoverDialog");
        using var guard = new SessionGuard(workbench, dialog);
        var flow = new RecoverFlow(guard.FlowsAsync);

        void Render()
        {
            var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
            if (flow.IsDone)
            {
                dialog.Title = Strings.Get("KeysApprovedTitle");
                body.Children.Add(Paragraph(Strings.Get("KeysRecoveredMessage")));
                dialog.PrimaryButtonText = string.Empty;
                dialog.CloseButtonText = Strings.Get("KeysDone");
            }
            else
            {
                dialog.Title = Strings.Get("KeysRecoverTitle");
                body.Children.Add(Paragraph(Strings.Get("KeysRecoverMessage")));
                body.Children.Add(KeyBox(flow.RecoveryKey, text =>
                {
                    flow.RecoveryKey = text;
                    dialog.IsPrimaryButtonEnabled = flow.CanRecover;
                }));
                dialog.PrimaryButtonText = Strings.Get("KeysUseRecoveryKey");
                dialog.CloseButtonText = Strings.Get("Cancel");
            }

            AddFailure(body, flow.Failure);
            if (flow.IsWorking)
            {
                body.Children.Add(Working(Strings.Get("KeysWorking")));
            }

            dialog.Content = body;
            dialog.IsPrimaryButtonEnabled = flow.CanRecover;
        }

        flow.Changed += (_, _) => Render();
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            args.Cancel = true;
            var deferral = args.GetDeferral();
            try
            {
                await flow.RecoverAsync().ConfigureAwait(true);
            }
            finally
            {
                deferral.Complete();
            }
        };
        Render();
        await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        var done = flow.IsDone;
        flow.Discard();
        return done ? KeyDialogResult.Done : KeyDialogResult.Closed;
    }

    // Either side of an approval: this computer asking (picked null), or this one approving the request picked.
    public static async Task<KeyDialogResult> ApprovalAsync(
        FrameworkElement owner,
        Workbench workbench,
        ApprovalRequest? picked,
        string? openRequest)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        static Task Delay(TimeSpan span, CancellationToken token) => Task.Delay(span, token);
        var dialog = Dialog(owner, "ApprovalDialog");
        using var guard = new SessionGuard(workbench, dialog);
        using var flow = picked is null
            ? new ApprovalFlow(guard.FlowsAsync, Delay, openRequest)
            : new ApprovalFlow(guard.FlowsAsync, Delay, picked);
        var other = picked is null ? string.Empty : KeysText.DeviceName(picked.DeviceName);
        var result = KeyDialogResult.Closed;
        // Each layout makes its own countdown: a UIElement has one parent, and the last layout may still hold the old one.
        TextBlock? timeLeft = null;

        void Render()
        {
            timeLeft = null;
            var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
            dialog.Title = KeysText.ApprovalTitle(flow, other);
            if (KeysText.ApprovalMessage(flow, other) is { Length: > 0 } message)
            {
                body.Children.Add(Paragraph(message));
            }

            // Each poll renders the words again, and a button without its text is hidden and loses the focus.
            if (flow.Step != ApprovalStep.Compare)
            {
                dialog.PrimaryButtonText = string.Empty;
                dialog.SecondaryButtonText = string.Empty;
                dialog.DefaultButton = ContentDialogButton.Primary;
            }

            dialog.CloseButtonText = Strings.Get(flow.HasEnded ? "KeysDone" : "Cancel");
            switch (flow.Step)
            {
                case ApprovalStep.Reviewing when picked is not null:
                    body.Children.Add(Paragraph(Strings.Format(
                        "KeysRequestDetail",
                        KeysText.Platform(picked.Platform) ?? string.Empty,
                        picked.RequestedAt.LocalDateTime)));
                    dialog.PrimaryButtonText = Strings.Get("KeysApprove");
                    break;
                case ApprovalStep.Starting or ApprovalStep.Waiting or ApprovalStep.Chosen or ApprovalStep.Confirmed:
                    body.Children.Add(Working(Strings.Get(flow.Step switch
                    {
                        ApprovalStep.Waiting => "KeysWaitingForDevice",
                        ApprovalStep.Chosen => "KeysWaitingForWords",
                        ApprovalStep.Confirmed => "KeysWaitingForConfirm",
                        _ => "KeysWorking",
                    })));
                    body.Children.Add(timeLeft = TimeLeft());
                    break;
                case ApprovalStep.Compare:
                    body.Children.Add(Words(flow.Words));
                    body.Children.Add(timeLeft = TimeLeft());
                    AskToCompare(dialog, Strings.Get("KeysWordsMatch"));
                    dialog.SecondaryButtonText = Strings.Get("KeysWordsDiffer");
                    break;
                case ApprovalStep.Cancelled or ApprovalStep.Refused or ApprovalStep.Withdrawn or ApprovalStep.Expired
                    when picked is null:
                    dialog.PrimaryButtonText = Strings.Get("KeysAskAgain");
                    dialog.CloseButtonText = Strings.Get("KeysClose");
                    break;
            }

            if (!flow.HasEnded)
            {
                AddFailure(body, flow.Failure);
            }

            dialog.Content = body;
            dialog.IsPrimaryButtonEnabled = !flow.IsWorking;
            dialog.IsSecondaryButtonEnabled = !flow.IsWorking;
            ShowTimeLeft();
        }

        void ShowTimeLeft()
        {
            if (timeLeft is not null)
            {
                timeLeft.Text = flow.ExpiresAt is { } expires
                    ? KeysText.TimeLeft(expires, DateTimeOffset.Now)
                    : string.Empty;
            }
        }

        var clock = owner.DispatcherQueue.CreateTimer();
        clock.Interval = TimeSpan.FromSeconds(1);
        clock.Tick += (_, _) => ShowTimeLeft();
        flow.Changed += (_, _) => Render();
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            if (flow.Step is ApprovalStep.Cancelled or ApprovalStep.Refused or ApprovalStep.Withdrawn
                    or ApprovalStep.Expired
                && picked is null)
            {
                result = KeyDialogResult.AskForApproval;
                return;
            }

            args.Cancel = true;
            var deferral = args.GetDeferral();
            try
            {
                await (flow.Step == ApprovalStep.Reviewing ? flow.ApproveAsync() : flow.WordsMatchAsync())
                    .ConfigureAwait(true);
            }
            finally
            {
                deferral.Complete();
            }
        };
        dialog.SecondaryButtonClick += async (_, args) =>
        {
            args.Cancel = true;
            var deferral = args.GetDeferral();
            try
            {
                await flow.WordsDifferAsync().ConfigureAwait(true);
            }
            finally
            {
                deferral.Complete();
            }
        };
        dialog.Opened += async (_, _) =>
        {
            clock.Start();
            await flow.StartAsync().ConfigureAwait(true);
        };
        Render();
        await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        clock.Stop();
        var approved = flow.Step == ApprovalStep.Approved;
        await flow.CloseAsync().ConfigureAwait(true);
        if (result == KeyDialogResult.AskForApproval)
        {
            return result;
        }

        return approved ? KeyDialogResult.Done : flow.TakenBack ? KeyDialogResult.TakenBack : KeyDialogResult.Closed;
    }

    // Removing a lost device once its row is gone: the recovery key, the review, the seats, then the new keys.
    public static async Task<KeyDialogResult> RemovalAsync(FrameworkElement owner, Workbench workbench, KeyDevice lost)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(lost);
        var dialog = Dialog(owner, "RemovalDialog");
        using var guard = new SessionGuard(workbench, dialog);
        var flow = new RemovalFlow(lost, guard.FlowsAsync);
        var name = KeysText.DeviceName(lost.Name);

        void Render()
        {
            var body = new StackPanel { Spacing = 12, MaxWidth = 520 };
            dialog.SecondaryButtonText = string.Empty;
            dialog.CloseButtonText = Strings.Get("KeysLater");
            switch (flow.Step)
            {
                case RemovalStep.EnterKey:
                    dialog.Title = Strings.Format("KeysRemovalTitle", name);
                    body.Children.Add(Paragraph(Strings.Get("KeysRemovalMessage")));
                    body.Children.Add(KeyBox(flow.RecoveryKey, text =>
                    {
                        flow.RecoveryKey = text;
                        dialog.IsPrimaryButtonEnabled = flow.CanContinue;
                    }));
                    dialog.PrimaryButtonText = Strings.Get("KeysContinue");
                    break;
                case RemovalStep.Review:
                    dialog.Title = Strings.Get("KeysReviewTitle");
                    body.Children.Add(Paragraph(Strings.Get("KeysReviewMessage")));
                    body.Children.Add(Heading(Strings.Get("KeysYourDevices")));
                    foreach (var device in flow.Review?.Devices ?? [])
                    {
                        body.Children.Add(KeepBox(device, flow.CanKeep(device), flow.Keeps(device), kept =>
                            flow.SetKeep(device, kept)));
                    }

                    foreach (var team in flow.Teams)
                    {
                        body.Children.Add(Heading(KeysText.Team(team.Name)));
                        body.Children.Add(Paragraph(Strings.Format("KeysConfirmedWhile", name)));
                        foreach (var member in team.Members)
                        {
                            var box = new CheckBox
                            {
                                Content = KeysText.Member(member),
                                IsChecked = !flow.Removes(member),
                                IsEnabled = !member.IsSelf,
                            };
                            box.Checked += (_, _) => flow.SetRemoving(member, false);
                            box.Unchecked += (_, _) => flow.SetRemoving(member, true);
                            body.Children.Add(box);
                        }
                    }

                    dialog.PrimaryButtonText = Strings.Get(flow.Teams.Any(team => team.Members.Any(flow.Removes))
                        ? "KeysContinue"
                        : "KeysChangeKeys");
                    break;
                case RemovalStep.Seats:
                    dialog.Title = Strings.Get("KeysSeatsTitle");
                    body.Children.Add(Paragraph(Strings.Get("KeysSeatsMessage")));
                    foreach (var team in flow.TeamsToVisit)
                    {
                        var row = new Grid { ColumnSpacing = 12 };
                        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                        row.Children.Add(new TextBlock { Text = KeysText.Team(team.Name), VerticalAlignment = VerticalAlignment.Center });
                        var manage = new Button { Content = Strings.Get("KeysManageTeam") };
                        var link = new Uri(workbench.Portal, "teams/" + Uri.EscapeDataString(team.Team));
                        manage.Click += async (_, _) => await Launcher.LaunchUriAsync(link);
                        Grid.SetColumn(manage, 1);
                        row.Children.Add(manage);
                        body.Children.Add(row);
                    }

                    dialog.SecondaryButtonText = Strings.Get("KeysBack");
                    dialog.PrimaryButtonText = Strings.Get("KeysChangeKeys");
                    break;
                default:
                    dialog.Title = Strings.Format("KeysRemovedTitle", name);
                    body.Children.Add(Paragraph(Strings.Get("KeysRemovedMessage")));
                    dialog.PrimaryButtonText = string.Empty;
                    dialog.CloseButtonText = Strings.Get("KeysDone");
                    break;
            }

            if (flow.Failure is { } failure)
            {
                AddFailure(body, failure, flow.FailedRotation ? Strings.Get("KeysRemovalTryAgain") : null);
            }

            if (flow.IsWorking)
            {
                body.Children.Add(Working(Strings.Get("KeysWorking")));
            }

            dialog.Content = new ScrollViewer { Content = body, MaxHeight = 560 };
            dialog.IsPrimaryButtonEnabled = flow.CanContinue;
        }

        flow.Changed += (_, _) => Render();
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            args.Cancel = true;
            var deferral = args.GetDeferral();
            try
            {
                await flow.AdvanceAsync().ConfigureAwait(true);
            }
            finally
            {
                deferral.Complete();
            }
        };
        dialog.SecondaryButtonClick += (_, args) =>
        {
            args.Cancel = true;
            flow.BackToReview();
        };
        Render();
        await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        var done = flow.Step == RemovalStep.Done;
        await flow.DiscardAsync().ConfigureAwait(true);
        return done ? KeyDialogResult.Done : KeyDialogResult.Closed;
    }

    // A reset proposal: what it does, the new recovery key, two groups typed back, then the proposal goes up.
    public static async Task<KeyDialogResult> ResetAsync(FrameworkElement owner, Workbench workbench, ResetKind kind)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        var dialog = Dialog(owner, "ResetDialog");
        using var guard = new SessionGuard(workbench, dialog);
        var proposal = new ResetProposal(kind, guard.FlowsAsync, workbench.StepUp);

        void Render()
        {
            var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
            dialog.SecondaryButtonText = string.Empty;
            dialog.CloseButtonText = Strings.Get("Cancel");
            switch (proposal.Step)
            {
                case ResetProposalStep.Explain or ResetProposalStep.Preparing:
                    dialog.Title = Strings.Get("KeysResetTitle");
                    body.Children.Add(Paragraph(Strings.Get("KeysResetExplain_" + kind)));
                    AddOnlyYouConfirm(body, proposal.TeamsOnlyYouConfirm);
                    if (proposal.Step == ResetProposalStep.Preparing)
                    {
                        body.Children.Add(Working(Strings.Get("KeysWorking")));
                    }

                    dialog.PrimaryButtonText = Strings.Get("KeysContinue");
                    dialog.IsPrimaryButtonEnabled = proposal.Step == ResetProposalStep.Explain;
                    break;
                case ResetProposalStep.ShowKey:
                    dialog.Title = Strings.Get("KeysNewKeyTitle");
                    body.Children.Add(Paragraph(Strings.Get("KeysSaveKeyMessage")));
                    body.Children.Add(KeyGroups(proposal.Groups));
                    body.Children.Add(CopyButton(string.Join('-', proposal.Groups)));
                    dialog.PrimaryButtonText = Strings.Get("KeysContinue");
                    dialog.IsPrimaryButtonEnabled = true;
                    break;
                case ResetProposalStep.TypeBack or ResetProposalStep.Submitting:
                    dialog.Title = Strings.Get("KeysConfirmKeyTitle");
                    body.Children.Add(Paragraph(KeysText.TypeBack(proposal.Check)));

                    // Again before the reset goes up, in case the teams were read after the first step.
                    AddOnlyYouConfirm(body, proposal.TeamsOnlyYouConfirm);
                    for (var position = 0; position < proposal.Check.Count && position < 2; position++)
                    {
                        var index = position;
                        body.Children.Add(GroupBox(proposal.Check[index], proposal.Typed[index], text =>
                        {
                            proposal.SetTyped(index, text);
                            dialog.IsPrimaryButtonEnabled = proposal.CanSubmit;
                        }));
                    }

                    if (proposal.Step == ResetProposalStep.Submitting)
                    {
                        body.Children.Add(Working(Strings.Get("KeysWorking")));
                    }

                    dialog.SecondaryButtonText = Strings.Get("KeysShowKeyAgain");
                    dialog.PrimaryButtonText = Strings.Get("KeysAskToReset");
                    dialog.IsPrimaryButtonEnabled = proposal.CanSubmit;
                    break;
                default:
                    dialog.Title = Strings.Get("KeysResetAskedTitle");
                    body.Children.Add(Paragraph(proposal.Proposed is { } pending
                        ? KeysText.PendingResetText(pending)
                        : Strings.Get("KeysResetAskedMessage")));
                    dialog.PrimaryButtonText = string.Empty;
                    dialog.CloseButtonText = Strings.Get("KeysDone");
                    break;
            }

            if (proposal.RefusedForLock)
            {
                AddFailure(body, Strings.Get("KeysResetLockedSignOut"));
            }
            else
            {
                AddFailure(body, proposal.Failure);
            }
            dialog.Content = new ScrollViewer { Content = body, MaxHeight = 560 };
        }

        proposal.Changed += (_, _) => Render();
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            args.Cancel = true;
            var deferral = args.GetDeferral();
            try
            {
                switch (proposal.Step)
                {
                    case ResetProposalStep.Explain:
                        await proposal.BeginAsync().ConfigureAwait(true);
                        break;
                    case ResetProposalStep.ShowKey:
                        proposal.ContinueToTypeBack();
                        break;
                    case ResetProposalStep.TypeBack:
                        await proposal.SubmitAsync().ConfigureAwait(true);
                        break;
                }
            }
            finally
            {
                deferral.Complete();
            }
        };
        dialog.SecondaryButtonClick += (_, args) =>
        {
            args.Cancel = true;
            proposal.ShowKeyAgain();
        };
        Render();
        var teams = proposal.ReadTeamsAsync();
        await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        await teams.ConfigureAwait(true);
        var done = proposal.Step == ResetProposalStep.Done;
        await proposal.CloseAsync().ConfigureAwait(true);
        return done ? KeyDialogResult.Done : KeyDialogResult.Closed;
    }

    // Null when the person closed it; the recovery key as typed otherwise.
    public static async Task<string?> AskRecoveryKeyAsync(FrameworkElement owner, string title, string message, string action)
    {
        ArgumentNullException.ThrowIfNull(owner);
        var typed = string.Empty;
        var dialog = Dialog(owner, "RecoveryKeyPromptDialog");
        dialog.Title = title;
        dialog.PrimaryButtonText = action;
        dialog.CloseButtonText = Strings.Get("Cancel");
        dialog.IsPrimaryButtonEnabled = false;
        var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
        body.Children.Add(Paragraph(message));
        body.Children.Add(KeyBox(string.Empty, text =>
        {
            typed = text;
            dialog.IsPrimaryButtonEnabled = !string.IsNullOrWhiteSpace(text);
        }));
        dialog.Content = body;
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary
            ? typed
            : null;
    }

    // A device holding the account's keys, from any page that lists it: its row goes first behind a fresh step-up,
    // then the recovery key and the review. Null once it went or the person stopped; else why the row stayed.
    public static async Task<CoreError?> RemoveKeyDeviceAsync(
        FrameworkElement owner,
        Workbench workbench,
        AccountKeysPage page,
        KeyDevice device)
    {
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(page);
        ArgumentNullException.ThrowIfNull(device);
        var name = KeysText.DeviceName(device.Name);
        if (!await ConfirmAsync(
                owner,
                Strings.Format("KeysRemoveTitle", name),
                Strings.Get("KeysRemoveMessage"),
                Strings.Get("DeviceRemove"),
                "KeysRemoveDialog").ConfigureAwait(true))
        {
            return null;
        }

        // A step-up the person closed removed nothing, so nothing goes on to the recovery key either.
        var confirmAgain = ConfirmAgain(owner, workbench, name);
        if (await page.RemoveRowAsync(device, confirmAgain).ConfigureAwait(true) is { } failure)
        {
            return RowFailure(failure);
        }

        await RemovalAsync(owner, workbench, device).ConfigureAwait(true);
        return null;
    }

    // A row of an account with keys that holds none of them, such as a phone: the step-up and the row, with no key
    // change, unless it was approved while the person confirmed. Null once it went or the person stopped; else why it
    // stayed.
    public static async Task<CoreError?> RemoveKeylessRowAsync(
        FrameworkElement owner,
        Workbench workbench,
        AccountKeysPage page,
        string row,
        string name)
    {
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(page);
        if (!await ConfirmAsync(
                owner,
                Strings.Format("KeysRemoveTitle", name),
                Strings.Get("KeysRemoveRowMessage"),
                Strings.Get("DeviceRemove"),
                "KeysRemoveDialog").ConfigureAwait(true))
        {
            return null;
        }

        var removed = await page.RemoveRowAsync(row, ConfirmAgain(owner, workbench, name)).ConfigureAwait(true);
        if (removed.Failure is { } failure)
        {
            return RowFailure(failure);
        }

        if (removed.Held is { } held)
        {
            await RemovalAsync(owner, workbench, held with { Name = held.Name ?? name }).ConfigureAwait(true);
        }

        return null;
    }

    // Another sign-in closes the question, and Try again then counts for nothing, so no removal goes on under it.
    private static Func<Task<bool>> ConfirmAgain(FrameworkElement owner, Workbench workbench, string name)
    {
        var session = workbench.SignInSession;
        return async () =>
        {
            var dialog = Dialog(owner, "KeysConfirmationTimedOutDialog");
            dialog.Title = Strings.Format("KeysRemoveFailedTitle", name);
            dialog.Content = Paragraph(Strings.Get("KeysConfirmationTimedOutMessage"));
            dialog.PrimaryButtonText = Strings.Get("AccountTryAgain");
            dialog.CloseButtonText = Strings.Get("Cancel");
            dialog.DefaultButton = ContentDialogButton.Primary;
            using var guard = new SessionGuard(workbench, dialog);
            return workbench.SignInSession == session
                && await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary
                && workbench.SignInSession == session;
        };
    }

    // Closing the sign-in page, or Cancel after a confirmation that timed out, is not a failure to show.
    private static CoreError? RowFailure(CoreError failure)
    {
        if (failure.Code is "account.sign_in_canceled")
        {
            return null;
        }

        CrashLog.Note("keys remove row", failure.Code);
        return failure;
    }

    public static async Task<bool> ConfirmAsync(
        FrameworkElement owner,
        string title,
        string message,
        string action,
        string automationId,
        Workbench? workbench = null,
        string? vault = null)
    {
        ArgumentNullException.ThrowIfNull(owner);
        var dialog = Dialog(owner, automationId);
        using var guard = workbench is null ? null : new SessionGuard(workbench, dialog, vault);
        dialog.Title = title;
        dialog.Content = Paragraph(message);
        dialog.PrimaryButtonText = action;
        dialog.CloseButtonText = Strings.Get("Cancel");
        dialog.DefaultButton = ContentDialogButton.Close;
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    // Sign out's question after the keys could not be erased (core ADR 0056, Sign Out).
    public static async Task<KeysSignOutAnswer> SignOutFailedAsync(FrameworkElement owner, CoreError reason)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(reason);
        var dialog = Dialog(owner, "KeysSignOutFailedDialog");
        dialog.Title = Strings.Get("KeysSignOutFailedTitle");
        dialog.Content = Paragraph(Strings.Format("KeysSignOutFailedMessage", Strings.Error(reason)));
        dialog.PrimaryButtonText = Strings.Get("AccountTryAgain");
        dialog.SecondaryButtonText = Strings.Get("KeysSignOutAnyway");
        dialog.CloseButtonText = Strings.Get("Cancel");
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) switch
        {
            ContentDialogResult.Primary => KeysSignOutAnswer.TryAgain,
            ContentDialogResult.Secondary => KeysSignOutAnswer.SignOutAnyway,
            _ => KeysSignOutAnswer.Cancel,
        };
    }

    // A flow's calls go to the sign-in its dialog opened under: once another holds the account they refuse, and the
    // dialog closes, so nothing of the earlier account shows or reaches the next one.
    internal sealed class SessionGuard : IDisposable
    {
        private readonly Workbench _workbench;
        private readonly ContentDialog _dialog;
        private readonly string? _session;
        private readonly string? _vault;

        // With a vault the dialog also closes once this account no longer has that vault.
        public SessionGuard(Workbench workbench, ContentDialog dialog, string? vault = null)
        {
            _workbench = workbench;
            _dialog = dialog;
            _session = workbench.SignInSession;
            _vault = vault;
            workbench.AccountChanged += OnAccountChanged;
            workbench.TeamLibraryChanged += OnLibraryChanged;
        }

        public Task<IKeyFlows> FlowsAsync() => _workbench.SignInSession == _session
            ? _workbench.Sync.GetKeyFlowsAsync()
            : Task.FromException<IKeyFlows>(new TableProException(KeyErrors.Changed));

        public Task<ITeamCalls> TeamAsync() => _workbench.SignInSession == _session
            ? _workbench.Sync.GetTeamCallsAsync()
            : Task.FromException<ITeamCalls>(new TableProException(KeyErrors.Changed));

        public void Dispose()
        {
            _workbench.AccountChanged -= OnAccountChanged;
            _workbench.TeamLibraryChanged -= OnLibraryChanged;
        }

        private void OnLibraryChanged(object? sender, EventArgs e)
        {
            if (_vault is { } vault && _workbench.TeamLibrary.Team(vault) is null)
            {
                _dialog.Hide();
            }
        }

        private void OnAccountChanged(object? sender, EventArgs e)
        {
            if (_workbench.SignInSession != _session)
            {
                _dialog.Hide();
            }
        }
    }

    internal static ContentDialog Dialog(FrameworkElement owner, string automationId)
    {
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            DefaultButton = ContentDialogButton.Primary,
        };
        AutomationProperties.SetAutomationId(dialog, automationId);
        return dialog;
    }

    // Comparing words is a check by eye, so Enter never says they match.
    internal static void AskToCompare(ContentDialog dialog, string match)
    {
        dialog.PrimaryButtonText = match;
        dialog.DefaultButton = ContentDialogButton.Close;
    }

    internal static TextBlock Paragraph(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap };

    internal static TextBlock Heading(string text) =>
        new() { Text = text, Style = (Style)Application.Current.Resources["BodyStrongTextBlockStyle"] };

    private static Style Caption() => (Style)Application.Current.Resources["CaptionTextBlockStyle"];

    private static TextBlock TimeLeft()
    {
        var text = new TextBlock { Style = Caption() };
        AutomationProperties.SetAutomationId(text, "ApprovalTimeLeft");
        return text;
    }

    internal static StackPanel Working(string text)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        row.Children.Add(new ProgressRing { Width = 16, Height = 16, IsActive = true });
        row.Children.Add(new TextBlock { Text = text, VerticalAlignment = VerticalAlignment.Center });
        return row;
    }

    private static Button Retry(Action again)
    {
        var button = new Button { Content = Strings.Get("AccountTryAgain") };
        button.Click += (_, _) => again();
        return button;
    }

    // The teams a reset would leave with no one to confirm this account again (core ADR 0106): a warning, never a block.
    private static void AddOnlyYouConfirm(StackPanel body, IReadOnlyList<ResetTeam> teams)
    {
        if (teams.Count == 0)
        {
            return;
        }

        var warning = new InfoBar
        {
            Severity = InfoBarSeverity.Warning,
            Message = KeysText.TeamsOnlyYouConfirmText(teams),
            IsClosable = false,
            IsOpen = true,
        };
        AutomationProperties.SetAutomationId(warning, "KeysResetOnlyYouConfirm");
        body.Children.Add(warning);
    }

    internal static void AddFailure(StackPanel body, CoreError? failure, string? after = null)
    {
        if (failure is null)
        {
            return;
        }

        AddFailure(body, Strings.Sentences(Strings.Error(failure), after));
    }

    internal static void AddFailure(StackPanel body, string message)
    {
        var bar = new InfoBar
        {
            Severity = InfoBarSeverity.Error,
            Message = message,
            IsClosable = false,
            IsOpen = true,
        };
        AutomationProperties.SetAutomationId(bar, "KeysDialogFailure");
        body.Children.Add(bar);
    }

    // A recovery key is a secret: typed into a password box that shows it only while asked to.
    private static PasswordBox KeyBox(string text, Action<string> typed)
    {
        var box = new PasswordBox
        {
            Password = text,
            Header = Strings.Get("KeysRecoveryKeyHeader"),
            PlaceholderText = Strings.Get("KeysRecoveryKeyPlaceholder"),
            PasswordRevealMode = PasswordRevealMode.Peek,
        };
        AutomationProperties.SetAutomationId(box, "RecoveryKeyBox");
        box.PasswordChanged += (_, _) => typed(box.Password);
        return box;
    }

    private static TextBox GroupBox(int group, string text, Action<string> typed)
    {
        var box = new TextBox
        {
            Header = KeysText.Group(group),
            Text = text,
            MaxLength = 4,
            FontFamily = Monospace,
            CharacterCasing = CharacterCasing.Upper,
            IsSpellCheckEnabled = false,
            Width = 120,
            HorizontalAlignment = HorizontalAlignment.Left,
        };
        AutomationProperties.SetAutomationId(box, "RecoveryKeyGroup" + (group + 1));
        box.TextChanged += (_, _) => typed(box.Text);
        // Part of the recovery key: it never reaches the clipboard from here.
        box.CopyingToClipboard += (_, args) => args.Handled = true;
        box.CuttingToClipboard += (_, args) => args.Handled = true;
        return box;
    }

    private static CheckBox KeepBox(ReviewedDevice device, bool canKeep, bool kept, Action<bool> changed)
    {
        var label = new StackPanel();
        label.Children.Add(new TextBlock { Text = KeysText.DeviceName(device.Device.Name) });
        label.Children.Add(new TextBlock { Text = KeysText.KeepDetail(device), Style = Caption() });
        var box = new CheckBox
        {
            Content = label,
            IsChecked = device.Device.IsThisDevice || kept,
            IsEnabled = canKeep,
        };
        AutomationProperties.SetName(box, KeysText.DeviceName(device.Device.Name));
        box.Checked += (_, _) => changed(true);
        box.Unchecked += (_, _) => changed(false);
        return box;
    }

    // The 14 groups numbered, two to a row, so the two asked for are easy to find.
    internal static Grid KeyGroups(IReadOnlyList<string> groups)
    {
        var grid = new Grid { ColumnSpacing = 24, RowSpacing = 4 };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        for (var index = 0; index < groups.Count; index++)
        {
            if (index % 2 == 0)
            {
                grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            }

            var cell = new TextBlock
            {
                Text = Strings.Format("KeysGroupLine", index + 1, groups[index]),
                FontFamily = Monospace,
            };
            Grid.SetRow(cell, index / 2);
            Grid.SetColumn(cell, index % 2);
            grid.Children.Add(cell);
        }

        // Not selectable: a copy goes only through Copy, which keeps it out of the clipboard's history.
        AutomationProperties.SetAutomationId(grid, "RecoveryKeyGroups");
        AutomationProperties.SetName(grid, Strings.Get("KeysRecoveryKeyHeader"));
        return grid;
    }

    // Kept out of the clipboard's history, off other devices and gone when the app closes, since it unlocks the account's keys.
    private static StackPanel CopyButton(string key, IReadOnlyList<string>? printed = null)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 12 };
        var button = new Button { Content = Strings.Get("KeysCopy") };
        AutomationProperties.SetName(button, Strings.Get("KeysCopyName"));
        var note = new TextBlock { VerticalAlignment = VerticalAlignment.Center, Style = Caption() };
        AutomationProperties.SetLiveSetting(note, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite);
        button.Click += (_, _) =>
        {
            var copied = ClipboardText.TrySet(key, inHistory: false, keep: false);
            note.Text = Strings.Get(copied ? "KeysCopied" : "McpCopyFailed");
        };
        row.Children.Add(button);
        if (printed is not null && RecoveryKeyPrint.IsSupported)
        {
            var print = new Button { Content = Strings.Get("KeysPrint") };
            AutomationProperties.SetName(print, Strings.Get("KeysPrintName"));
            AutomationProperties.SetAutomationId(print, "RecoveryKeyPrint");
            // Off until the last job ended, since Windows may still be sending its pages after the dialog closed.
            print.IsEnabled = RecoveryKeyPrint.Running.IsCompleted;
            print.Click += async (_, _) =>
            {
                note.Text = string.Empty;
                print.IsEnabled = false;
                if (await RecoveryKeyPrint.ShowAsync(print, printed).ConfigureAwait(true) == PrintStart.Failed)
                {
                    note.Text = Strings.Get("KeysPrintFailed");
                }

                await RecoveryKeyPrint.Running.ConfigureAwait(true);
                print.IsEnabled = true;
            };
            if (!print.IsEnabled)
            {
                _ = EnableAfterAsync(print);
            }

            row.Children.Add(print);
        }

        row.Children.Add(note);
        return row;
    }

    private static async Task EnableAfterAsync(Button print)
    {
        await RecoveryKeyPrint.Running.ConfigureAwait(true);
        print.IsEnabled = true;
    }

    internal static Border Words(IReadOnlyList<string> words)
    {
        var text = new TextBlock
        {
            Text = Strings.List(words),
            Style = (Style)Application.Current.Resources["SubtitleTextBlockStyle"],
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = true,
        };
        AutomationProperties.SetAutomationId(text, "ApprovalWords");
        AutomationProperties.SetName(text, Strings.Format("KeysWordsName", Strings.List(words)));
        return new Border { Child = text, Padding = new Thickness(0, 8, 0, 8) };
    }
}
