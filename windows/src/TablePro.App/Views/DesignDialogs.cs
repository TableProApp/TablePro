using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The designer's questions: the review before a save the gate asks about, and the index and foreign key forms. A form
// checks only that it is complete; whether the draft can be saved is the core's plan to say.
internal static class DesignDialogs
{
    // Cancel is the default, so Enter never applies a change that loses data.
    public static async Task<bool> ConfirmSaveAsync(FrameworkElement owner, string table, DesignerPlan plan)
    {
        var content = new StackPanel { Spacing = 12 };
        foreach (var change in plan.Destructive)
        {
            content.Children.Add(Paragraph(DesignText.Destructive(change)));
        }

        if (plan.StatementByStatement)
        {
            content.Children.Add(Paragraph(Strings.Get("DesignReviewStatementByStatement")));
        }

        var statements = plan.Statements.Select(sql => new PlannedStatement(sql, [])).ToList();
        content.Children.Add(RowEditDialogs.StatementsBlock(statements, "DesignReviewStatements"));
        content.Children.Add(RowEditDialogs.CopyAllButton(statements));
        var operations = Math.Max(plan.Operations, 1);
        return await RowEditDialogs.ShowAsync(owner, new ContentDialog
        {
            Title = Strings.Plural("DesignReviewTitle", operations, operations, table),
            Content = new ScrollViewer { Content = content, MaxHeight = 480 },
            PrimaryButtonText = Strings.Get("DesignReviewApply"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        }).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    // Save is the default, as the change the user asked for needs the rows settled first.
    public static async Task<SaveBeforeClose> AskSaveRowsFirstAsync(FrameworkElement owner, string table)
    {
        var result = await RowEditDialogs.ShowAsync(owner, new ContentDialog
        {
            Title = Strings.Format("DesignRowsFirstTitle", table),
            Content = Paragraph(Strings.Get("DesignRowsFirstMessage")),
            PrimaryButtonText = Strings.Get("SaveBeforeCloseSave"),
            SecondaryButtonText = Strings.Get("SaveBeforeCloseDontSave"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        }).ConfigureAwait(true);
        return result switch
        {
            ContentDialogResult.Primary => SaveBeforeClose.Save,
            ContentDialogResult.Secondary => SaveBeforeClose.DontSave,
            _ => SaveBeforeClose.Cancel,
        };
    }

    public static Task ShowMessageAsync(FrameworkElement owner, string title, string message) =>
        RowEditDialogs.ShowAsync(owner, new ContentDialog
        {
            Title = title,
            Content = Paragraph(message),
            CloseButtonText = Strings.Get("Close"),
            DefaultButton = ContentDialogButton.Close,
        });

    // Null when cancelled. `editing` is the index the form starts from.
    public static async Task<DraftIndex?> AskIndexAsync(FrameworkElement owner, TableDesign design, DesignIndex? editing)
    {
        var abilities = design.Abilities;
        var columns = design.ColumnNames();
        var taken = design.IndexNames(editing);
        var start = editing?.Current;
        var keys = start?.Keys.ToList() ?? [];
        var content = new StackPanel { Spacing = 12 };
        var name = Field("DesignIndexName", start?.Name ?? string.Empty, "DesignIndexName");
        var unique = new CheckBox { Content = Strings.Get("DesignIndexUnique"), IsChecked = start?.Unique == true };
        AutomationProperties.SetAutomationId(unique, "DesignIndexUnique");
        var keyRows = new StackPanel { Spacing = 8 };
        var keysHeader = new TextBlock { Text = Strings.Get("DesignIndexKeys"), Style = (Style)Application.Current.Resources["BodyStrongTextBlockStyle"] };
        var addColumn = new Button { Content = Strings.Get("DesignIndexAddColumnKey") };
        AutomationProperties.SetAutomationId(addColumn, "DesignIndexAddKey");
        var addExpression = new Button
        {
            Content = Strings.Get("DesignIndexAddExpressionKey"),
            Visibility = abilities.ExpressionIndexKeys ? Visibility.Visible : Visibility.Collapsed,
        };
        var addButtons = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        addButtons.Children.Add(addColumn);
        addButtons.Children.Add(addExpression);
        var predicate = Field("DesignIndexPredicate", start?.Predicate ?? string.Empty, "DesignIndexPredicate");
        predicate.Visibility = abilities.PartialIndexes ? Visibility.Visible : Visibility.Collapsed;
        var problem = Problem();
        content.Children.Add(name);
        content.Children.Add(unique);
        content.Children.Add(keysHeader);
        content.Children.Add(keyRows);
        content.Children.Add(addButtons);
        content.Children.Add(predicate);
        content.Children.Add(problem);
        var dialog = new ContentDialog
        {
            Title = Strings.Get(editing is null ? "DesignAddIndexTitle" : "DesignEditIndexTitle"),
            Content = Scrolling(content, 520),
            PrimaryButtonText = Strings.Get(editing is null ? "DesignAddAction" : "DesignApplyAction"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };

        void Check()
        {
            var typed = name.Text.Trim();
            string? why = null;
            if (typed.Length == 0)
            {
                why = Strings.Get("DesignIndexNameMissing");
            }
            else if (taken.Any(other => SameName(other, typed)))
            {
                why = Strings.Get("DesignIndexNameTaken");
            }
            else if (keys.Count == 0)
            {
                why = Strings.Get("DesignIndexNoKeys");
            }
            else if (keys.Any(key => key is DraftIndexKey.Expression { Sql.Length: 0 }))
            {
                why = Strings.Get("DesignIndexEmptyExpression");
            }
            else
            {
                why = ExpressionProblems(design, keys, abilities.PartialIndexes ? predicate.Text.Trim() : string.Empty);
            }

            problem.Message = why ?? string.Empty;
            problem.IsOpen = why is not null;
            dialog.IsPrimaryButtonEnabled = why is null;
        }

        void ShowKeys()
        {
            keyRows.Children.Clear();
            for (var at = 0; at < keys.Count; at++)
            {
                keyRows.Children.Add(KeyRow(at));
            }

            addColumn.IsEnabled = columns.Any(column => !keys.Any(key => key is DraftIndexKey.Column used && used.Name == column));
            Check();
        }

        FrameworkElement KeyRow(int at)
        {
            var row = new Grid { ColumnSpacing = 8 };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            var position = at;
            switch (keys[at])
            {
                case DraftIndexKey.Column column:
                    var pick = new ComboBox { HorizontalAlignment = HorizontalAlignment.Stretch };
                    foreach (var candidate in columns.Where(candidate =>
                        candidate == column.Name || !keys.Any(key => key is DraftIndexKey.Column used && used.Name == candidate)))
                    {
                        pick.Items.Add(candidate);
                    }

                    if (!pick.Items.Contains(column.Name))
                    {
                        pick.Items.Add(column.Name);
                    }

                    pick.SelectedItem = column.Name;
                    AutomationProperties.SetName(pick, Strings.Format("DesignIndexKeyNumber", position + 1));
                    pick.SelectionChanged += (_, _) =>
                    {
                        if (pick.SelectedItem is string chosen && keys[position] is DraftIndexKey.Column current)
                        {
                            keys[position] = current with { Name = chosen };
                            ShowKeys();
                        }
                    };
                    row.Children.Add(pick);
                    break;
                case DraftIndexKey.Expression expression:
                    var sql = new TextBox
                    {
                        Text = expression.Sql,
                        FontFamily = new Microsoft.UI.Xaml.Media.FontFamily("Cascadia Mono, Consolas, Courier New"),
                        IsSpellCheckEnabled = false,
                    };
                    AutomationProperties.SetName(sql, Strings.Format("DesignIndexKeyNumber", position + 1));
                    sql.TextChanged += (_, _) =>
                    {
                        if (keys[position] is DraftIndexKey.Expression current)
                        {
                            keys[position] = current with { Sql = sql.Text.Trim() };
                            Check();
                        }
                    };
                    row.Children.Add(sql);
                    break;
            }

            if (abilities.DescendingIndexKeys)
            {
                var descending = new CheckBox { Content = Strings.Get("DesignIndexDescending"), IsChecked = Descending(keys[at]) };
                descending.Click += (_, _) =>
                {
                    keys[position] = keys[position] switch
                    {
                        DraftIndexKey.Column column => column with { Descending = descending.IsChecked == true },
                        DraftIndexKey.Expression expression => expression with { Descending = descending.IsChecked == true },
                        var other => other,
                    };
                };
                AddAuto(row, descending);
            }

            AddAuto(row, Small("", "DesignKeyUp", position > 0, () => Swap(position, position - 1)));
            AddAuto(row, Small("", "DesignKeyDown", position < keys.Count - 1, () => Swap(position, position + 1)));
            AddAuto(row, Small("", "DesignKeyRemove", true, () =>
            {
                keys.RemoveAt(position);
                ShowKeys();
            }));
            return row;
        }

        void Swap(int from, int to)
        {
            (keys[from], keys[to]) = (keys[to], keys[from]);
            ShowKeys();
        }

        addColumn.Click += (_, _) =>
        {
            if (columns.FirstOrDefault(column => !keys.Any(key => key is DraftIndexKey.Column used && used.Name == column)) is { } free)
            {
                keys.Add(new DraftIndexKey.Column(free, false));
                ShowKeys();
            }
        };
        addExpression.Click += (_, _) =>
        {
            keys.Add(new DraftIndexKey.Expression(string.Empty, false));
            ShowKeys();
        };
        name.TextChanged += (_, _) => Check();
        predicate.TextChanged += (_, _) => Check();
        ShowKeys();
        if (await RowEditDialogs.ShowAsync(owner, dialog).ConfigureAwait(true) != ContentDialogResult.Primary)
        {
            return null;
        }

        var condition = predicate.Text.Trim();
        return new DraftIndex(
            name.Text.Trim(),
            [.. keys],
            unique.IsChecked == true,
            Primary: false,
            abilities.PartialIndexes ? (condition.Length > 0 ? condition : null) : start?.Predicate);
    }

    // Null when cancelled. Each of the table's columns ticked pairs with a column of the referenced table, the one of
    // the same name where there is one.
    public static async Task<DraftForeignKey?> AskForeignKeyAsync(
        FrameworkElement owner,
        TableDesign design,
        DesignReferences references,
        DesignForeignKey? editing)
    {
        var abilities = design.Abilities;
        var columns = design.ColumnNames();
        var taken = design.ForeignKeyNames(editing);
        var start = editing?.Current;
        var content = new StackPanel { Spacing = 12 };
        var name = Field("DesignForeignKeyName", start?.Name ?? string.Empty, "DesignForeignKeyName");
        var schema = Field("DesignForeignKeySchema", start?.RefSchema ?? design.Schema ?? string.Empty, "DesignForeignKeySchema");
        schema.Visibility = abilities.ReferencesOtherSchemas ? Visibility.Visible : Visibility.Collapsed;
        var table = new ComboBox
        {
            Header = Strings.Get("DesignForeignKeyTable"),
            IsEditable = true,
            HorizontalAlignment = HorizontalAlignment.Stretch,
            Text = start?.RefTable ?? string.Empty,
        };
        AutomationProperties.SetAutomationId(table, "DesignForeignKeyTable");
        var pairsHeader = new TextBlock { Text = Strings.Get("DesignForeignKeyColumns"), Style = (Style)Application.Current.Resources["BodyStrongTextBlockStyle"] };
        var pairs = new StackPanel { Spacing = 8 };
        var onDelete = Action("DesignForeignKeyOnDelete", abilities.ReferentialActions, start?.OnDelete);
        var onUpdate = Action("DesignForeignKeyOnUpdate", abilities.UpdateActions, start?.OnUpdate);
        onUpdate.Visibility = abilities.ChoosesUpdateAction ? Visibility.Visible : Visibility.Collapsed;
        var problem = Problem();
        content.Children.Add(name);
        content.Children.Add(schema);
        content.Children.Add(table);
        content.Children.Add(pairsHeader);
        content.Children.Add(pairs);
        content.Children.Add(onDelete);
        content.Children.Add(onUpdate);
        content.Children.Add(problem);
        var dialog = new ContentDialog
        {
            Title = Strings.Get(editing is null ? "DesignAddForeignKeyTitle" : "DesignEditForeignKeyTitle"),
            Content = Scrolling(content, 560),
            PrimaryButtonText = Strings.Get(editing is null ? "DesignAddAction" : "DesignApplyAction"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };

        var chosen = new Dictionary<string, string?>(StringComparer.Ordinal);
        // The key's own column order, which its index on the referenced table follows; a column ticked later goes last.
        var order = new List<string>();
        if (start is not null)
        {
            // A column the draft dropped cannot be ticked again, so it leaves the key.
            for (var at = 0; at < start.Columns.Count && at < start.RefColumns.Count; at++)
            {
                if (columns.Contains(start.Columns[at]))
                {
                    chosen[start.Columns[at]] = start.RefColumns[at];
                    order.Add(start.Columns[at]);
                }
            }
        }

        IReadOnlyList<string> referenced = [];
        var reading = 0;
        // The pairs follow the table whose columns were read last; another table typed or picked holds the form until
        // its columns are read, so a key never pairs one table's name with another's columns.
        var loading = false;
        (string? Schema, string Table)? readFor = null;

        // A name the catalog gave is kept as it is, spaces included; only what the user typed is trimmed.
        var givenSchema = start?.RefSchema ?? design.Schema ?? string.Empty;

        string? Schema() => !abilities.ReferencesOtherSchemas
            ? design.Schema
            : schema.Text == givenSchema
                ? start?.RefSchema ?? design.Schema
                : schema.Text.Trim().Length > 0 ? schema.Text.Trim() : design.Schema;

        string Target() => table.SelectedItem as string
            ?? (table.Text == start?.RefTable ? start.RefTable : (table.Text ?? string.Empty).Trim());

        void Check()
        {
            var typed = name.Text.Trim();
            var unpaired = chosen.FirstOrDefault(pair => string.IsNullOrEmpty(pair.Value)).Key;
            string? why = null;
            if (typed.Length == 0)
            {
                why = Strings.Get("DesignForeignKeyNameMissing");
            }
            else if (taken.Any(other => SameName(other, typed)))
            {
                why = Strings.Get("DesignForeignKeyNameTaken");
            }
            else if (Target().Length == 0)
            {
                why = Strings.Get("DesignForeignKeyNoTable");
            }
            else if (chosen.Count == 0)
            {
                why = Strings.Get("DesignForeignKeyNoColumns");
            }
            else if (unpaired is not null)
            {
                why = Strings.Format("DesignForeignKeyUnpaired", unpaired);
            }
            else if (loading)
            {
                why = Strings.Get("DesignForeignKeyReading");
            }

            problem.Message = why ?? string.Empty;
            problem.IsOpen = why is not null;
            dialog.IsPrimaryButtonEnabled = why is null;
        }

        void ShowPairs()
        {
            pairs.Children.Clear();
            foreach (var column in columns)
            {
                var row = new Grid { ColumnSpacing = 8 };
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                var tick = new CheckBox { Content = column, IsChecked = chosen.ContainsKey(column) };
                var partner = new ComboBox
                {
                    HorizontalAlignment = HorizontalAlignment.Stretch,
                    IsEditable = referenced.Count == 0,
                    IsEnabled = tick.IsChecked == true,
                };
                Grid.SetColumn(partner, 1);
                AutomationProperties.SetName(partner, Strings.Format("DesignForeignKeyPartner", column));
                foreach (var candidate in referenced)
                {
                    partner.Items.Add(candidate);
                }

                if (chosen.TryGetValue(column, out var paired) && paired is not null)
                {
                    if (referenced.Count == 0)
                    {
                        partner.Text = paired;
                    }
                    else if (referenced.Contains(paired))
                    {
                        partner.SelectedItem = paired;
                    }
                }

                var key = column;
                tick.Click += (_, _) =>
                {
                    if (tick.IsChecked == true)
                    {
                        chosen[key] = SameColumn(referenced, key);
                        order.Remove(key);
                        order.Add(key);
                    }
                    else
                    {
                        chosen.Remove(key);
                        order.Remove(key);
                    }

                    ShowPairs();
                };
                partner.SelectionChanged += (_, _) =>
                {
                    if (partner.SelectedItem is string picked && chosen.ContainsKey(key))
                    {
                        chosen[key] = picked;
                        Check();
                    }
                };
                partner.TextSubmitted += (_, args) =>
                {
                    if (chosen.ContainsKey(key))
                    {
                        chosen[key] = args.Text.Trim().Length > 0 ? args.Text.Trim() : null;
                        Check();
                    }
                };
                row.Children.Add(tick);
                row.Children.Add(partner);
                pairs.Children.Add(row);
            }

            Check();
        }

        // The draft's own table pairs with its own columns, so a new table can reference itself.
        async Task ReadColumnsAsync()
        {
            var read = ++reading;
            var target = Target();
            var schemaRead = Schema();
            loading = true;
            Check();
            IReadOnlyList<string> found = target.Length == 0
                ? []
                : string.Equals(target, design.Name.Trim(), StringComparison.Ordinal) && Schema() == design.Schema
                    ? columns
                    : await references.ColumnsAsync(new TableName(Schema(), target), CancellationToken.None).ConfigureAwait(true);
            if (read != reading)
            {
                return;
            }

            loading = false;
            readFor = (schemaRead, target);
            referenced = found;
            foreach (var column in chosen.Keys.ToList())
            {
                if (chosen[column] is not { } paired || (referenced.Count > 0 && !referenced.Contains(paired)))
                {
                    chosen[column] = SameColumn(referenced, column);
                }
            }

            ShowPairs();
        }

        async Task ReadTablesAsync()
        {
            var tables = await references.TablesAsync(Schema(), CancellationToken.None).ConfigureAwait(true);
            var typed = table.Text;
            table.Items.Clear();
            foreach (var entry in tables)
            {
                table.Items.Add(entry.Name);
            }

            if (design.IsNewTable && design.Name.Trim().Length > 0 && !tables.Any(entry => entry.Name == design.Name.Trim()))
            {
                table.Items.Add(design.Name.Trim());
            }

            if (typed.Length > 0 && table.Items.Contains(typed))
            {
                table.SelectedItem = typed;
            }
            else
            {
                table.Text = typed;
            }
        }

        name.TextChanged += (_, _) => Check();
        schema.LostFocus += async (_, _) =>
        {
            loading = true;
            Check();
            await ReadTablesAsync().ConfigureAwait(true);
            await ReadColumnsAsync().ConfigureAwait(true);
        };
        table.SelectionChanged += async (_, _) => await ReadColumnsAsync().ConfigureAwait(true);
        table.TextSubmitted += async (_, _) => await ReadColumnsAsync().ConfigureAwait(true);
        // A name typed and not submitted is read now, and the form waits for it.
        dialog.PrimaryButtonClick += (sender, args) =>
        {
            if (readFor != (Schema(), Target()))
            {
                args.Cancel = true;
                _ = ReadColumnsAsync();
            }
        };
        ShowPairs();
        dialog.Opened += async (_, _) =>
        {
            await ReadTablesAsync().ConfigureAwait(true);
            await ReadColumnsAsync().ConfigureAwait(true);
        };
        if (await RowEditDialogs.ShowAsync(owner, dialog).ConfigureAwait(true) != ContentDialogResult.Primary)
        {
            return null;
        }

        var ordered = order.Where(chosen.ContainsKey).ToList();
        return new DraftForeignKey(
            name.Text.Trim(),
            ordered,
            abilities.ReferencesOtherSchemas ? Schema() : start?.RefSchema ?? design.Schema,
            Target(),
            [.. ordered.Select(column => chosen[column] ?? string.Empty)],
            Picked(onDelete),
            Picked(onUpdate));
    }

    // An expression key and the condition go into the statement as typed, so each is checked as the engine's parser reads it.
    private static string? ExpressionProblems(TableDesign design, List<DraftIndexKey> keys, string condition)
    {
        for (var at = 0; at < keys.Count; at++)
        {
            if (keys[at] is DraftIndexKey.Expression expression && design.ExpressionProblem(expression.Sql) is { } problem)
            {
                return Strings.Format("DesignIndexKeyInvalid", at + 1, DesignText.ExpressionProblem(problem));
            }
        }

        return condition.Length > 0 && design.ExpressionProblem(condition) is { } invalid
            ? Strings.Format("DesignIndexConditionInvalid", DesignText.ExpressionProblem(invalid))
            : null;
    }

    // Engines differ on whether names fold case, so two that differ only in case are taken as the same.
    private static bool SameName(string left, string right) =>
        string.Equals(left.Trim(), right.Trim(), StringComparison.OrdinalIgnoreCase);

    // The exact name first, then one that differs only in case.
    private static string? SameColumn(IReadOnlyList<string> candidates, string column) =>
        candidates.FirstOrDefault(candidate => candidate == column)
        ?? candidates.FirstOrDefault(candidate => SameName(candidate, column));

    private static bool Descending(DraftIndexKey key) => key switch
    {
        DraftIndexKey.Column column => column.Descending,
        DraftIndexKey.Expression expression => expression.Descending,
        _ => false,
    };

    private static TextBlock Paragraph(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };

    // What the form still needs, in an InfoBar so it reads in the dialog's theme and Narrator hears it open.
    private static InfoBar Problem()
    {
        var bar = new InfoBar { Severity = InfoBarSeverity.Informational, IsClosable = false, IsOpen = false };
        AutomationProperties.SetAutomationId(bar, "DesignFormProblem");
        return bar;
    }

    private static TextBox Field(string header, string text, string automationId)
    {
        var box = new TextBox { Header = Strings.Get(header), Text = text, IsSpellCheckEnabled = false };
        AutomationProperties.SetAutomationId(box, automationId);
        return box;
    }

    // As wide as the dialog lets it be, so a narrow window shrinks the fields instead of cutting them off.
    private static ScrollViewer Scrolling(StackPanel content, double maxHeight) =>
        new() { Content = new FieldGrid { Children = { content } }, MaxHeight = maxHeight };

    private static void AddAuto(Grid row, FrameworkElement element)
    {
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Grid.SetColumn(element, row.ColumnDefinitions.Count - 1);
        row.Children.Add(element);
    }

    private static Button Small(string glyph, string text, bool enabled, Action invoke)
    {
        var button = new Button
        {
            Content = new FontIcon { Glyph = glyph, FontSize = 12 },
            Padding = new Thickness(8, 4, 8, 4),
            IsEnabled = enabled,
        };
        AutomationProperties.SetName(button, Strings.Get(text));
        ToolTipService.SetToolTip(button, Strings.Get(text));
        button.Click += (_, _) => invoke();
        return button;
    }

    // The first choice leaves the action to the database, and the statement says nothing of it.
    private static ComboBox Action(string header, IReadOnlyList<ReferentialAction> actions, ReferentialAction? selected)
    {
        var box = new ComboBox { Header = Strings.Get(header), MinWidth = 220 };
        box.Items.Add(new ComboBoxItem { Content = Strings.Get("DesignActionDatabase"), Tag = null });
        foreach (var action in actions)
        {
            box.Items.Add(new ComboBoxItem { Content = DesignText.Action(action), Tag = action });
        }

        if (selected is { } chosen && !actions.Contains(chosen))
        {
            box.Items.Add(new ComboBoxItem { Content = DesignText.Action(chosen), Tag = chosen });
        }

        box.SelectedIndex = selected is { } current
            ? box.Items.OfType<ComboBoxItem>().ToList().FindIndex(item => item.Tag is ReferentialAction action && action == current)
            : 0;
        return box;
    }

    private static ReferentialAction? Picked(ComboBox box) =>
        (box.SelectedItem as ComboBoxItem)?.Tag is ReferentialAction action ? action : null;
}
