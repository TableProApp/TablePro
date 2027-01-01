using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

internal sealed record ExportRequest(ExportFormat Format, ExportScope Scope, string Path, CsvExportOptions? Csv);

// The format and the rows asked in a dialog, then the file in the system's save picker; the core writes it.
internal static class ExportDialog
{
    private static readonly CsvExportDelimiter[] _delimiters =
        [CsvExportDelimiter.Comma, CsvExportDelimiter.Semicolon, CsvExportDelimiter.Tab, CsvExportDelimiter.Pipe];

    private static readonly CsvExportQuote[] _quotes =
        [CsvExportQuote.Always, CsvExportQuote.IfNeeded, CsvExportQuote.Never];

    private static readonly CsvExportLineBreak[] _lineBreaks =
        [CsvExportLineBreak.Lf, CsvExportLineBreak.CrLf, CsvExportLineBreak.Cr];

    private static readonly CsvExportDecimal[] _decimals =
        [CsvExportDecimal.Period, CsvExportDecimal.Comma];

    // Null when either is cancelled, or another dialog holds the window.
    public static async Task<ExportRequest?> AskAsync(FrameworkElement owner, Workbench workbench, ExportPlan plan)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(plan);
        var formats = Choices("ExportFormatHeader", "ExportFormats", plan.Formats.Select(FormatName));
        var content = new StackPanel { Spacing = 16 };
        content.Children.Add(formats);
        // A query result has only the rows it holds; a table offers its page or all of it.
        RadioButtons? scopes = null;
        if (plan.Scopes.Count > 1)
        {
            var names = plan.Scopes.Select(scope => Strings.Get("ExportScope_" + scope));
            scopes = Choices("ExportScopeHeader", "ExportScopes", names);
            content.Children.Add(scopes);
        }

        // CSV and TSV share the options, and each change is kept so the next export starts as this one ended.
        var csv = new CsvPanel(workbench);
        content.Children.Add(csv.Panel);
        void ShowCsv() =>
            csv.Show(plan.Formats[Math.Max(0, formats.SelectedIndex)]);
        formats.SelectionChanged += (_, _) => ShowCsv();
        ShowCsv();

        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = Strings.Get("ExportTitle"),
            Content = new ScrollViewer { Content = content, MaxHeight = 480 },
            PrimaryButtonText = Strings.Get("ExportAction"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
        if (await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) != ContentDialogResult.Primary)
        {
            return null;
        }

        var format = plan.Formats[Math.Max(0, formats.SelectedIndex)];
        var scopeAt = scopes is null ? 0 : Math.Max(0, scopes.SelectedIndex);
        var path = await PickFileAsync(owner, plan.FileName, format).ConfigureAwait(true);
        return path is null
            ? null
            : new ExportRequest(
                format, plan.Scopes[scopeAt], path, ExportPlan.TakesCsvOptions(format) ? csv.Read() : null);
    }

    public static string FormatName(ExportFormat format) => Strings.Get("ExportFormat_" + format);

    private static RadioButtons Choices(string header, string automationId, IEnumerable<string> names)
    {
        var choices = new RadioButtons { Header = Strings.Get(header) };
        foreach (var name in names)
        {
            choices.Items.Add(name);
        }

        choices.SelectedIndex = 0;
        AutomationProperties.SetName(choices, Strings.Get(header));
        AutomationProperties.SetAutomationId(choices, automationId);
        return choices;
    }

    // The picker belongs to the window the workspace is in, which a tab window has its own of.
    private static async Task<string?> PickFileAsync(FrameworkElement owner, string fileName, ExportFormat format)
    {
        if (owner.XamlRoot is not { } root)
        {
            return null;
        }

        var picker = new FileSavePicker(root.ContentIslandEnvironment.AppWindowId)
        {
            SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
            SuggestedFileName = fileName,
        };
        picker.FileTypeChoices.Add(FormatName(format), [ExportPlan.Extension(format)]);
        var result = await picker.PickSaveFileAsync();
        return result?.Path;
    }

    // The CSV options as Linux offers them, saved in settings.json as each one changes.
    private sealed class CsvPanel
    {
        private readonly Workbench _workbench;
        private readonly TextBlock _header;
        private readonly CheckBox _nullToEmpty;
        private readonly CheckBox _lineBreakToSpace;
        private readonly CheckBox _headerRow;
        private readonly CheckBox _sanitizeFormulas;
        private readonly ComboBox _delimiter;
        private readonly ComboBox _quote;
        private readonly ComboBox _lineBreak;
        private readonly ComboBox _decimal;
        private bool _showing;

        public CsvPanel(Workbench workbench)
        {
            _workbench = workbench;
            var options = workbench.Settings.CsvExport();
            _nullToEmpty = Option("ExportCsvNullToEmpty", options.NullToEmpty);
            _lineBreakToSpace = Option("ExportCsvLineBreakToSpace", options.LineBreakToSpace);
            _headerRow = Option("ExportCsvHeaderRow", options.HeaderRow);
            _sanitizeFormulas = Option("ExportCsvSanitizeFormulas", options.SanitizeFormulas);
            _delimiter = Choice("ExportCsvDelimiter", "ExportCsvDelimiter", _delimiters, options.Delimiter);
            _quote = Choice("ExportCsvQuote", "ExportCsvQuote", _quotes, options.Quote);
            _lineBreak = Choice("ExportCsvLineBreak", "ExportCsvLineBreak", _lineBreaks, options.LineBreak);
            _decimal = Choice("ExportCsvDecimal", "ExportCsvDecimal", _decimals, options.DecimalSeparator);
            foreach (var box in new[] { _nullToEmpty, _lineBreakToSpace, _headerRow, _sanitizeFormulas })
            {
                box.Checked += (_, _) => Persist();
                box.Unchecked += (_, _) => Persist();
            }

            foreach (var box in new[] { _delimiter, _quote, _lineBreak, _decimal })
            {
                box.SelectionChanged += (_, _) => Persist();
            }

            var description = Strings.Get("ExportCsvSanitizeFormulasDescription");
            AutomationProperties.SetHelpText(_sanitizeFormulas, description);
            var sanitize = new StackPanel();
            sanitize.Children.Add(_sanitizeFormulas);
            sanitize.Children.Add(Named(
                new TextBlock
                {
                    Text = description,
                    Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"],
                    TextWrapping = TextWrapping.Wrap,
                    // Under the box's own label.
                    Margin = new Thickness(28, 0, 0, 0),
                },
                "ExportCsvSanitizeFormulasDescription"));
            var reset = Named(new Button { Content = Strings.Get("ExportCsvReset") }, "ExportCsvReset");
            AutomationProperties.SetName(reset, Strings.Get("ExportCsvReset"));
            reset.Click += (_, _) => Reset();

            _header = Named(
                new TextBlock { Style = (Style)Application.Current.Resources["BodyStrongTextBlockStyle"] },
                "ExportCsvHeader");
            Panel = new StackPanel { Spacing = 12 };
            Panel.Children.Add(_header);
            Panel.Children.Add(_nullToEmpty);
            Panel.Children.Add(_lineBreakToSpace);
            Panel.Children.Add(_headerRow);
            Panel.Children.Add(sanitize);
            Panel.Children.Add(_delimiter);
            Panel.Children.Add(_quote);
            Panel.Children.Add(_lineBreak);
            Panel.Children.Add(_decimal);
            Panel.Children.Add(reset);
        }

        public StackPanel Panel { get; }

        // A TSV file's delimiter is its tab, so there is none to choose.
        public void Show(ExportFormat format)
        {
            var tabs = format == ExportFormat.Tsv;
            Panel.Visibility = ExportPlan.TakesCsvOptions(format) ? Visibility.Visible : Visibility.Collapsed;
            _delimiter.Visibility = tabs ? Visibility.Collapsed : Visibility.Visible;
            _header.Text = Strings.Get(tabs ? "ExportTsvHeader" : "ExportCsvHeader");
        }

        public CsvExportOptions Read() => new(
            NullToEmpty: _nullToEmpty.IsChecked == true,
            LineBreakToSpace: _lineBreakToSpace.IsChecked == true,
            HeaderRow: _headerRow.IsChecked == true,
            SanitizeFormulas: _sanitizeFormulas.IsChecked == true,
            Delimiter: Pick(_delimiters, _delimiter.SelectedIndex),
            Quote: Pick(_quotes, _quote.SelectedIndex),
            LineBreak: Pick(_lineBreaks, _lineBreak.SelectedIndex),
            DecimalSeparator: Pick(_decimals, _decimal.SelectedIndex));

        private void Persist()
        {
            if (_showing)
            {
                return;
            }

            var options = Read();
            _workbench.UpdateSettings(settings => settings.WithCsvExport(options));
        }

        private void Reset()
        {
            var defaults = CsvExportOptions.Default;
            if (_delimiter.Visibility == Visibility.Collapsed)
            {
                defaults = defaults with { Delimiter = Read().Delimiter };
            }

            _workbench.UpdateSettings(settings => settings.WithCsvExport(defaults));
            ShowOptions(defaults);
        }

        private void ShowOptions(CsvExportOptions options)
        {
            _showing = true;
            try
            {
                _nullToEmpty.IsChecked = options.NullToEmpty;
                _lineBreakToSpace.IsChecked = options.LineBreakToSpace;
                _headerRow.IsChecked = options.HeaderRow;
                _sanitizeFormulas.IsChecked = options.SanitizeFormulas;
                _delimiter.SelectedIndex = IndexOf(_delimiters, options.Delimiter);
                _quote.SelectedIndex = IndexOf(_quotes, options.Quote);
                _lineBreak.SelectedIndex = IndexOf(_lineBreaks, options.LineBreak);
                _decimal.SelectedIndex = IndexOf(_decimals, options.DecimalSeparator);
            }
            finally
            {
                _showing = false;
            }
        }

        private static CheckBox Option(string text, bool isChecked) =>
            Named(new CheckBox { Content = Strings.Get(text), IsChecked = isChecked }, text);

        private static ComboBox Choice<T>(string text, string automationId, T[] values, T selected)
            where T : struct, Enum
        {
            var header = Strings.Get(text);
            var box = new ComboBox { Header = header, MinWidth = 200 };
            foreach (var value in values)
            {
                box.Items.Add(Strings.Get(text + value));
            }

            box.SelectedIndex = IndexOf(values, selected);
            Named(box, automationId, header);
            return box;
        }
    }

    private static T Pick<T>(T[] values, int index) => values[Math.Clamp(index, 0, values.Length - 1)];

    private static int IndexOf<T>(T[] values, T value) => Math.Max(0, Array.IndexOf(values, value));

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
