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

// Settings > Sync > Review (docs/decisions/0046-reviewing-changes-that-wait-for-approval.md): what other devices and
// teammates changed that waits for the person here, each record with Approve and Don't apply, as the macOS app's
// SyncApprovalReviewSheet lists them. A page swapped into the window, as the end-to-end encryption page is; once the
// last record is decided it leads back to Settings, as the sheet closes on its own.
public sealed partial class SyncApprovalsView : UserControl
{
    private const string Arrow = " \u2192 ";
    private static readonly FontFamily Monospace = new("Cascadia Mono, Consolas, Courier New");
    private readonly Workbench _workbench;
    private readonly Action _leave;
    private IReadOnlyDictionary<string, SavedConnection> _library = new Dictionary<string, SavedConnection>();
    private IReadOnlyList<RecordApproval>? _libraryReadFor;
    // The records on screen, never ones read since, so each digest Approve all sends matches what the person saw.
    private IReadOnlyList<RecordApproval> _shown = [];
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
            // A read Refresh started may have ended before the page was in the tree to hear it.
            OnChanged(this, EventArgs.Empty);
        };
        Unloaded += (_, _) => _workbench.Approvals.Changed -= OnChanged;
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
        _ = ReadLibraryAsync(model.Records);
        var items = SyncApprovalItems.Items(model.Records, Lookup());
        var personal = items.Where(item => !item.IsTeam).ToList();
        var team = items.Where(item => item.IsTeam).ToList();
        IntroText.Text = ApprovalText.Intro(SyncApprovalItems.Intro(personal.Count > 0, team.Count > 0));
        ShowStatus(model);
        ApproveAllButton.IsEnabled = items.Count > 0 && !model.IsDeciding;
        _shown = [.. items.Select(item => item.Record)];
        RecordsHost.Children.Clear();
        if (items.Count == 0)
        {
            RecordsHost.Children.Add(Empty(model));
            return;
        }

        AddSection("SyncApprovalsYourLibrary", personal, model);
        AddSection("SyncApprovalsTeamLibrary", team, model);
    }

    private void ShowStatus(SyncApprovals model)
    {
        var approving = model.Deciding.Count > 1;
        ApprovingRing.IsActive = approving;
        ApprovingRing.Visibility = approving ? Visibility.Visible : Visibility.Collapsed;
        CountText.Text = approving
            ? Strings.Plural("SyncApprovalsApproving", model.Deciding.Count, model.Deciding.Count)
            : model.Records.Count > 0
                ? Strings.Plural("SyncApprovalsWaiting", model.Records.Count, model.Records.Count)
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

    private void AddSection(string header, List<ApprovalItem> items, SyncApprovals model)
    {
        if (items.Count == 0)
        {
            return;
        }

        var title = new TextBlock
        {
            Text = Strings.Get(header),
            Style = (Style)Application.Current.Resources["SettingsSectionHeaderStyle"],
            Margin = new Thickness(1, 8, 0, 4),
        };
        AutomationProperties.SetHeadingLevel(title, AutomationHeadingLevel.Level2);
        RecordsHost.Children.Add(title);
        foreach (var item in items)
        {
            AddRecord(item, model);
        }
    }

    // One record: what it is, then each value that waits, from this computer's value to the pulled one.
    private void AddRecord(ApprovalItem item, SyncApprovals model)
    {
        var title = ApprovalText.Title(item);
        var subtitle = ApprovalText.Subtitle(item);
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
        actions.Children.Add(DecisionButton(
            "SyncApprovalApprove",
            "SyncApprovalApprove",
            Strings.Format("SyncApprovalApproveName", title),
            Strings.Get("SyncApprovalApproveHint"),
            model,
            () => model.DecideAsync(item.Record, approve: true)));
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

        // Only values this computer never uses, or that read the same, waited, and the record still needs a decision.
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
    private static SettingsCard Field(ApprovalRow row)
    {
        var card = new SettingsCard { Header = ApprovalText.Label(row), Description = Change(row) };
        AutomationProperties.SetAutomationId(card, "SyncApprovalField");
        AutomationProperties.SetName(card, ApprovalText.Spoken(row));
        return card;
    }

    // This computer's value, an arrow, then the pulled one; a new record shows only the pulled one. Code and lists stack
    // the two. A value is never cut short.
    private static FrameworkElement Change(ApprovalRow row)
    {
        if (row.To is ApprovalValue.Code or ApprovalValue.Lines || row.From is ApprovalValue.Code or ApprovalValue.Lines)
        {
            var stacked = new StackPanel { Spacing = 4 };
            if (row.From is { } from)
            {
                stacked.Children.Add(Block(from, isOld: true));
                stacked.Children.Add(new FontIcon { Glyph = "\uE74B", FontSize = 12, HorizontalAlignment = HorizontalAlignment.Left, Foreground = Secondary() });
            }

            stacked.Children.Add(Block(row.To, isOld: false));
            return stacked;
        }

        var line = new TextBlock { TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
        if (row.From is { } old)
        {
            line.Inlines.Add(new Run { Text = ApprovalText.Value(old), Foreground = Secondary() });
            line.Inlines.Add(new Run { Text = Arrow, Foreground = Secondary() });
        }

        line.Inlines.Add(new Run { Text = ApprovalText.Value(row.To) });
        return line;
    }

    private static FrameworkElement Block(ApprovalValue value, bool isOld)
    {
        if (value is ApprovalValue.Lines lines)
        {
            var list = new StackPanel { Spacing = 2 };
            foreach (var item in lines.Items)
            {
                list.Children.Add(Text(ApprovalText.Line(item), isOld, code: false));
            }

            return list;
        }

        return Text(ApprovalText.Value(value), isOld, code: value is ApprovalValue.Code);
    }

    private static TextBlock Text(string text, bool isOld, bool code)
    {
        var block = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
        if (isOld)
        {
            block.Foreground = Secondary();
        }

        if (code)
        {
            block.FontFamily = Monospace;
        }

        return block;
    }

    private static Brush Secondary() => (Brush)Application.Current.Resources["TextFillColorSecondaryBrush"];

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

    // The engine by the record's type, which names it as its display name, or by this computer's engine id.
    private ApprovalLookup Lookup() => new(
        type => _workbench.Engines.FirstOrDefault(engine =>
            string.Equals(engine.DisplayName, type, StringComparison.OrdinalIgnoreCase)
            || string.Equals(engine.Id, type, StringComparison.OrdinalIgnoreCase)),
        id => _library.GetValueOrDefault(id.ToUpperInvariant()));

    // This computer's copy of each connection decides which of its rows show, so the library is read for each new list.
    private async Task ReadLibraryAsync(IReadOnlyList<RecordApproval> records)
    {
        if (ReferenceEquals(records, _libraryReadFor) || records.Count == 0)
        {
            return;
        }

        _libraryReadFor = records;
        LibrarySnapshot snapshot;
        try
        {
            snapshot = await _workbench.Library.GetSnapshotAsync().ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            CrashLog.Note("approvals library", exception.Error.Code);
            return;
        }

        if (!ReferenceEquals(records, _libraryReadFor))
        {
            return;
        }

        _library = snapshot.Connections
            .Where(connection => connection.Id is not null)
            .ToDictionary(connection => connection.Id!.Value.ToString().ToUpperInvariant(), connection => connection);
        Render();
    }
}
