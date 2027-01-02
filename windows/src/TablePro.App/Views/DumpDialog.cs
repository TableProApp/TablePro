using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

internal sealed record DumpRequest(DumpScope Scope, bool Data, bool Gzip, string Path);

// Export database's options in a dialog, as the Linux app asks them, then the file in the system's save picker.
internal static class DumpDialog
{
    // Null when either is cancelled, or another dialog holds the window.
    public static async Task<DumpRequest?> AskAsync(FrameworkElement owner, DumpPlan plan)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(plan);
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(Named(
            new TextBlock { Text = Strings.Format("DumpDescription", plan.Database), TextWrapping = TextWrapping.Wrap },
            "DumpDescription"));
        ComboBox? contents = null;
        if (plan.Schemas.Count > 0)
        {
            contents = new ComboBox { Header = Strings.Get("DumpContents"), MinWidth = 240 };
            contents.Items.Add(Strings.Get("DumpWholeDatabase"));
            foreach (var schema in plan.Schemas)
            {
                contents.Items.Add(Strings.Format("DumpSchema", schema));
            }

            contents.SelectedIndex = plan.Selected;
            content.Children.Add(Named(contents, "DumpContents", Strings.Get("DumpContents")));
        }

        var rows = new CheckBox { Content = Strings.Get("DumpIncludeRows"), IsChecked = true };
        content.Children.Add(Option(rows, "DumpIncludeRows", "DumpIncludeRowsHint"));
        var gzip = new CheckBox { Content = Strings.Get("DumpGzip") };
        content.Children.Add(Option(gzip, "DumpGzip", "DumpGzipHint"));
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = Strings.Get("DumpTitle"),
            Content = new ScrollViewer { Content = content, MaxHeight = 480 },
            PrimaryButtonText = Strings.Get("DumpAction"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
        if (await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) != ContentDialogResult.Primary)
        {
            return null;
        }

        var choice = Math.Max(0, contents?.SelectedIndex ?? 0);
        var zipped = gzip.IsChecked == true;
        var name = plan.FileName(choice, zipped, DateOnly.FromDateTime(DateTime.Now), Strings.Get("DumpFileFallback"));
        var path = await PickFileAsync(owner, name, zipped).ConfigureAwait(true);
        return path is null ? null : new DumpRequest(plan.Scope(choice), rows.IsChecked == true, zipped, path);
    }

    // What the file could not carry as the database holds it, a sentence each, as the Linux app words them.
    public static IReadOnlyList<string> Warnings(DumpReport report)
    {
        ArgumentNullException.ThrowIfNull(report);
        List<string> lines = [];
        foreach (var omitted in report.Omitted)
        {
            lines.Add(Strings.Plural("DumpOmitted", omitted.Count, omitted.Count, omitted.Table.Name, omitted.Column));
        }

        lines.AddRange(report.Skipped.Select(Skipped));
        if (report.Unordered.Count > 0)
        {
            lines.Add(Strings.Format("DumpUnordered", Strings.ListAnd([.. report.Unordered.Select(table => table.Name)])));
        }

        return lines;
    }

    // Shown once the window is free, since the dump can end while another dialog is open.
    public static async Task ShowWarningsAsync(FrameworkElement owner, IReadOnlyList<string> warnings)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(warnings);
        var text = new TextBlock
        {
            Text = string.Join(Environment.NewLine, warnings),
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = true,
        };
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = Strings.Get("DumpWarningsTitle"),
            Content = new ScrollViewer { Content = Named(text, "DumpWarnings"), MaxHeight = 480 },
            CloseButtonText = Strings.Get("Close"),
            DefaultButton = ContentDialogButton.Close,
        };
        await WindowDialogs.ShowWhenFreeAsync(dialog, owner).ConfigureAwait(true);
    }

    private static string Skipped(DumpSkip skipped) => skipped.Reason switch
    {
        DumpSkipReason.RowsNotCarried when skipped.Kind == DumpObjectKind.Table =>
            Strings.Format("DumpSkipRowsNotCarriedTable", skipped.Name),
        DumpSkipReason.RowsNotCarried => Strings.Format("DumpSkipRowsNotCarried", skipped.Name),
        DumpSkipReason.RowsFiltered => Strings.Format("DumpSkipRowsFiltered", skipped.Name),
        DumpSkipReason.ExpressionNotCarried => Strings.Format("DumpSkipExpressionNotCarried", skipped.Name),
        DumpSkipReason.VersioningNotCarried => Strings.Format("DumpSkipVersioningNotCarried", skipped.Name),
        DumpSkipReason.PartitioningNotCarried => Strings.Format("DumpSkipPartitioningNotCarried", skipped.Name),
        DumpSkipReason.DefaultNotCarried => Strings.Format("DumpSkipDefaultNotCarried", skipped.Name),
        DumpSkipReason.FormulaNotCarried => Strings.Format("DumpSkipFormulaNotCarried", skipped.Name),
        DumpSkipReason.NotReadable when skipped.Kind == DumpObjectKind.SequenceValue =>
            Strings.Format("DumpSkipSequencePosition", skipped.Name),
        _ => Strings.Format("DumpLeftOut", skipped.Name, Reason(skipped.Reason)),
    };

    private static string Reason(DumpSkipReason reason) => reason switch
    {
        DumpSkipReason.NoDefinition => Strings.Get("DumpReasonNoDefinition"),
        DumpSkipReason.Encrypted => Strings.Get("DumpReasonEncrypted"),
        DumpSkipReason.ClrRoutine => Strings.Get("DumpReasonClrRoutine"),
        DumpSkipReason.HiddenSecret => Strings.Get("DumpReasonHiddenSecret"),
        DumpSkipReason.SplitsApart => Strings.Get("DumpReasonSplitsApart"),
        DumpSkipReason.NotReadable => Strings.Get("DumpReasonNotReadable"),
        DumpSkipReason.RemoteRows => Strings.Get("DumpReasonRemoteRows"),
        _ => Strings.Get("DumpReasonNotSupported"),
    };

    // The hint under the box says what it does, and Narrator reads it as the box's help text.
    private static StackPanel Option(CheckBox box, string automationId, string hint)
    {
        var text = Strings.Get(hint);
        Named(box, automationId);
        AutomationProperties.SetHelpText(box, text);
        var panel = new StackPanel();
        panel.Children.Add(box);
        panel.Children.Add(new TextBlock
        {
            Text = text,
            Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"],
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(28, 0, 0, 0),
        });
        return panel;
    }

    // The extension is in the suggested name, so .sql.gz stays whole; the picker adds it to a name typed without one.
    private static async Task<string?> PickFileAsync(FrameworkElement owner, string fileName, bool gzip)
    {
        if (owner.XamlRoot is not { } root)
        {
            return null;
        }

        var extension = gzip ? ".gz" : ".sql";
        var picker = new FileSavePicker(root.ContentIslandEnvironment.AppWindowId)
        {
            SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
            SuggestedFileName = fileName,
            DefaultFileExtension = extension,
        };
        picker.FileTypeChoices.Add(Strings.Get(gzip ? "DumpGzipFileType" : "SqlFileType"), [extension]);
        var result = await picker.PickSaveFileAsync();
        return result?.Path;
    }

    private static T Named<T>(T element, string automationId, string? name = null)
        where T : UIElement
    {
        AutomationProperties.SetAutomationId(element, automationId);
        if (name is not null)
        {
            AutomationProperties.SetName(element, name);
        }

        return element;
    }
}
