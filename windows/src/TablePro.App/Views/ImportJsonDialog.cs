using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// A JSON array or JSON Lines file into an existing table, sharing CSV import's outcome and Safe Mode review flow.
internal static class ImportJsonDialog
{
    private const double MappingHeight = 320;
    private const double FieldWidth = 220;
    private const double ScrollBarGutter = 16;

    private static readonly JsonImportFormat[] _formats =
        [JsonImportFormat.Array, JsonImportFormat.Lines];

    private static readonly string[] _extensions = [".json", ".jsonl", ".ndjson"];

    public static async Task<CsvImportResult?> RunAsync(
        FrameworkElement owner,
        DatabaseSession session,
        TableName table,
        Action<long>? importing = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(table);
        if (WindowDialogs.IsOpen(owner.XamlRoot))
        {
            return null;
        }

        if (session.IsReadOnly)
        {
            return ImportCsvDialog.Ended(table, CsvImportReport.Refused(ImportCsvDialog.ReadOnlyRefusal));
        }

        if (await PickFileAsync(owner).ConfigureAwait(true) is not { } path)
        {
            return null;
        }

        JsonImport import;
        try
        {
            import = await session.OpenJsonImportAsync(table, cancellationToken).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            return ImportCsvDialog.Ended(table, CsvImportReport.Refused(exception.Error));
        }
        catch (OperationCanceledException)
        {
            return null;
        }

        using (import)
        {
            var sheet = new Sheet(owner, import, table, path);
            if (await sheet.ShowAsync(owner).ConfigureAwait(true) is not { } planned)
            {
                return null;
            }

            var confirmed = planned.Gate == SaveGate.Run;
            if (planned.Gate == SaveGate.Confirm)
            {
                if (!await ImportCsvDialog.ConfirmAsync(owner, session.Name, table, planned).ConfigureAwait(true))
                {
                    return null;
                }

                confirmed = true;
            }

            importing?.Invoke(planned.Rows);
            CsvImportReport report;
            try
            {
                var outcome = await import.RunAsync(planned, confirmed, cancellationToken).ConfigureAwait(true);
                report = CsvImportReport.From(outcome);
            }
            catch (TableProException exception)
            {
                report = CsvImportReport.Refused(exception.Error);
            }
            catch (OperationCanceledException)
            {
                report = CsvImportReport.Stopped;
            }

            return ImportCsvDialog.Ended(table, report);
        }
    }

    private static async Task<string?> PickFileAsync(FrameworkElement owner)
    {
        if (owner.XamlRoot is not { } root)
        {
            return null;
        }

        var picker = new FileOpenPicker(root.ContentIslandEnvironment.AppWindowId)
        {
            SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
        };
        foreach (var extension in _extensions)
        {
            picker.FileTypeFilter.Add(extension);
        }

        var result = await picker.PickSingleFileAsync();
        return result?.Path;
    }

    private sealed class Sheet
    {
        private readonly JsonImport _import;
        private readonly JsonImportForm _form;
        private readonly ContentDialog _dialog;
        private readonly ComboBox _format = new() { MinWidth = 180 };
        private readonly TextBlock _summary = new() { TextWrapping = TextWrapping.Wrap };
        private readonly InfoBar _message = new() { IsClosable = false, Severity = InfoBarSeverity.Error };
        private readonly List<(ComboBox Fields, TextBlock Note)> _rows = [];
        private readonly List<Task> _pending = [];
        private CsvImportCheck.Ready? _planned;
        private bool _filling;

        public Sheet(FrameworkElement owner, JsonImport import, TableName table, string path)
        {
            _import = import;
            _form = new JsonImportForm(import.Columns, path);
            _dialog = new ContentDialog
            {
                RequestedTheme = owner.ActualTheme,
                Title = Strings.Format("ImportCsvTitle", table.Name),
                Content = Layout(),
                PrimaryButtonText = Strings.Get("ImportCsvAction"),
                CloseButtonText = Strings.Get("Cancel"),
                DefaultButton = ContentDialogButton.Primary,
                IsPrimaryButtonEnabled = false,
            };
            _dialog.PrimaryButtonClick += OnImport;
        }

        public async Task<CsvImportCheck.Ready?> ShowAsync(FrameworkElement owner)
        {
            Read();
            var shown = await WindowDialogs.ShowAsync(_dialog, owner).ConfigureAwait(true);
            await Task.WhenAll(_pending).ConfigureAwait(true);
            return shown == ContentDialogResult.Primary ? _planned : null;
        }

        private StackPanel Layout()
        {
            var root = new StackPanel { Spacing = 12 };
            root.Children.Add(ImportCsvDialog.Named(
                new TextBlock
                {
                    Text = Strings.Format("ImportCsvFile", _form.FileName),
                    TextWrapping = TextWrapping.Wrap,
                },
                "ImportJsonFile"));

            _format.Header = Strings.Get("ImportJsonFormat");
            foreach (var format in _formats)
            {
                _format.Items.Add(Strings.Get("ImportJsonFormat" + format));
            }

            _format.SelectedIndex = Array.IndexOf(_formats, _form.Format);
            ImportCsvDialog.Named(_format, "ImportJsonFormat", Strings.Get("ImportJsonFormat"));
            _format.SelectionChanged += (_, _) => Read();
            root.Children.Add(_format);

            root.Children.Add(ImportCsvDialog.Named(_summary, "ImportJsonSummary"));
            root.Children.Add(ImportCsvDialog.Named(_message, "ImportJsonMessage"));
            root.Children.Add(ImportCsvDialog.Named(
                new TextBlock
                {
                    Text = Strings.Get("ImportCsvColumns"),
                    Style = (Style)Application.Current.Resources["BodyStrongTextBlockStyle"],
                },
                "ImportJsonColumns"));

            var list = new StackPanel { Spacing = 12, Padding = new Thickness(0, 0, ScrollBarGutter, 0) };
            for (var column = 0; column < _form.Columns.Count; column++)
            {
                list.Children.Add(Row(column));
            }

            root.Children.Add(ImportCsvDialog.Named(
                new ScrollViewer { Content = list, MaxHeight = MappingHeight },
                "ImportJsonMapping",
                Strings.Get("ImportCsvColumns")));
            return root;
        }

        private Grid Row(int column)
        {
            var info = _form.Columns[column];
            var id = column.ToString(CultureInfo.InvariantCulture);
            var row = new Grid { ColumnSpacing = 12 };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var text = new StackPanel();
            text.Children.Add(ImportCsvDialog.Named(
                new TextBlock { Text = info.Name, TextTrimming = TextTrimming.CharacterEllipsis },
                "ImportJsonColumn" + id));
            text.Children.Add(ImportCsvDialog.Named(
                new TextBlock { Text = info.TypeName, Style = ImportCsvDialog.Caption, TextTrimming = TextTrimming.CharacterEllipsis },
                "ImportJsonType" + id));
            var note = ImportCsvDialog.Named(
                new TextBlock { Style = ImportCsvDialog.Caption, TextWrapping = TextWrapping.Wrap },
                "ImportJsonNote" + id);
            text.Children.Add(note);
            row.Children.Add(text);

            var fields = ImportCsvDialog.Named(
                new ComboBox { Width = FieldWidth, VerticalAlignment = VerticalAlignment.Center },
                "ImportJsonField" + id,
                info.Name);
            fields.SelectionChanged += (_, _) =>
            {
                if (_filling)
                {
                    return;
                }

                _form.Choose(column, fields.SelectedIndex);
                _message.IsOpen = false;
                Redraw();
            };
            Grid.SetColumn(fields, 1);
            row.Children.Add(fields);
            _rows.Add((fields, note));
            return row;
        }

        private void Read()
        {
            var read = _form.Read(_formats[Math.Max(0, _format.SelectedIndex)]);
            _message.IsOpen = false;
            Redraw();
            _pending.RemoveAll(task => task.IsCompleted);
            _pending.Add(ReadAsync(read, _form.Format));
        }

        private async Task ReadAsync(int read, JsonImportFormat format)
        {
            try
            {
                var preview = await _import.PreviewAsync(_form.FilePath, format).ConfigureAwait(true);
                if (_form.Show(read, preview, _import.SuggestMapping(preview.Headers)))
                {
                    Fill();
                }
            }
            catch (TableProException exception)
            {
                if (_form.Fail(read, exception.Error))
                {
                    Fill();
                }
            }
        }

        private void Fill()
        {
            List<string> choices = [Strings.Get("ImportCsvSkip"), .. _form.Fields.Select(FieldText)];
            _filling = true;
            try
            {
                for (var column = 0; column < _rows.Count; column++)
                {
                    var fields = _rows[column].Fields;
                    fields.ItemsSource = choices;
                    fields.SelectedIndex = _form.Choice(column);
                }
            }
            finally
            {
                _filling = false;
            }

            if (_form.ReadError is { } error)
            {
                ShowMessage(Strings.Error(error));
            }

            Redraw();
        }

        private void Redraw()
        {
            var editable = !_form.IsPlanning;
            for (var column = 0; column < _rows.Count; column++)
            {
                var (fields, note) = _rows[column];
                var line = _form.Line(column);
                fields.IsEnabled = editable && !line.Column.ServerFilled;
                note.Text = NoteText(line);
            }

            _format.IsEnabled = editable;
            _summary.Text = _form.IsPlanning ? Strings.Get("ImportCsvPlanning") : _form.State switch
            {
                CsvImportState.Reading => Strings.Get("ImportCsvReading"),
                CsvImportState.NoRows => Strings.Get("ImportCsvNoRows"),
                CsvImportState.NothingMapped => Strings.Get("ImportCsvNothingMapped"),
                CsvImportState.Ready when _form.Summary is { } summary => SummaryText(summary),
                _ => string.Empty,
            };
            _summary.Visibility = _summary.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            _dialog.IsPrimaryButtonEnabled = _form.CanImport;
        }

        private async void OnImport(ContentDialog sender, ContentDialogButtonClickEventArgs args)
        {
            var deferral = args.GetDeferral();
            try
            {
                var planning = PlanAsync();
                _pending.Add(planning);
                args.Cancel = !await planning.ConfigureAwait(true);
            }
            finally
            {
                deferral.Complete();
            }
        }

        private async Task<bool> PlanAsync()
        {
            if (!_form.CanImport)
            {
                return false;
            }

            _form.IsPlanning = true;
            _message.IsOpen = false;
            Redraw();
            try
            {
                switch (await _import.PlanAsync(_form.FilePath, _form.Format, _form.Mapping).ConfigureAwait(true))
                {
                    case CsvImportCheck.Ready { Gate: SaveGate.Refuse }:
                        ShowMessage(Strings.Get("Error_edit_read_only_connection"));
                        return false;
                    case CsvImportCheck.Ready ready:
                        _planned = ready;
                        return true;
                    case CsvImportCheck.RowRefused refused:
                        ShowMessage(FaultText(refused.Fault));
                        return false;
                    default:
                        ShowMessage(Strings.Get("ImportCsvNoRows"));
                        return false;
                }
            }
            catch (TableProException exception)
            {
                ShowMessage(Strings.Error(exception.Error));
                return false;
            }
            finally
            {
                _form.IsPlanning = false;
                Redraw();
            }
        }

        private void ShowMessage(string text)
        {
            _message.Message = text;
            AutomationProperties.SetName(_message, text);
            _message.IsOpen = false;
            _message.IsOpen = true;
        }

        private static string FieldText(CsvField field)
        {
            var label = field.Header ?? Strings.Format("ImportCsvFieldNumber", field.Index + 1);
            return field.Sample is { } sample ? Strings.Format("ImportCsvFieldSample", label, sample) : label;
        }

        private static string NoteText(JsonColumnLine line) => line.Note switch
        {
            CsvColumnNote.ServerFilled => Strings.Get("ImportCsvServerFilled"),
            CsvColumnNote.UsesDefault => Strings.Get("ImportCsvUsesDefault"),
            CsvColumnNote.LeftOut => Strings.Get("ImportCsvLeftOut"),
            _ when line.Samples.Count == 0 => Strings.Get("ImportCsvNoValues"),
            _ => string.Join(" · ", line.Samples.Select(SampleText)),
        };

        private static string SampleText(CsvSample sample) => sample.Kind switch
        {
            CsvSampleKind.Null => Strings.Get("GridMenuNull"),
            CsvSampleKind.Default => Strings.Get("ImportCsvSampleDefault"),
            CsvSampleKind.Empty => Strings.Get("ImportCsvSampleEmpty"),
            _ => sample.Text,
        };

        private static string SummaryText(JsonPreviewSummary summary)
        {
            var fields = Strings.Plural("ImportCsvFields", summary.Fields, summary.Fields);
            var rows = Strings.Plural("ImportCsvRows", summary.Rows, summary.Rows);
            return Strings.Format(summary.Truncated ? "ImportCsvSummaryTruncated" : "ImportCsvSummary", fields, rows);
        }

        private static string FaultText(CsvRowFault fault)
        {
            var reason = Strings.Get("Error_" + fault.Reason.Replace('.', '_'));
            return Strings.Format(
                "ImportCsvRowFault",
                fault.Line,
                fault.Column,
                CsvImportForm.Clip(fault.Text),
                reason.Length > 0 ? reason : Strings.Get("ImportCsvRowFaultUnknown"));
        }
    }
}
