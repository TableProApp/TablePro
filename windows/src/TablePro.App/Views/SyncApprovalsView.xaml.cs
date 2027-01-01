using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// A page, not a dialog, since a team's whole library can wait at once (ADR 0046).
public sealed partial class SyncApprovalsView : UserControl
{
    private const string Arrow = " \u2192 ";
    private static readonly FontFamily Monospace = new("Cascadia Mono, Consolas, Courier New");
    private readonly Workbench _workbench;
    private readonly Action _leave;
    // The records on screen, never ones read since, so each digest Approve all sends matches what the person saw.
    private IReadOnlyList<RecordApproval> _shown = [];
    private IReadOnlyList<TeamVaultRow> _vaults = [];
    private IReadOnlyList<string?> _held = [];
    private bool _hadRecords;

    internal SyncApprovalsView(Workbench workbench, Action leave)
    {
        _workbench = workbench;
        _leave = leave;
        InitializeComponent();
        Loaded += (_, _) =>
        {
            _workbench.Approvals.Changed -= OnChanged;
            _workbench.Approvals.Changed += OnChanged;
            _workbench.TeamLibraryChanged -= OnTeamsChanged;
            _workbench.TeamLibraryChanged += OnTeamsChanged;
            // A read Refresh started may have ended before the page was in the tree to hear it.
            OnChanged(this, EventArgs.Empty);
        };
        Unloaded += (_, _) =>
        {
            _workbench.Approvals.Changed -= OnChanged;
            _workbench.TeamLibraryChanged -= OnTeamsChanged;
        };
        Render();
    }

    // Read again each time the page comes back.
    public void Refresh()
    {
        Scroller.ChangeView(null, 0, null, disableAnimation: true);
        _hadRecords = _workbench.Approvals.Records.Count > 0;
        Render();
        _ = _workbench.Approvals.RefreshAsync();
    }

    // Drawn again only for another name or vault, or another copy to compare with, since that takes the keyboard off its
    // button.
    private void OnTeamsChanged(object? sender, EventArgs e)
    {
        if (!_vaults.SequenceEqual(_workbench.TeamLibrary.Vaults) || !_held.SequenceEqual(Held()))
        {
            Render();
        }
    }

    private List<string?> Held()
    {
        var lookup = TeamDialogs.Lookup(_workbench);
        return [.. _workbench.Approvals.Records.Select(record => lookup.Held(record.Record))];
    }

    private void OnChanged(object? sender, EventArgs e)
    {
        var model = _workbench.Approvals;
        if (model.Records.Count > 0)
        {
            _hadRecords = true;
        }
        else if (_hadRecords && model.HasRead && !model.IsDeciding)
        {
            _hadRecords = false;
            _leave();
            return;
        }

        Render();
    }

    private void Render()
    {
        var model = _workbench.Approvals;
        _vaults = _workbench.TeamLibrary.Vaults;
        _held = Held();
        var items = SyncApprovalItems.Items(model.Records, TeamDialogs.Lookup(_workbench));
        IntroText.Text = Strings.Get(_vaults.Count > 0 ? "SyncApprovalsIntroInVaults" : "SyncApprovalsIntro");
        ShowStatus(model);
        // Nobody approves what the page can't show.
        _shown = [.. items.Where(item => item.Rows.Count > 0).Select(item => item.Record)];
        ApproveAllButton.IsEnabled = _shown.Count > 0 && !model.IsDeciding;
        RecordsHost.Children.Clear();
        if (items.Count == 0)
        {
            RecordsHost.Children.Add(Empty(model));
            return;
        }

        foreach (var group in SyncApprovalItems.Groups(items, _vaults))
        {
            AddSection(group, model);
        }
    }

    private void ShowStatus(SyncApprovals model)
    {
        var approving = model.Deciding.Count > 1;
        ApprovingRing.IsActive = approving;
        ApprovingRing.Visibility = approving ? Visibility.Visible : Visibility.Collapsed;
        CountText.Text = approving
            ? Strings.Plural("SyncApprovalsApproving", model.Deciding.Count, model.Deciding.Count)
            : model.Records.Count > 0
                ? ApprovalText.Waiting(model.Records.Count, _vaults.Count > 0)
                : string.Empty;
        if (model.Failure is { Record: null } failure)
        {
            FailureBar.Message = ApprovalText.Failure(failure.Kind);
            FailureBar.Visibility = Visibility.Visible;
            FailureBar.IsOpen = true;
        }
        else
        {
            FailureBar.IsOpen = false;
            FailureBar.Visibility = Visibility.Collapsed;
        }
    }

    // Nothing waiting is said only after a read confirmed it.
    private SettingsCard Empty(SyncApprovals model)
    {
        if (model.ReadFailed)
        {
            var retry = new Button { Content = Strings.Get("AccountTryAgain") };
            AutomationProperties.SetAutomationId(retry, "SyncApprovalsTryAgain");
            retry.Click += async (_, _) => await _workbench.Approvals.RefreshAsync().ConfigureAwait(true);
            return Card("SyncApprovalsReadFailed", Strings.Get("SyncApprovalsReadFailed"), retry);
        }

        if (!model.HasRead)
        {
            return Card("SyncApprovalsLoading", Strings.Get("SyncApprovalsLoading"), new ProgressRing { Width = 20, Height = 20, IsActive = true });
        }

        return Card("SyncApprovalsEmpty", Strings.Get("SyncApprovalsEmpty"), null);
    }

    private void AddSection(ApprovalGroup group, SyncApprovals model)
    {
        var title = new TextBlock
        {
            Text = group.Vault?.Title ?? Strings.Get("SyncApprovalsTeamLibrary"),
            Style = (Style)Application.Current.Resources["SettingsSectionHeaderStyle"],
            Margin = new Thickness(1, 8, 0, 4),
        };
        AutomationProperties.SetHeadingLevel(title, AutomationHeadingLevel.Level2);
        RecordsHost.Children.Add(title);
        foreach (var item in group.Items)
        {
            AddRecord(item, group.Vault, model);
        }
    }

    // One record: what it is, then each value that waits, from this computer's value to the pulled one.
    private void AddRecord(ApprovalItem item, TeamVaultRow? vault, SyncApprovals model)
    {
        var title = ApprovalText.Title(item);
        var subtitle = ApprovalText.Subtitle(item, vault);
        if (model.Failure is { Record: { } failed } failure && failed == item.Record.Record)
        {
            var bar = new InfoBar
            {
                Message = ApprovalText.Failure(failure.Kind),
                Severity = InfoBarSeverity.Warning,
                IsClosable = false,
                IsOpen = true,
            };
            AutomationProperties.SetAutomationId(bar, "SyncApprovalFailure");
            RecordsHost.Children.Add(bar);
        }

        var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        if (model.Deciding.Contains(item.Record.Record))
        {
            var saving = new ProgressRing { Width = 20, Height = 20, IsActive = true };
            AutomationProperties.SetName(saving, Strings.Get("SyncApprovalSaving"));
            actions.Children.Add(saving);
        }

        actions.Children.Add(DecisionButton(
            "SyncApprovalReject",
            "SyncApprovalDontApply",
            Strings.Format("SyncApprovalDontApplyName", title),
            Strings.Get(item.IsNew ? "SyncApprovalDontApplyNewHint" : "SyncApprovalDontApplyHint"),
            model,
            () => model.DecideAsync(item.Record, approve: false)));
        if (item.Rows.Count > 0)
        {
            actions.Children.Add(DecisionButton(
                "SyncApprovalApprove",
                "SyncApprovalApprove",
                Strings.Format("SyncApprovalApproveName", title),
                Strings.Get("SyncApprovalApproveHint"),
                model,
                () => model.DecideAsync(item.Record, approve: true)));
        }

        var card = new SettingsExpander
        {
            Header = title,
            Description = subtitle,
            HeaderIcon = new FontIcon { Glyph = ApprovalText.Glyph(item.Kind) },
            Content = actions,
            IsExpanded = true,
        };
        AutomationProperties.SetAutomationId(card, "SyncApproval");
        AutomationProperties.SetName(card, Strings.Format("SyncApprovalName", title, subtitle));
        foreach (var row in item.Rows)
        {
            card.Items.Add(Field(row));
        }

        if (item.Rows.Count == 0)
        {
            var nothing = new SettingsCard { Header = Strings.Get("SyncApprovalNothingShown") };
            AutomationProperties.SetAutomationId(nothing, "SyncApprovalNothingShown");
            card.Items.Add(nothing);
        }

        RecordsHost.Children.Add(card);
    }

    private static Button DecisionButton(
        string automationId,
        string text,
        string name,
        string hint,
        SyncApprovals model,
        Func<Task> decide)
    {
        var button = new Button { Content = Strings.Get(text), IsEnabled = !model.IsDeciding };
        AutomationProperties.SetAutomationId(button, automationId);
        AutomationProperties.SetName(button, name);
        AutomationProperties.SetHelpText(button, hint);
        button.Click += async (_, _) => await decide().ConfigureAwait(true);
        return button;
    }

    private async void OnApproveAll(object sender, RoutedEventArgs e) =>
        await _workbench.Approvals.ApproveAllAsync(_shown).ConfigureAwait(true);

    // One element per value, its name and change together, as a screen reader reads it.
    internal static SettingsCard Field(ApprovalRow row)
    {
        var card = new SettingsCard { Header = ApprovalText.Label(row), Description = Change(row) };
        AutomationProperties.SetAutomationId(card, "SyncApprovalField");
        AutomationProperties.SetName(card, ApprovalText.Spoken(row));
        return card;
    }

    // This computer's value, an arrow, then the pulled one; a new record shows only the pulled one. Code and lists stack
    // the two. A value is never cut short. The card draws its description in the secondary colour of its own theme.
    private static FrameworkElement Change(ApprovalRow row)
    {
        if (row.To is ApprovalValue.Code or ApprovalValue.Lines || row.From is ApprovalValue.Code or ApprovalValue.Lines)
        {
            var stacked = new StackPanel { Spacing = 4 };
            if (row.From is { } from)
            {
                stacked.Children.Add(Block(from));
                stacked.Children.Add(new FontIcon { Glyph = "\uE74B", FontSize = 12, HorizontalAlignment = HorizontalAlignment.Left });
            }

            stacked.Children.Add(Block(row.To, row.Unused));
            if (ApprovalText.Note(row) is { } below)
            {
                stacked.Children.Add(Text(below, code: false));
            }

            return stacked;
        }

        var line = new TextBlock { TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
        if (row.From is { } old)
        {
            line.Inlines.Add(new Run { Text = ApprovalText.Value(old) });
            line.Inlines.Add(new Run { Text = Arrow });
        }

        line.Inlines.Add(new Run { Text = ApprovalText.Value(row) });
        if (ApprovalText.Note(row) is { } note)
        {
            line.Inlines.Add(new LineBreak());
            line.Inlines.Add(new Run { Text = note });
        }

        return line;
    }

    private static FrameworkElement Block(ApprovalValue value, ApprovalUnused? unused = null)
    {
        if (unused is null && value is ApprovalValue.Lines lines)
        {
            var list = new StackPanel { Spacing = 2 };
            foreach (var item in lines.Items)
            {
                list.Children.Add(Text(ApprovalText.Line(item), code: false));
            }

            return list;
        }

        return Text(ApprovalText.Value(value, unused), code: value is ApprovalValue.Code);
    }

    private static TextBlock Text(string text, bool code)
    {
        var block = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
        if (code)
        {
            block.FontFamily = Monospace;
        }

        return block;
    }

    private static SettingsCard Card(string automationId, string header, object? content)
    {
        var card = new SettingsCard { Header = header };
        if (content is not null)
        {
            card.Content = content;
        }

        AutomationProperties.SetAutomationId(card, automationId);
        return card;
    }
}
