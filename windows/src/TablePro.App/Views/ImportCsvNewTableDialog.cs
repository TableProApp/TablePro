using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

internal sealed record CsvNewTableResult(CsvNewTableOutcome? Outcome, string Message, bool TableCreated, bool Succeeded);

// Imports a CSV/TSV file into a brand-new table with dialect-inferred column types and Safe Mode review.
internal static class ImportCsvNewTableDialog
{
    private const double ColumnsHeight = 300;
    private const double ScrollBarGutter = 16;

    private static readonly CsvDelimiter[] _delimiters =
        [CsvDelimiter.Comma, CsvDelimiter.Semicolon, CsvDelimiter.Tab, CsvDelimiter.Pipe];

    private static readonly string[] _extensions = [".csv", ".tsv", ".txt"];

    public static async Task<CsvNewTableResult?> RunAsync(
        FrameworkElement owner,
        DatabaseSession session,
        string? schema,
        Action<long, string>? importing = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(session);
        if (WindowDialogs.IsOpen(owner.XamlRoot))
        {
            return null;
        }

        if (session.IsReadOnly)
        {
            return new CsvNewTableResult(
                null,
                Strings.Get("Error_edit_read_only_connection"),
                TableCreated: false,
                Succeeded: false);
        }

        if (await PickFileAsync(owner).ConfigureAwait(true) is not { } path)
        {
            return null;
        }

        CsvNewTableImport import;
        try
        {
            import = session.OpenCsvNewTableImport();
        }
        catch (TableProException exception)
        {
            return new CsvNewTableResult(null, Strings.Error(exception.Error), TableCreated: false, Succeeded: false);
        }

        using (import)
        {
            var sheet = new Sheet(owner, import, path, schema);
            if (await sheet.ShowAsync(owner).ConfigureAwait(true) is not { } planned)
            {
                return null;
            }

            var tableName = sheet.TableName;
            var confirmed = planned.Gate == SaveGate.Run;
            if (planned.Gate == SaveGate.Confirm)
            {
                if (!await ConfirmAsync(owner, session.Name, tableName, planned).ConfigureAwait(true))
                {
                    return null;
                }

                confirmed = true;
            }

            importing?.Invoke(planned.Rows, tableName);
            try
            {
                var outcome = await import.RunAsync(planned, confirmed, cancellationToken).ConfigureAwait(true);
                return Describe(tableName, outcome);
            }
            catch (TableProException exception)
            {
                return new CsvNewTableResult(null, Strings.Error(exception.Error), TableCreated: false, Succeeded: false);
            }
            catch (OperationCanceledException)
            {
                return new CsvNewTableResult(null, Strings.Get("ImportCsvStopped"), TableCreated: false, Succeeded: false);
            }
        }
    }

    private static CsvNewTableResult Describe(string tableName, CsvNewTableOutcome outcome) => outcome switch
    {
        CsvNewTableOutcome.Imported imported => new CsvNewTableResult(
            outcome,
            Strings.Plural("ImportCsvDone", imported.Rows, imported.Rows, tableName),
            imported.TableCreated,
            Succeeded: true),
        CsvNewTableOutcome.RolledBack rolledBack when rolledBack.TableCreated => new CsvNewTableResult(
            outcome,
            Strings.Sentences(
                Strings.Format("ImportNewTableCreatedRowsFailed", tableName),
                Strings.Error(rolledBack.Error)),
            TableCreated: true,
            Succeeded: false),
        CsvNewTableOutcome.RolledBack rolledBack => new CsvNewTableResult(
            outcome,
            Strings.Sentences(Strings.Get("ImportCsvNotWritten"), Strings.Error(rolledBack.Error)),
            TableCreated: false,
            Succeeded: false),
        CsvNewTableOutcome.Unknown unknown when unknown.TableCreated => new CsvNewTableResult(
            outcome,
            Strings.Sentences(
                Strings.Format("ImportNewTableCreatedRowsUnknown", tableName),
                Strings.Error(unknown.Error)),
            TableCreated: true,
            Succeeded: false),
        CsvNewTableOutcome.Unknown unknown => new CsvNewTableResult(
            outcome,
            Strings.Sentences(Strings.Get("ImportCsvUnknown"), Strings.Error(unknown.Error)),
            TableCreated: false,
            Succeeded: false),
        _ => new CsvNewTableResult(outcome, Strings.Get("ImportCsvUnknown"), TableCreated: false, Succeeded: false),
    };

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

    private static async Task<bool> ConfirmAsync(
        FrameworkElement owner, string connection, string tableName, CsvNewTableCheck.Ready planned)
    {
        var review = CsvImportForm.Review(planned.Statements);
        var count = planned.Statements.Count;
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(new TextBlock
        {
            Text = Strings.Format("SaveReviewRunsOn", connection),
            TextWrapping = TextWrapping.Wrap,
        });
        var counted = Strings.Plural("ImportCsvReview", count, count);
        if (review.Shown != count)
        {
            counted = Strings.Sentences(counted, Strings.Plural("ImportCsvReviewShown", review.Shown, review.Shown));
        }

        content.Children.Add(new TextBlock { Text = counted, TextWrapping = TextWrapping.Wrap });
        content.Children.Add(new TextBlock
        {
            Text = review.Text,
            FontFamily = new FontFamily("Cascadia Mono, Consolas, Courier New"),
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = true,
        });
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = Strings.Format("ImportNewTableReviewTitle", tableName),
            Content = new ScrollViewer { Content = content, MaxHeight = 480 },
            PrimaryButtonText = Strings.Get("ImportNewTableAction"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    private sealed class Sheet
    {
        private readonly CsvNewTableImport _import;
        private readonly CsvNewTableForm _form;
        private readonly ContentDialog _dialog;
        private readonly TextBox _tableName = new() { IsSpellCheckEnabled = false };
        private readonly ComboBox _delimiter = new() { MinWidth = 140 };
        private readonly CheckBox _header = new() { IsChecked = true };
        private readonly TextBox _nullText = new() { MinWidth = 160, IsSpellCheckEnabled = false };
        private readonly TextBlock _summary = new() { TextWrapping = TextWrapping.Wrap };
        private readonly InfoBar _message = new() { IsClosable = false, Severity = InfoBarSeverity.Error };
        private readonly StackPanel _columnsPanel = new() { Spacing = 8, Padding = new Thickness(0, 0, ScrollBarGutter, 0) };
        private readonly List<(CsvNewTableColumnDraft Col, ComboBox TypeBox)> _typeBoxes = [];
        private readonly List<Task> _pending = [];
        private CsvNewTableCheck.Ready? _planned;

        public Sheet(FrameworkElement owner, CsvNewTableImport import, string path, string? schema)
        {
            _import = import;
            _form = new CsvNewTableForm(path, schema);
            _dialog = new ContentDialog
            {
                RequestedTheme = owner.ActualTheme,
                Title = Strings.Get("ImportNewTableTitle"),
                Content = Layout(),
                PrimaryButtonText = Strings.Get("ImportNewTableAction"),
                CloseButtonText = Strings.Get("Cancel"),
                DefaultButton = ContentDialogButton.Primary,
                IsPrimaryButtonEnabled = false,
            };
            _dialog.PrimaryButtonClick += OnImport;
        }

        public string TableName => _form.TableName.Trim();

        public async Task<CsvNewTableCheck.Ready?> ShowAsync(FrameworkElement owner)
        {
            Read();
            var shown = await WindowDialogs.ShowAsync(_dialog, owner).ConfigureAwait(true);
            await Task.WhenAll(_pending).ConfigureAwait(true);
            return shown == ContentDialogResult.Primary ? _planned : null;
        }

        private StackPanel Layout()
        {
            var root = new StackPanel { Spacing = 12, MinWidth = 520 };
            root.Children.Add(new TextBlock
            {
                Text = Strings.Format("ImportCsvFile", _form.FileName),
                TextWrapping = TextWrapping.Wrap,
            });

            _tableName.Header = Strings.Get("ImportNewTableName");
            _tableName.Text = _form.TableName;
            AutomationProperties.SetAutomationId(_tableName, "ImportNewTableName");
            _tableName.TextChanged += (_, _) =>
            {
                _form.TableName = _tableName.Text;
                UpdateState();
            };
            root.Children.Add(_tableName);

            _delimiter.Header = Strings.Get("ImportCsvDelimiter");
            foreach (var delimiter in _delimiters)
            {
                _delimiter.Items.Add(Strings.Get("ImportCsvDelimiter" + delimiter));
            }

            _delimiter.SelectedIndex = Array.IndexOf(_delimiters, _form.Options.Delimiter);
            _delimiter.SelectionChanged += (_, _) => Read();

            _nullText.Header = Strings.Get("ImportCsvNullText");
            _nullText.PlaceholderText = Strings.Get("ImportCsvNullTextPlaceholder");
            _nullText.TextChanged += (_, _) => _form.SetNullText(_nullText.Text);

            var options = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 12 };
            options.Children.Add(_delimiter);
            options.Children.Add(_nullText);
            root.Children.Add(options);

            _header.Content = Strings.Get("ImportCsvHasHeader");
            _header.Checked += (_, _) => Read();
            _header.Unchecked += (_, _) => Read();
            root.Children.Add(_header);

            root.Children.Add(_summary);
            root.Children.Add(_message);
            root.Children.Add(new ScrollViewer { Content = _columnsPanel, MaxHeight = ColumnsHeight });
            return root;
        }

        private void Read()
        {
            var read = _form.Read(_delimiters[Math.Max(0, _delimiter.SelectedIndex)], _header.IsChecked == true);
            _message.IsOpen = false;
            UpdateState();
            _pending.RemoveAll(task => task.IsCompleted);
            _pending.Add(ReadAsync(read, _form.Options));
        }

        private async Task ReadAsync(int read, CsvOptions options)
        {
            try
            {
                var preview = await _import.PreviewAsync(_form.FilePath, options).ConfigureAwait(true);
                if (_form.Show(read, preview))
                {
                    RebuildColumns();
                    UpdateState();
                }
            }
            catch (TableProException exception)
            {
                if (_form.Fail(read, exception.Error))
                {
                    RebuildColumns();
                    ShowMessage(Strings.Error(exception.Error));
                    UpdateState();
                }
            }
        }

        private void RebuildColumns()
        {
            _columnsPanel.Children.Clear();
            _typeBoxes.Clear();
            var suggestions = _form.TypeSuggestions;
            for (var index = 0; index < _form.Columns.Count; index++)
            {
                var col = _form.Columns[index];
                var id = index.ToString(CultureInfo.InvariantCulture);
                var row = new Grid { ColumnSpacing = 8 };
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(140) });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

                var include = new CheckBox { IsChecked = col.Include, MinWidth = 0, VerticalAlignment = VerticalAlignment.Center };
                AutomationProperties.SetAutomationId(include, "ImportNewTableInclude" + id);
                AutomationProperties.SetName(include, col.Name);
                include.Checked += (_, _) => { col.Include = true; col.IncludeEdited = true; UpdateState(); };
                include.Unchecked += (_, _) => { col.Include = false; col.IncludeEdited = true; UpdateState(); };

                var nameBox = new TextBox { Text = col.Name, IsSpellCheckEnabled = false, VerticalAlignment = VerticalAlignment.Center };
                AutomationProperties.SetAutomationId(nameBox, "ImportNewTableColumn" + id);
                nameBox.TextChanged += (_, _) => { col.Name = nameBox.Text; col.NameEdited = true; UpdateState(); };

                var typeBox = new ComboBox
                {
                    IsEditable = true,
                    Text = col.TypeName,
                    HorizontalAlignment = HorizontalAlignment.Stretch,
                    VerticalAlignment = VerticalAlignment.Center,
                };
                foreach (var suggestion in suggestions)
                {
                    typeBox.Items.Add(suggestion);
                }

                AutomationProperties.SetAutomationId(typeBox, "ImportNewTableType" + id);
                typeBox.TextSubmitted += (_, args) => { col.TypeName = args.Text; col.TypeEdited = true; UpdateState(); };
                typeBox.LostFocus += (_, _) =>
                {
                    if (!string.Equals(col.TypeName, typeBox.Text, StringComparison.Ordinal))
                    {
                        col.TypeName = typeBox.Text;
                        col.TypeEdited = true;
                        UpdateState();
                    }
                };
                typeBox.SelectionChanged += (_, _) =>
                {
                    if (typeBox.SelectedItem is string chosen)
                    {
                        col.TypeName = chosen;
                        col.TypeEdited = true;
                        UpdateState();
                    }
                };
                _typeBoxes.Add((col, typeBox));

                var nullable = new CheckBox
                {
                    Content = Strings.Get("ImportNewTableNull"),
                    IsChecked = col.Nullable,
                    IsEnabled = !col.PrimaryKey,
                    MinWidth = 0,
                    VerticalAlignment = VerticalAlignment.Center,
                };
                nullable.Checked += (_, _) => { col.Nullable = true; col.NullableEdited = true; UpdateState(); };
                nullable.Unchecked += (_, _) => { col.Nullable = false; col.NullableEdited = true; UpdateState(); };

                var pk = new CheckBox
                {
                    Content = Strings.Get("ImportNewTablePk"),
                    IsChecked = col.PrimaryKey,
                    MinWidth = 0,
                    VerticalAlignment = VerticalAlignment.Center,
                };
                pk.Checked += (_, _) =>
                {
                    col.PrimaryKey = true;
                    col.PrimaryKeyEdited = true;
                    col.Nullable = false;
                    nullable.IsChecked = false;
                    nullable.IsEnabled = false;
                    UpdateState();
                };
                pk.Unchecked += (_, _) =>
                {
                    col.PrimaryKey = false;
                    col.PrimaryKeyEdited = true;
                    nullable.IsEnabled = true;
                    UpdateState();
                };

                row.Children.Add(include);
                Grid.SetColumn(nameBox, 1);
                row.Children.Add(nameBox);
                Grid.SetColumn(typeBox, 2);
                row.Children.Add(typeBox);
                Grid.SetColumn(nullable, 3);
                row.Children.Add(nullable);
                Grid.SetColumn(pk, 4);
                row.Children.Add(pk);
                _columnsPanel.Children.Add(row);
            }
        }

        private void UpdateState()
        {
            var editable = !_form.IsPlanning;
            _tableName.IsEnabled = editable;
            _delimiter.IsEnabled = editable;
            _header.IsEnabled = editable;
            _nullText.IsEnabled = editable;
            _columnsPanel.Opacity = editable ? 1 : 0.6;
            _summary.Text = _form.IsPlanning
                ? Strings.Get("ImportCsvPlanning")
                : _form.IsReading
                    ? Strings.Get("ImportCsvReading")
                    : _form.HasDuplicateColumnNames
                        ? Strings.Get("Error_import_duplicate_column")
                        : _form.HasBlankIncludedColumnName
                            ? Strings.Get("Error_import_column_name_empty")
                            : _form.Preview is { } preview
                                ? Strings.Format(
                                    preview.Truncated ? "ImportCsvSummaryTruncated" : "ImportCsvSummary",
                                    Strings.Plural("ImportCsvFields", _form.Columns.Count, _form.Columns.Count),
                                    Strings.Plural("ImportCsvRows", preview.Rows.Count, preview.Rows.Count))
                                : string.Empty;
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

        private void FlushTypeEdits()
        {
            foreach (var (col, typeBox) in _typeBoxes)
            {
                if (!string.Equals(col.TypeName, typeBox.Text, StringComparison.Ordinal))
                {
                    col.TypeName = typeBox.Text;
                    col.TypeEdited = true;
                }
            }
        }

        private async Task<bool> PlanAsync()
        {
            FlushTypeEdits();
            if (!_form.CanImport)
            {
                return false;
            }

            _form.IsPlanning = true;
            _message.IsOpen = false;
            UpdateState();
            try
            {
                var check = await _import
                    .PlanAsync(_form.FilePath, _form.Schema, _form.TableName, _form.Options, _form.IncludedSpecs())
                    .ConfigureAwait(true);
                switch (check)
                {
                    case CsvNewTableCheck.Ready { Gate: SaveGate.Refuse }:
                        ShowMessage(Strings.Get("Error_edit_read_only_connection"));
                        return false;
                    case CsvNewTableCheck.Ready ready:
                        _planned = ready;
                        return true;
                    case CsvNewTableCheck.RowRefused refused:
                        var reason = Strings.Get("Error_" + refused.Fault.Reason.Replace('.', '_'));
                        ShowMessage(Strings.Format(
                            "ImportCsvRowFault",
                            refused.Fault.Line,
                            refused.Fault.Column,
                            CsvImportForm.Clip(refused.Fault.Text),
                            reason.Length > 0 ? reason : Strings.Get("ImportCsvRowFaultUnknown")));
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
                UpdateState();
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
