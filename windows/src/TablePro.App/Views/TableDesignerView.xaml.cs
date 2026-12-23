using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Views;

// The editable structure of one table, or of a new one: a row per column with its fields in place, lists of indexes and
// foreign keys edited in dialogs, the table's options, and Save through the core's plan and Safe Mode
// (docs/decisions/0034-table-designer.md). The host picks the section and shows the CREATE script itself.
public sealed partial class TableDesignerView : UserControl, ITableDesignView
{
    // Name, Type, Nullable, Default, Primary key, Auto increment, Comment, Character set, Collation.
    private static readonly double[] Widths = [180, 170, 72, 160, 84, 104, 200, 140, 170];

    private readonly Dictionary<DesignColumn, ColumnRow> _rows = [];
    private readonly Func<FrameworkElement> _owner;
    private TableDesign? _design;
    private DesignReferences? _references;
    private Section _section;

    // Set while the view writes the design's values into its controls, so none reads back as an edit.
    private bool _showing;

    internal TableDesignerView(Func<FrameworkElement> owner)
    {
        InitializeComponent();
        _owner = owner;
        BuildHeader();
    }

    internal enum Section
    {
        Columns,
        Indexes,
        ForeignKeys,
        Options,
        Sql,
    }

    // A save landed: an existing table was read again, a new one was created.
    internal event EventHandler? Saved;

    // The draft or its save changed, which the tab's commands and close prompt read.
    internal event EventHandler? DesignChanged;

    internal TableDesign? Design => _design;

    internal TextBox? TextTarget => SqlText.Visibility == Visibility.Visible ? SqlText : null;

    internal void Attach(TableDesign design, DesignReferences references)
    {
        _design = design;
        _references = references;
        NameBox.Visibility = design.IsNewTable ? Visibility.Visible : Visibility.Collapsed;
        ShowDesign();
        _ = LoadCharacterSetsAsync(design);
    }

    internal void ShowSection(Section section)
    {
        _section = section;
        ColumnsPane.Visibility = Show(section == Section.Columns);
        IndexesPane.Visibility = Show(section == Section.Indexes);
        ForeignKeysPane.Visibility = Show(section == Section.ForeignKeys);
        OptionsPane.Visibility = Show(section == Section.Options);
        SqlText.Visibility = Show(section == Section.Sql);
        ShowSql();
    }

    internal void FocusContent()
    {
        if (NameBox.Visibility == Visibility.Visible && string.IsNullOrEmpty(NameBox.Text))
        {
            NameBox.Focus(FocusState.Programmatic);
            return;
        }

        Control target = _section switch
        {
            Section.Indexes => IndexList,
            Section.ForeignKeys => ForeignKeyList,
            Section.Options => TableCharacterSet,
            Section.Sql => SqlText,
            _ => ColumnList,
        };
        target.Focus(FocusState.Programmatic);
    }

    internal Task<bool> SaveAsync() => _design is { } design ? SaveDesignAsync(design) : Task.FromResult(false);

    internal Task DiscardAsync() => _design?.DiscardAsync() ?? Task.CompletedTask;

    internal Task PreviewAsync()
    {
        if (_design is not { } design)
        {
            return Task.CompletedTask;
        }

        var plan = design.PlanNow();
        var statements = plan.Statements.Select(sql => new PlannedStatement(sql, [])).ToList();
        var error = design.Failure is { } failure
            ? Strings.Error(failure)
            : plan.Blocked is { } blocked ? DesignText.Blocker(blocked) : null;
        return RowEditDialogs.ShowPreviewAsync(_owner(), statements, error);
    }

    public void ShowDesign()
    {
        if (_design is not { } design)
        {
            return;
        }

        _showing = true;
        try
        {
            if (design.IsNewTable && NameBox.Text != design.Name)
            {
                NameBox.Text = design.Name;
            }

            NameBox.IsEnabled = design.CanEdit;

            ShowColumns(design);
            ShowIndexes(design);
            ShowForeignKeys(design);
            ShowOptions(design);
            ShowSql();
            ShowFooter(design);
            if (design.Failure is { } failure)
            {
                FailureBar.Message = Strings.Error(failure);
                FailureBar.IsOpen = true;
            }
            else
            {
                FailureBar.IsOpen = false;
            }
        }
        finally
        {
            _showing = false;
        }

        DesignChanged?.Invoke(this, EventArgs.Empty);
    }

    // Every field turns off while a save runs, so nothing typed then is dropped unseen.
    public void ShowSaving(bool saving)
    {
        SavingRing.IsActive = saving;
        SavingRing.Visibility = Show(saving);
        ShowDesign();
    }

    public Task<bool> ConfirmSaveAsync(DesignerPlan plan) => DesignDialogs.ConfirmSaveAsync(_owner(), Title(), plan);

    public Task ShowBlockedAsync(SaveBlocker blocker) =>
        DesignDialogs.ShowMessageAsync(_owner(), Strings.Get("DesignCannotSaveTitle"), DesignText.Blocker(blocker));

    public Task ShowRefusedAsync() =>
        DesignDialogs.ShowMessageAsync(_owner(), Strings.Get("DesignCannotSaveTitle"), Strings.Get("EditLockReadOnly"));

    public Task ShowSaveWaitsAsync() =>
        DesignDialogs.ShowMessageAsync(_owner(), Strings.Get("DesignCannotSaveTitle"), Strings.Get("DesignSaveWaits"));

    // A guard that found the table changed since it was read says so in the designer's words.
    public Task ShowSaveFailedAsync(CoreError failure, bool incomplete)
    {
        var message = failure.Codes.Contains(TableDesign.TableChangedCode)
            ? Strings.Get("DesignTableChanged")
            : Strings.Error(failure);
        return RowEditDialogs.ShowSaveFailedAsync(_owner(), message, incomplete, "DesignSaveUnknown");
    }

    public Task<bool> ConfirmDiscardAsync() => RowEditDialogs.ConfirmDiscardAsync(_owner());

    public Task<SaveBeforeClose> AskSaveBeforeRefreshAsync(bool offerSave) =>
        RowEditDialogs.AskSaveBeforeReloadAsync(_owner(), Title(), Strings.Get("SaveBeforeStructureRefresh"), offerSave);

    private static Visibility Show(bool shown) => shown ? Visibility.Visible : Visibility.Collapsed;

    private string Title() => _design is { } design && design.Name.Trim().Length > 0
        ? design.Name.Trim()
        : Strings.Get("NewTableTabTitle");

    private async Task<bool> SaveDesignAsync(TableDesign design)
    {
        var saved = await design.SaveAsync().ConfigureAwait(true);
        if (saved)
        {
            Saved?.Invoke(this, EventArgs.Empty);
        }

        return saved;
    }

    private static async Task LoadCharacterSetsAsync(TableDesign design)
    {
        try
        {
            await design.LoadCharacterSetsAsync(CancellationToken.None).ConfigureAwait(true);
        }
        catch (Exception exception) when (exception is ObjectDisposedException or OperationCanceledException)
        {
            // The tab closed while the list was read, so there is nothing left to show it in.
        }
    }

    private void BuildHeader()
    {
        string[] names =
        [
            "StructureHeaderName",
            "StructureHeaderType",
            "StructureHeaderNullable",
            "StructureHeaderDefault",
            "StructureHeaderPrimaryKey",
            "StructureHeaderAutoIncrement",
            "StructureHeaderComment",
            "DesignHeaderCharacterSet",
            "DesignHeaderCollation",
        ];
        // The mark's strip and the row's buttons take the same room as in each row.
        ColumnHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(ColumnRow.MarkWidth) });
        for (var index = 0; index < names.Length; index++)
        {
            ColumnHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Widths[index]) });
            var text = new TextBlock { Text = Strings.Get(names[index]), Style = (Style)Resources["DesignHeaderText"] };
            Grid.SetColumn(text, index + 1);
            ColumnHeader.Children.Add(text);
        }

        ColumnHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
    }

    private void ShowColumns(TableDesign design)
    {
        var abilities = design.Abilities;
        var collations = abilities.ColumnCollations;
        var comments = abilities.ColumnComments;
        // Header cells for the fields the engine has.
        foreach (var child in ColumnHeader.Children.OfType<TextBlock>())
        {
            var column = Grid.GetColumn(child);
            child.Visibility = column switch
            {
                7 => Show(comments),
                8 or 9 => Show(collations),
                _ => Visibility.Visible,
            };
        }

        foreach (var gone in _rows.Keys.Where(column => !design.Columns.Contains(column)).ToList())
        {
            ColumnList.Items.Remove(_rows[gone].Item);
            _rows.Remove(gone);
        }

        for (var index = 0; index < design.Columns.Count; index++)
        {
            var column = design.Columns[index];
            if (!_rows.TryGetValue(column, out var row))
            {
                row = new ColumnRow(this, column);
                _rows[column] = row;
            }

            var at = ColumnList.Items.IndexOf(row.Item);
            Control? focused = null;
            if (at != index)
            {
                focused = row.FocusedPart;
                if (at >= 0)
                {
                    ColumnList.Items.RemoveAt(at);
                }

                ColumnList.Items.Insert(index, row.Item);
            }

            row.Show(design, index);
            // A moved row leaves the tree for a moment, so its focus is given back, to the row where the part went off.
            if (focused is not null)
            {
                ColumnList.SelectedItem = row.Item;
                if (!focused.IsEnabled || !focused.Focus(FocusState.Programmatic))
                {
                    row.Item.Focus(FocusState.Programmatic);
                }
            }
        }

        AddColumnButton.IsEnabled = design.CanEdit && abilities.AddColumn;
    }

    private void ShowIndexes(TableDesign design)
    {
        Rebuild(IndexList, design.Indexes.Select(index => DesignRows.Index(this, design, index)));

        NoIndexesText.Visibility = Show(design.Indexes.Count == 0);
        AddIndexButton.IsEnabled = design.CanEdit && design.Abilities.AddIndex && design.ColumnNames().Count > 0;
        AddIndexButton.Visibility = Show(design.Abilities.AddIndex);
    }

    private void ShowForeignKeys(TableDesign design)
    {
        Rebuild(ForeignKeyList, design.ForeignKeys.Select(key => DesignRows.ForeignKey(this, design, key)));

        NoForeignKeysText.Visibility = Show(design.ForeignKeys.Count == 0);
        AddForeignKeyButton.IsEnabled = design.CanEdit && design.Abilities.AddForeignKey && design.ColumnNames().Count > 0;
        AddForeignKeyButton.Visibility = Show(design.Abilities.AddForeignKey);
    }

    // The rows are made again on each change, so focus inside the list goes back to the row in the same place.
    private static void Rebuild(ListView list, IEnumerable<ListViewItem> rows)
    {
        var focused = FocusedRow(list);
        list.Items.Clear();
        foreach (var row in rows)
        {
            list.Items.Add(row);
        }

        if (focused >= 0 && list.Items.Count > 0)
        {
            var item = (ListViewItem)list.Items[Math.Min(focused, list.Items.Count - 1)];
            list.SelectedItem = item;
            item.Focus(FocusState.Programmatic);
        }
    }

    private static int FocusedRow(ListView list)
    {
        if (list.XamlRoot is null)
        {
            return -1;
        }

        for (var element = FocusManager.GetFocusedElement(list.XamlRoot) as DependencyObject;
            element is not null;
            element = VisualTreeHelper.GetParent(element))
        {
            if (element is ListViewItem item)
            {
                return list.Items.IndexOf(item);
            }
        }

        return -1;
    }

    // The row the key came from, which a click on one of its fields leaves unselected; else the selected row.
    private DesignColumn? ColumnAt(object? source)
    {
        for (var element = source as DependencyObject; element is not null; element = VisualTreeHelper.GetParent(element))
        {
            if (element is ListViewItem item)
            {
                return _rows.FirstOrDefault(pair => ReferenceEquals(pair.Value.Item, item)).Key;
            }
        }

        return ColumnList.SelectedItem is ListViewItem selected
            ? _rows.FirstOrDefault(pair => ReferenceEquals(pair.Value.Item, selected)).Key
            : null;
    }

    private void ShowOptions(TableDesign design)
    {
        if (design.Options is not { } options || !design.Abilities.TableOptions)
        {
            return;
        }

        var sets = design.CharacterSets;
        Fill(TableCharacterSet, sets.Select(set => set.Name).ToList(), options.CharacterSet, null);
        Fill(TableCollation, design.Collations(options.CharacterSet), options.Collation, null);
        TableCharacterSet.IsEnabled = design.CanEdit && sets.Count > 0;
        TableCollation.IsEnabled = design.CanEdit && sets.Count > 0;
        ConvertColumns.IsChecked = options.ConvertsColumns;
        ConvertColumns.IsEnabled = design.CanEdit;
        var maximum = design.Abilities.NextAutoIncrementMaximum;
        NextAutoIncrementMark.Visibility = Show(maximum is not null);
        if (NextAutoIncrement.Text != design.NextAutoIncrementText)
        {
            NextAutoIncrement.Text = design.NextAutoIncrementText;
        }

        NextAutoIncrement.IsEnabled = design.CanEdit;
        var invalid = design.Plan.Blocked is SaveBlocker.InvalidNextAutoIncrement next
            ? Strings.Format("DesignNextAutoIncrementRange", next.Maximum)
            : null;
        MarkInvalidBox(NextAutoIncrementMark, NextAutoIncrement, invalid);
    }

    // The CREATE script of a new table, or the statements an existing table's draft would run.
    private void ShowSql()
    {
        if (_section != Section.Sql || _design is not { } design)
        {
            return;
        }

        var plan = design.Plan;
        SqlText.Text = plan.Blocked is { } blocked
            ? DesignText.Blocker(blocked)
            : string.Join("\n\n", plan.Statements.Select(statement => statement + ";"));
    }

    private void ShowFooter(TableDesign design)
    {
        PendingText.Text = design.SaveWaits
            ? Strings.Get("DesignSaveWaitsShort")
            : design.PendingCount > 0
                ? Strings.Plural("DesignPendingCount", design.PendingCount, design.PendingCount)
                : string.Empty;
        SaveButton.IsEnabled = design.CanSave;
        DiscardButton.IsEnabled = design.CanDiscard;
        PreviewButton.IsEnabled = design.CanPreview;
    }

    // An empty first entry stands for no choice of the user's: the table's or server's own.
    internal static void Fill(ComboBox box, IReadOnlyList<string> names, string? selected, string? empty)
    {
        var items = new List<string>();
        if (empty is not null)
        {
            items.Add(empty);
        }

        items.AddRange(names);
        if (selected is not null && !items.Contains(selected))
        {
            items.Add(selected);
        }

        if (!box.Items.Cast<object>().Select(item => item as string).SequenceEqual(items))
        {
            box.Items.Clear();
            foreach (var item in items)
            {
                box.Items.Add(item);
            }
        }

        box.SelectedIndex = selected is null ? (empty is null ? -1 : 0) : items.IndexOf(selected);
    }

    private void OnNameChanged(object sender, TextChangedEventArgs e)
    {
        if (!_showing)
        {
            _design?.SetName(NameBox.Text);
        }
    }

    private void OnAddColumn(object sender, RoutedEventArgs e)
    {
        if (_design?.AddColumn() is { } column && _rows.TryGetValue(column, out var row))
        {
            ColumnList.SelectedItem = row.Item;
            ColumnList.ScrollIntoView(row.Item);
            row.FocusName();
        }
    }

    // Delete removes the selected column, Alt+Up and Alt+Down move it where the order reaches the server.
    private void OnColumnListKeyDown(object sender, KeyRoutedEventArgs e)
    {
        // A field being typed in keeps its own keys.
        if (_design is not { } design || e.OriginalSource is TextBox or AutoSuggestBox or ComboBox
            || ColumnAt(e.OriginalSource) is not { } column)
        {
            return;
        }

        var alt = (Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Menu)
            & Windows.UI.Core.CoreVirtualKeyStates.Down) != 0;

        switch (e.Key)
        {
            case VirtualKey.Delete:
                design.RemoveColumn(column);
                e.Handled = true;
                break;
            case VirtualKey.Up when alt:
                design.Move(column, -1);
                e.Handled = true;
                break;
            case VirtualKey.Down when alt:
                design.Move(column, 1);
                e.Handled = true;
                break;
        }
    }

    private async void OnAddIndex(object sender, RoutedEventArgs e)
    {
        if (_design is not { } design)
        {
            return;
        }

        if (await DesignDialogs.AskIndexAsync(_owner(), design, null).ConfigureAwait(true) is { } index)
        {
            design.AddIndex(index);
        }
    }

    internal async Task EditIndexAsync(DesignIndex index)
    {
        if (_design is not { } design || !design.CanEditIndex(index))
        {
            return;
        }

        if (await DesignDialogs.AskIndexAsync(_owner(), design, index).ConfigureAwait(true) is { } edited)
        {
            design.ReplaceIndex(index, edited);
        }
    }

    private async void OnAddForeignKey(object sender, RoutedEventArgs e)
    {
        if (_design is not { } design || _references is not { } references)
        {
            return;
        }

        if (await DesignDialogs.AskForeignKeyAsync(_owner(), design, references, null).ConfigureAwait(true) is { } key)
        {
            design.AddForeignKey(key);
        }
    }

    internal async Task EditForeignKeyAsync(DesignForeignKey key)
    {
        if (_design is not { } design || _references is not { } references || !design.CanEditForeignKey(key))
        {
            return;
        }

        if (await DesignDialogs.AskForeignKeyAsync(_owner(), design, references, key).ConfigureAwait(true) is { } edited)
        {
            design.ReplaceForeignKey(key, edited);
        }
    }

    private void OnTableCharacterSetChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_showing && TableCharacterSet.SelectedItem is string name)
        {
            _design?.SetTableCharacterSet(name);
        }
    }

    private void OnTableCollationChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_showing && TableCollation.SelectedItem is string name)
        {
            _design?.SetTableCollation(name);
        }
    }

    private void OnConvertColumns(object sender, RoutedEventArgs e) =>
        _design?.SetConvertsColumns(ConvertColumns.IsChecked == true);

    private void OnNextAutoIncrementChanged(object sender, TextChangedEventArgs e)
    {
        if (!_showing)
        {
            _design?.SetNextAutoIncrement(NextAutoIncrement.Text);
        }
    }

    private async void OnSave(object sender, RoutedEventArgs e) => await SaveAsync().ConfigureAwait(true);

    private async void OnDiscard(object sender, RoutedEventArgs e) => await DiscardAsync().ConfigureAwait(true);

    private async void OnPreview(object sender, RoutedEventArgs e) => await PreviewAsync().ConfigureAwait(true);

    internal Style MarkStyle(DesignMark mark) => (Style)Resources[mark switch
    {
        DesignMark.Added => "DesignMarkAdded",
        DesignMark.Changed => "DesignMarkChanged",
        DesignMark.Removed => "DesignMarkRemoved",
        _ => "DesignMarkNone",
    }];

    internal Style BoxStyle(bool invalid) => (Style)Resources[invalid ? "DesignInvalidBox" : "DesignValidBox"];

    // One column's fields, kept across edits so a field being typed in keeps its caret.
    private sealed class ColumnRow
    {
        public const double MarkWidth = 4;

        private readonly TableDesignerView _owner;
        private readonly DesignColumn _column;
        private readonly Border _mark = new() { Width = MarkWidth, CornerRadius = new CornerRadius(2) };
        private readonly TextBox _name = new() { IsSpellCheckEnabled = false };
        private readonly AutoSuggestBox _type = new();
        private readonly Border _typeMark = new();
        private readonly CheckBox _nullable = Check();
        private readonly TextBox _default = new() { IsSpellCheckEnabled = false };
        private readonly Border _defaultMark = new();
        private readonly CheckBox _key = Check();
        private readonly CheckBox _numbered = Check();
        private readonly TextBox _comment = new();
        private readonly ComboBox _characterSet = new() { HorizontalAlignment = HorizontalAlignment.Stretch };
        private readonly ComboBox _collation = new() { HorizontalAlignment = HorizontalAlignment.Stretch };
        private readonly Button _remove = Icon(Symbol.Delete);
        private readonly Button _restore = Icon(Symbol.Undo);
        private readonly Button _up = Glyph("");
        private readonly Button _down = Glyph("");
        private readonly Dictionary<Control, Border> _holders = [];

        public ColumnRow(TableDesignerView owner, DesignColumn column)
        {
            _owner = owner;
            _column = column;
            Root = new Grid { ColumnSpacing = 8, Padding = new Thickness(0, 2, 0, 2) };
            Root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(MarkWidth) });
            foreach (var width in Widths)
            {
                Root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(width) });
            }

            Root.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            _typeMark.Child = _type;
            _defaultMark.Child = _default;
            Place(_mark, 0);
            Place(Hold(_name), 1);
            Place(Hold(_type, _typeMark), 2);
            Place(Hold(_nullable), 3);
            Place(Hold(_default, _defaultMark), 4);
            Place(Hold(_key), 5);
            Place(Hold(_numbered), 6);
            Place(Hold(_comment), 7);
            Place(Hold(_characterSet), 8);
            Place(Hold(_collation), 9);
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 4 };
            buttons.Children.Add(_up);
            buttons.Children.Add(_down);
            buttons.Children.Add(_remove);
            buttons.Children.Add(_restore);
            Place(buttons, 10);
            AutomationProperties.SetAutomationId(_name, "DesignColumnName");
            AutomationProperties.SetAutomationId(_type, "DesignColumnType");
            AutomationProperties.SetAutomationId(_nullable, "DesignColumnNullable");
            AutomationProperties.SetAutomationId(_default, "DesignColumnDefault");
            AutomationProperties.SetAutomationId(_key, "DesignColumnPrimaryKey");
            AutomationProperties.SetAutomationId(_numbered, "DesignColumnAutoIncrement");
            AutomationProperties.SetAutomationId(_comment, "DesignColumnComment");
            AutomationProperties.SetAutomationId(_characterSet, "DesignColumnCharacterSet");
            AutomationProperties.SetAutomationId(_collation, "DesignColumnCollation");
            AutomationProperties.SetAutomationId(_remove, "DesignRemoveColumn");
            AutomationProperties.SetAutomationId(_restore, "DesignRestoreColumn");
            AutomationProperties.SetAutomationId(_up, "DesignMoveColumnUp");
            AutomationProperties.SetAutomationId(_down, "DesignMoveColumnDown");
            // The list's own item, so UI Automation reads the column's name and mark as one item of the list.
            Item = new ListViewItem { Content = Root, HorizontalContentAlignment = HorizontalAlignment.Stretch };
            AutomationProperties.SetAutomationId(Item, "DesignColumnRow");
            Wire();
        }

        public Grid Root { get; }

        public ListViewItem Item { get; }

        public Control? FocusedPart => new Control[]
        {
            Item, _name, _type, _nullable, _default, _key, _numbered, _comment, _characterSet, _collation, _up, _down,
            _remove, _restore,
        }.FirstOrDefault(part => part.FocusState != FocusState.Unfocused);

        private TableDesign? Design => _owner._design;

        public void FocusName()
        {
            _name.Focus(FocusState.Programmatic);
            _name.SelectAll();
        }

        public void Show(TableDesign design, int position)
        {
            var current = _column.Current;
            var abilities = _column.Abilities;
            var removed = _column.IsRemoved;
            var editable = design.CanEdit && !removed;
            var name = current.Name.Length > 0 ? current.Name : Strings.Get("DesignUnnamedColumn");
            _mark.Style = _owner.MarkStyle(_column.Mark);
            Root.Opacity = removed ? 0.55 : 1;
            AutomationProperties.SetName(Item, Strings.Sentences(name, DesignText.Mark(_column.Mark)));
            AutomationProperties.SetItemStatus(Item, DesignText.Mark(_column.Mark));
            SetText(_name, current.Name);
            if (_type.Text != current.TypeText)
            {
                _type.Text = current.TypeText;
            }

            _nullable.IsChecked = current.Nullable;
            SetText(_default, current.DefaultText);
            _key.IsChecked = current.PrimaryKey;
            _numbered.IsChecked = current.AutoIncrement;
            SetText(_comment, current.Comment ?? string.Empty);

            Gate(_name, editable, abilities?.Rename, name, "StructureHeaderName");
            Gate(_type, editable, abilities?.AlterType, name, "StructureHeaderType");
            // A key column takes no NULL on any engine.
            Gate(
                _nullable,
                editable && !current.PrimaryKey,
                abilities?.AlterNullability,
                name,
                "StructureHeaderNullable",
                current.PrimaryKey && abilities?.AlterNullability is null ? Strings.Get("DesignKeyRefusesNull") : null);
            Gate(_default, editable, abilities?.AlterDefault, name, "StructureHeaderDefault");
            Gate(_key, editable, abilities?.AlterPrimaryKey, name, "StructureHeaderPrimaryKey");
            Gate(
                _numbered,
                editable && design.CanNumber(_column),
                abilities?.AlterAutoIncrement,
                name,
                "StructureHeaderAutoIncrement",
                abilities?.AlterAutoIncrement is null && !design.CanNumber(_column) ? Strings.Get("DesignNumbersKeyOnly") : null);
            Gate(_comment, editable, abilities?.AlterComment, name, "StructureHeaderComment");

            _owner.MarkInvalidBox(_typeMark, _type, abilities?.TypeProblem is { } type ? DesignText.TypeProblem(type) : null);
            _owner.MarkInvalidBox(
                _defaultMark, _default, abilities?.DefaultProblem is { } value ? DesignText.DefaultProblem(value) : null);

            var comments = design.Abilities.ColumnComments;
            _holders[_comment].Visibility = TableDesignerView.Show(comments);
            var collations = design.Abilities.ColumnCollations;
            var text = abilities?.TakesCharacterSet == true;
            _holders[_characterSet].Visibility = TableDesignerView.Show(collations);
            _holders[_collation].Visibility = TableDesignerView.Show(collations);
            _characterSet.Visibility = TableDesignerView.Show(text);
            _collation.Visibility = TableDesignerView.Show(text);
            if (collations && text)
            {
                var follows = Strings.Get("DesignTableDefault");
                Fill(_characterSet, design.CharacterSets.Select(set => set.Name).ToList(), current.CharacterSet, follows);
                Fill(_collation, design.Collations(current.CharacterSet), current.Collation, follows);
                var picks = design.CharacterSets.Count > 0;
                Gate(_characterSet, editable && picks, abilities?.AlterCollation, name, "DesignHeaderCharacterSet");
                Gate(_collation, editable && picks, abilities?.AlterCollation, name, "DesignHeaderCollation");
            }

            _remove.Visibility = TableDesignerView.Show(!removed);
            _restore.Visibility = TableDesignerView.Show(removed);
            Gate(_remove, design.CanEdit, abilities?.Drop, name, "DesignRemoveColumn");
            _restore.IsEnabled = design.CanEdit;
            AutomationProperties.SetName(_restore, Strings.Format("DesignRestoreColumnNamed", name));
            ToolTipService.SetToolTip(_restore, Strings.Get("DesignRestoreColumn"));
            var moves = design.Abilities.NewTable && design.Abilities.DeclaredColumnOrder;
            _up.Visibility = TableDesignerView.Show(moves);
            _down.Visibility = TableDesignerView.Show(moves);
            _up.IsEnabled = design.CanMove(_column, -1);
            _down.IsEnabled = design.CanMove(_column, 1);
            AutomationProperties.SetName(_up, Strings.Format("DesignMoveColumnUpNamed", name));
            AutomationProperties.SetName(_down, Strings.Format("DesignMoveColumnDownNamed", name));
            ToolTipService.SetToolTip(_up, Strings.Get("DesignMoveColumnUp"));
            ToolTipService.SetToolTip(_down, Strings.Get("DesignMoveColumnDown"));
            AutomationProperties.SetPositionInSet(Item, position + 1);
            AutomationProperties.SetSizeOfSet(Item, design.Columns.Count);
        }

        private static CheckBox Check() => new() { MinWidth = 0, HorizontalAlignment = HorizontalAlignment.Left };

        private static Button Icon(Symbol symbol) => new() { Content = new SymbolIcon(symbol), Padding = new Thickness(8, 4, 8, 4) };

        private static Button Glyph(string glyph) => new()
        {
            Content = new FontIcon { Glyph = glyph, FontSize = 12 },
            Padding = new Thickness(8, 4, 8, 4),
        };

        // A disabled control takes no pointer, so the reason it is off sits on the cell around it.
        private Border Hold(Control control, FrameworkElement? inner = null)
        {
            var holder = new Border
            {
                Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
                Child = inner ?? control,
                VerticalAlignment = VerticalAlignment.Center,
            };
            _holders[control] = holder;
            return holder;
        }

        private void Place(FrameworkElement element, int column)
        {
            Grid.SetColumn(element, column);
            Root.Children.Add(element);
        }

        private static void SetText(TextBox box, string text)
        {
            if (box.Text != text)
            {
                box.Text = text;
            }
        }

        private void Gate(Control control, bool editable, ChangeRefusal? refusal, string column, string field, string? why = null)
        {
            control.IsEnabled = editable && refusal is null;
            var reason = refusal is not null ? DesignText.Refusal(refusal) : why;
            AutomationProperties.SetName(control, Strings.Format("DesignFieldOf", Strings.Get(field), column));
            AutomationProperties.SetHelpText(control, reason ?? string.Empty);
            if (_holders.TryGetValue(control, out var holder))
            {
                ToolTipService.SetToolTip(holder, reason);
            }
            else
            {
                ToolTipService.SetToolTip(control, reason ?? Strings.Get(field));
            }
        }

        private void Wire()
        {
            _name.TextChanged += (_, _) => Edit(design => design.SetColumnName(_column, _name.Text));
            _type.TextChanged += (box, args) =>
            {
                if (args.Reason == AutoSuggestionBoxTextChangeReason.ProgrammaticChange)
                {
                    return;
                }

                Edit(design => design.SetColumnType(_column, box.Text));
                if (args.Reason == AutoSuggestionBoxTextChangeReason.UserInput && Design is { } current)
                {
                    var typed = box.Text.Trim();
                    box.ItemsSource = current.Abilities.TypeSuggestions
                        .Where(name => name.StartsWith(typed, StringComparison.OrdinalIgnoreCase))
                        .ToList();
                }
            };
            _type.GotFocus += (_, _) =>
            {
                if (Design is { } current && string.IsNullOrEmpty(_type.Text))
                {
                    _type.ItemsSource = current.Abilities.TypeSuggestions;
                }
            };
            _type.SuggestionChosen += (box, args) =>
            {
                if (args.SelectedItem is string chosen)
                {
                    box.Text = chosen;
                    Edit(design => design.SetColumnType(_column, chosen));
                }
            };
            _nullable.Click += (_, _) => Edit(design => design.SetNullable(_column, _nullable.IsChecked == true));
            _default.TextChanged += (_, _) => Edit(design => design.SetDefault(_column, _default.Text));
            _key.Click += (_, _) => Edit(design => design.SetPrimaryKey(_column, _key.IsChecked == true));
            _numbered.Click += (_, _) => Edit(design => design.SetAutoIncrement(_column, _numbered.IsChecked == true));
            _comment.TextChanged += (_, _) => Edit(design => design.SetComment(_column, _comment.Text));
            _characterSet.SelectionChanged += (_, _) => Edit(design =>
                design.SetCharacterSet(_column, _characterSet.SelectedIndex <= 0 ? null : _characterSet.SelectedItem as string));
            _collation.SelectionChanged += (_, _) => Edit(design =>
                design.SetCollation(_column, _collation.SelectedIndex <= 0 ? null : _collation.SelectedItem as string));
            _remove.Click += (_, _) => Edit(design => design.RemoveColumn(_column));
            _restore.Click += (_, _) => Edit(design => design.RestoreColumn(_column));
            _up.Click += (_, _) => Edit(design => design.Move(_column, -1));
            _down.Click += (_, _) => Edit(design => design.Move(_column, 1));
        }

        // Writing the design's values into the row raises the same events, which are no edit.
        private void Edit(Action<TableDesign> edit)
        {
            if (!_owner._showing && Design is { } design)
            {
                var before = (_column.Current, _column.IsRemoved, design.Columns.Count);
                edit(design);
                // A change the design did not take leaves a box ticked or a pick made, so the row shows the draft again.
                if (before == (_column.Current, _column.IsRemoved, design.Columns.Count))
                {
                    _owner.ShowDesign();
                }
            }
        }
    }

    internal void MarkInvalidBox(Border mark, Control field, string? problem)
    {
        mark.Style = BoxStyle(problem is not null);
        ToolTipService.SetToolTip(mark, problem);
        if (problem is not null)
        {
            AutomationProperties.SetHelpText(field, problem);
        }
    }
}
