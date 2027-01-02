using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Imports an Excel .xlsx worksheet into an existing table, reusing ImportCsvDialog's confirmation and result wording.
internal static class ImportXlsxDialog
{
    private const double MappingHeight = 320;
    private const double FieldWidth = 220;
    private const double ScrollBarGutter = 16;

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

        XlsxImport import;
        try
        {
            import = await session.OpenXlsxImportAsync(table, cancellationToken).ConfigureAwait(true);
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
            IReadOnlyList<XlsxSheet> sheets;
            try
            {
                sheets = await import.ListSheetsAsync(path, cancellationToken).ConfigureAwait(true);
            }
            catch (TableProException exception)
            {
                return ImportCsvDialog.Ended(table, CsvImportReport.Refused(exception.Error));
            }
            catch (OperationCanceledException)
            {
                return null;
            }

            if (sheets.Count == 0)
            {
                return ImportCsvDialog.Ended(
                    table,
                    CsvImportReport.Refused(new CoreError("import.xlsx_no_sheets", ["import.xlsx_no_sheets"], Strings.Get("ImportXlsxNoSheets"), null, null)));
            }

            var dialog = new SheetDialog(owner, import, table, path, sheets);
            if (await dialog.ShowAsync(owner).ConfigureAwait(true) is not { } planned)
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
        picker.FileTypeFilter.Add(".xlsx");
        var result = await picker.PickSingleFileAsync();
        return result?.Path;
    }

    private sealed class SheetDialog
    {
        private readonly XlsxImport _import;
        private readonly CsvImportForm _form;
        private readonly IReadOnlyList<XlsxSheet> _sheets;
        private readonly ComboBox _sheetBox;
        private readonly CheckBox _hasHeader;
        private readonly TextBox _nullText;
        private readonly TextBlock _summary;
        private readonly InfoBar _message;
        private readonly ContentDialog _dialog;
        private readonly List<(ComboBox Fields, TextBlock Note)> _rows = [];
        private readonly List<Task> _pending = [];
        private CsvImportCheck.Ready? _planned;
        private bool _filling;

        public SheetDialog(
            FrameworkElement owner,
            XlsxImport import,
            TableName table,
            string path,
            IReadOnlyList<XlsxSheet> sheets)
        {
            _import = import;
            _form = new CsvImportForm(import.Columns, path);
            _sheets = sheets;

            _sheetBox = ImportCsvDialog.Named(new ComboBox { MinWidth = 180 }, "ImportXlsxSheet", Strings.Get("ImportXlsxSheet"));
            foreach (var sheet in sheets)
            {
                _sheetBox.Items.Add(sheet.Name);
            }

            _sheetBox.SelectedIndex = 0;
            _hasHeader = ImportCsvDialog.Named(
                new CheckBox { Content = Strings.Get("ImportCsvHasHeader"), IsChecked = true },
                "ImportXlsxHasHeader");
            _nullText = ImportCsvDialog.Named(
                new TextBox
                {
                    MinWidth = 120,
                    IsSpellCheckEnabled = false,
                    PlaceholderText = Strings.Get("ImportCsvNullTextPlaceholder"),
                },
                "ImportXlsxNullText",
                Strings.Get("ImportCsvNullText"));
            _summary = ImportCsvDialog.Named(
                new TextBlock { Style = ImportCsvDialog.Caption, TextWrapping = TextWrapping.Wrap },
                "ImportXlsxSummary");
            _message = ImportCsvDialog.Named(
                new InfoBar { IsClosable = false, Severity = InfoBarSeverity.Error },
                "ImportXlsxMessage");

            var list = new StackPanel { Spacing = 12, Padding = new Thickness(0, 0, ScrollBarGutter, 0) };
            for (var column = 0; column < _form.Columns.Count; column++)
            {
                list.Children.Add(BuildRow(column));
            }

            var options = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 12 };
            var sheetField = new StackPanel { Spacing = 2 };
            sheetField.Children.Add(new TextBlock { Text = Strings.Get("ImportXlsxSheet"), Style = ImportCsvDialog.Caption });
            sheetField.Children.Add(_sheetBox);
            options.Children.Add(sheetField);

            var nullField = new StackPanel { Spacing = 2 };
            nullField.Children.Add(new TextBlock { Text = Strings.Get("ImportCsvNullText"), Style = ImportCsvDialog.Caption });
            nullField.Children.Add(_nullText);
            options.Children.Add(nullField);

            var content = new StackPanel { Spacing = 10 };
            content.Children.Add(ImportCsvDialog.Named(
                new TextBlock
                {
                    Text = Strings.Format("ImportCsvFile", _form.FileName),
                    Style = ImportCsvDialog.Caption,
                    TextWrapping = TextWrapping.Wrap,
                },
                "ImportXlsxFile"));
            content.Children.Add(options);
            content.Children.Add(_hasHeader);
            content.Children.Add(_summary);
            content.Children.Add(_message);
            content.Children.Add(new TextBlock { Text = Strings.Get("ImportCsvColumns"), Style = ImportCsvDialog.Caption });
            content.Children.Add(ImportCsvDialog.Named(
                new ScrollViewer { Content = list, MaxHeight = MappingHeight },
                "ImportXlsxMapping",
                Strings.Get("ImportCsvColumns")));

            _dialog = new ContentDialog
            {
                RequestedTheme = owner.ActualTheme,
                Title = Strings.Format("ImportXlsxTitle", table.Name),
                Content = content,
                PrimaryButtonText = Strings.Get("ImportCsvAction"),
                CloseButtonText = Strings.Get("Cancel"),
                DefaultButton = ContentDialogButton.Primary,
                IsPrimaryButtonEnabled = false,
            };
            _dialog.Opened += (_, _) => StartRead();
            _dialog.PrimaryButtonClick += OnImport;
            _sheetBox.SelectionChanged += (_, _) => StartRead();
            _hasHeader.Checked += (_, _) => StartRead();
            _hasHeader.Unchecked += (_, _) => StartRead();
            _nullText.TextChanged += (_, _) =>
            {
                _form.SetNullText(_nullText.Text);
                _message.IsOpen = false;
                Redraw();
            };
        }

        public async Task<CsvImportCheck.Ready?> ShowAsync(FrameworkElement owner)
        {
            var result = await WindowDialogs.ShowAsync(_dialog, owner).ConfigureAwait(true);
            await Task.WhenAll(_pending).ConfigureAwait(true);
            return result == ContentDialogResult.Primary ? _planned : null;
        }

        private XlsxOptions CurrentOptions => new(
            Math.Clamp(_sheetBox.SelectedIndex, 0, Math.Max(0, _sheets.Count - 1)),
            _hasHeader.IsChecked == true,
            _nullText.Text);

        private Grid BuildRow(int column)
        {
            var info = _form.Columns[column];
            var id = column.ToString(CultureInfo.InvariantCulture);
            var row = new Grid { ColumnSpacing = 12 };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var text = new StackPanel();
            text.Children.Add(ImportCsvDialog.Named(
                new TextBlock { Text = info.Name, TextTrimming = TextTrimming.CharacterEllipsis },
                "ImportXlsxColumn" + id));
            text.Children.Add(ImportCsvDialog.Named(
                new TextBlock { Text = info.TypeName, Style = ImportCsvDialog.Caption, TextTrimming = TextTrimming.CharacterEllipsis },
                "ImportXlsxType" + id));
            var note = ImportCsvDialog.Named(
                new TextBlock { Style = ImportCsvDialog.Caption, TextWrapping = TextWrapping.Wrap },
                "ImportXlsxNote" + id);
            text.Children.Add(note);
            row.Children.Add(text);

            var fields = ImportCsvDialog.Named(
                new ComboBox { Width = FieldWidth, VerticalAlignment = VerticalAlignment.Center },
                "ImportXlsxField" + id,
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

        private void StartRead()
        {
            var read = _form.Read(CsvDelimiter.Comma, _hasHeader.IsChecked == true);
            _message.IsOpen = false;
            Redraw();
            _pending.RemoveAll(task => task.IsCompleted);
            _pending.Add(ReadAsync(read, CurrentOptions));
        }

        private async Task ReadAsync(int read, XlsxOptions options)
        {
            try
            {
                var preview = await _import.PreviewAsync(_form.FilePath, options).ConfigureAwait(true);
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
            List<string> choices = [Strings.Get("ImportCsvSkip"), .. _form.Fields.Select(ImportCsvDialog.FieldText)];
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
                note.Text = ImportCsvDialog.NoteText(line);
            }

            _sheetBox.IsEnabled = editable;
            _hasHeader.IsEnabled = editable;
            _nullText.IsEnabled = editable;
            _summary.Text = _form.IsPlanning ? Strings.Get("ImportCsvPlanning") : _form.State switch
            {
                CsvImportState.Reading => Strings.Get("ImportCsvReading"),
                CsvImportState.NoRows => Strings.Get("ImportCsvNoRows"),
                CsvImportState.NothingMapped => Strings.Get("ImportCsvNothingMapped"),
                CsvImportState.Ready when _form.Summary is { } summary => ImportCsvDialog.SummaryText(summary),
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
                switch (await _import.PlanAsync(_form.FilePath, CurrentOptions, _form.Mapping).ConfigureAwait(true))
                {
                    case CsvImportCheck.Ready { Gate: SaveGate.Refuse }:
                        ShowMessage(Strings.Get("Error_edit_read_only_connection"));
                        return false;
                    case CsvImportCheck.Ready ready:
                        _planned = ready;
                        return true;
                    case CsvImportCheck.Empty:
                        ShowMessage(Strings.Get("ImportCsvNoRows"));
                        return false;
                    case CsvImportCheck.RowRefused refused:
                        ShowMessage(ImportCsvDialog.FaultText(refused.Fault));
                        return false;
                    default:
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
    }
}
