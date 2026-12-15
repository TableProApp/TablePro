using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The question before a maintenance operation runs: its options, the statements they plan, planned again as they
// change, and the plan the Run button answers with (windows 0050).
internal static class MaintenanceDialogs
{
    private const string MonoFont = "Cascadia Mono, Consolas, Courier New";

    // Null when cancelled; the plan runs only through the caller, under the window's bar.
    public static async Task<MaintenancePlan?> AskAsync(
        FrameworkElement owner,
        DatabaseSession session,
        string subject,
        MaintenanceOperation operation,
        MaintenanceOpInfo info,
        MaintenanceTargetArg target)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(info);
        var content = new StackPanel { Spacing = 12 };
        var watches = new List<Action<Action>>();
        var readers = new Dictionary<string, Func<string>>();
        foreach (var option in info.Options)
        {
            if (option.Choices.Count > 0)
            {
                var box = new ComboBox { Header = Strings.Get("MaintenanceCheckMode"), MinWidth = 240 };
                foreach (var choice in option.Choices)
                {
                    box.Items.Add(choice);
                }

                var chosen = 0;
                for (var index = 0; index < option.Choices.Count; index++)
                {
                    if (option.Choices[index] == option.Default)
                    {
                        chosen = index;
                        break;
                    }
                }

                box.SelectedIndex = chosen;
                AutomationProperties.SetAutomationId(box, "MaintenanceCheckMode");
                content.Children.Add(box);
                readers[option.Key] = () => box.SelectedItem as string ?? option.Default;
                watches.Add(refresh => box.SelectionChanged += (_, _) => refresh());
            }
            else
            {
                var check = new CheckBox { Content = Strings.Get(OptionLabel(option.Key)), IsChecked = false };
                AutomationProperties.SetAutomationId(check, $"Maintenance{option.Key}");
                var panel = new StackPanel { Spacing = 2 };
                panel.Children.Add(check);
                if (OptionDetail(option.Key) is { } detail)
                {
                    panel.Children.Add(new TextBlock
                    {
                        Text = Strings.Get(detail),
                        TextWrapping = TextWrapping.Wrap,
                        Margin = new Thickness(28, 0, 0, 0),
                        Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"],
                        Foreground = (Brush)Application.Current.Resources["TextFillColorSecondaryBrush"],
                    });
                }

                content.Children.Add(panel);
                readers[option.Key] = () => check.IsChecked == true ? "true" : "false";
                watches.Add(refresh =>
                {
                    check.Checked += (_, _) => refresh();
                    check.Unchecked += (_, _) => refresh();
                });
            }
        }

        var statements = new TextBlock
        {
            FontFamily = new FontFamily(MonoFont),
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = true,
        };
        AutomationProperties.SetAutomationId(statements, "MaintenanceStatements");
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = Strings.Format(TitleKey(operation), subject),
            Content = new ScrollViewer { Content = content, MaxHeight = 480 },
            PrimaryButtonText = Strings.Get("MaintenanceAction"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
        content.Children.Add(new TextBlock { Text = Strings.Get("MaintenanceMessage"), TextWrapping = TextWrapping.Wrap });
        content.Children.Add(statements);
        MaintenancePlan? planned = null;
        void Refresh()
        {
            planned?.Dispose();
            planned = null;
            var asked = info.Options.ToDictionary(option => option.Key, option => readers[option.Key]());
            try
            {
                var next = session.PlanMaintenance(operation, asked, target);
                planned = next;
                statements.Text = string.Join("\n\n", next.Statements.Select(statement => statement + ";"));
                dialog.IsPrimaryButtonEnabled = next.Gate != SaveGate.Refuse;
            }
            catch (TableProException exception)
            {
                statements.Text = Strings.Error(exception.Error);
                dialog.IsPrimaryButtonEnabled = false;
            }
            catch (ObjectDisposedException)
            {
                // The window let go of its session while the question was open.
                statements.Text = string.Empty;
                dialog.IsPrimaryButtonEnabled = false;
            }
        }

        foreach (var watch in watches)
        {
            watch(Refresh);
        }

        Refresh();
        var answer = await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        var ready = planned;
        planned = null;
        if (answer == ContentDialogResult.Primary && ready is not null)
        {
            return ready;
        }

        ready?.Dispose();
        return null;
    }

    // What the server answered beyond a clean check, shown once the window is free, as a dump's warnings are.
    public static async Task ShowNotesAsync(FrameworkElement owner, IReadOnlyList<MaintenanceNote> notes)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(notes);
        var text = new TextBlock
        {
            FontFamily = new FontFamily(MonoFont),
            Text = string.Join(Environment.NewLine, notes.Select(NoteLine)),
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = true,
        };
        var problems = notes.Any(note => note.Level != MaintenanceNoteLevel.Info);
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = Strings.Get(problems ? "MaintenanceProblems" : "MaintenanceDone"),
            Content = new ScrollViewer { Content = Named(text, "MaintenanceNotes"), MaxHeight = 480 },
            CloseButtonText = Strings.Get("Close"),
            DefaultButton = ContentDialogButton.Close,
        };
        await WindowDialogs.ShowWhenFreeAsync(dialog, owner).ConfigureAwait(true);
    }

    private static string NoteLine(MaintenanceNote note) => note.Level switch
    {
        MaintenanceNoteLevel.Problem => Strings.Format("MaintenanceNoteProblem", note.Text),
        MaintenanceNoteLevel.Warning => Strings.Format("MaintenanceNoteWarning", note.Text),
        _ => note.Text,
    };

    // A refused statement or one that never answered, worded as a failed change is.
    public static async Task ShowOutcomeAsync(FrameworkElement owner, string title, MaintenanceOutcome outcome)
    {
        ArgumentNullException.ThrowIfNull(owner);
        var message = outcome switch
        {
            MaintenanceOutcome.Failed failed => Strings.Error(failed.Error),
            MaintenanceOutcome.Unknown unknown =>
                Strings.Sentences(Strings.Error(unknown.Error), Strings.Get("MaintenanceUnknown")),
            _ => string.Empty,
        };
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = Strings.Get(title),
            Content = new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap },
            CloseButtonText = Strings.Get("Close"),
            DefaultButton = ContentDialogButton.Close,
        };
        await WindowDialogs.ShowWhenFreeAsync(dialog, owner).ConfigureAwait(true);
    }

    private static string TitleKey(MaintenanceOperation operation) => operation switch
    {
        MaintenanceOperation.Vacuum => "MaintenanceVacuumTitle",
        MaintenanceOperation.Analyze => "MaintenanceAnalyzeTitle",
        MaintenanceOperation.Reindex => "MaintenanceReindexTitle",
        MaintenanceOperation.Cluster => "MaintenanceClusterTitle",
        MaintenanceOperation.Optimize => "MaintenanceOptimizeTitle",
        MaintenanceOperation.Check => "MaintenanceCheckTitle",
        MaintenanceOperation.Repair => "MaintenanceRepairTitle",
        MaintenanceOperation.IntegrityCheck => "MaintenanceIntegrityCheckTitle",
        _ => "MaintenanceVacuumTitle",
    };

    public static string MenuKey(MaintenanceOperation operation) => operation switch
    {
        MaintenanceOperation.Vacuum => "ObjectMenuMaintenanceVacuum",
        MaintenanceOperation.Analyze => "ObjectMenuMaintenanceAnalyze",
        MaintenanceOperation.Reindex => "ObjectMenuMaintenanceReindex",
        MaintenanceOperation.Cluster => "ObjectMenuMaintenanceCluster",
        MaintenanceOperation.Optimize => "ObjectMenuMaintenanceOptimize",
        MaintenanceOperation.Check => "ObjectMenuMaintenanceCheck",
        MaintenanceOperation.Repair => "ObjectMenuMaintenanceRepair",
        MaintenanceOperation.IntegrityCheck => "ObjectMenuMaintenanceIntegrityCheck",
        _ => "ObjectMenuMaintenanceVacuum",
    };

    private static string OptionLabel(string key) => key switch
    {
        "full" => "MaintenanceFull",
        "analyze" => "MaintenanceToggleAnalyze",
        _ => "MaintenanceToggleVerbose",
    };

    private static string? OptionDetail(string key) => key switch
    {
        "full" => "MaintenanceFullDetail",
        _ => null,
    };

    private static T Named<T>(T element, string automationId)
        where T : UIElement
    {
        AutomationProperties.SetAutomationId(element, automationId);
        return element;
    }
}
