using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The rules editor, as macOS's sheet and Linux's dialog: one expander per rule in the order they apply, each change
// shown on the grid at once.
internal sealed class HighlightRulesDialog
{
    private readonly IReadOnlyList<RuleColumn> _columns;
    private readonly Action<IReadOnlyList<HighlightRule>> _apply;
    private readonly StackPanel _list = new() { Spacing = 8 };
    private readonly Dictionary<Guid, TextBlock> _summaries = [];
    private readonly HashSet<Guid> _expanded = [];
    private IReadOnlyList<HighlightRule> _rules;

    private HighlightRulesDialog(
        IReadOnlyList<RuleColumn> columns, IReadOnlyList<HighlightRule> rules, Action<IReadOnlyList<HighlightRule>> apply)
    {
        _columns = columns;
        _rules = rules;
        _apply = apply;
    }

    public static async Task ShowAsync(
        FrameworkElement owner,
        IReadOnlyList<RuleColumn> columns,
        IReadOnlyList<HighlightRule> rules,
        Action<IReadOnlyList<HighlightRule>> apply)
    {
        ArgumentNullException.ThrowIfNull(owner);
        var editor = new HighlightRulesDialog(columns, rules, apply);
        var add = new Button { Content = Strings.Get("HighlightRulesAdd"), IsEnabled = columns.Count > 0 };
        AutomationProperties.SetAutomationId(add, "HighlightRulesAdd");
        add.Click += (_, _) => editor.Add();
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(new TextBlock
        {
            Text = Strings.Get("HighlightRulesDescription"),
            TextWrapping = TextWrapping.Wrap,
            Foreground = (Brush)Application.Current.Resources["TextFillColorSecondaryBrush"],
        });
        content.Children.Add(add);
        content.Children.Add(editor._list);
        editor.Rebuild(null);
        var dialog = new ContentDialog
        {
            Title = Strings.Get("HighlightRulesTitle"),
            Content = new ScrollViewer { Content = new FieldGrid { Children = { content } }, MaxHeight = 560 },
            CloseButtonText = Strings.Get("HighlightRulesDone"),
            DefaultButton = ContentDialogButton.Close,
            RequestedTheme = owner.ActualTheme,
        };
        AutomationProperties.SetAutomationId(dialog, "HighlightRulesDialog");
        await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
    }

    public static string ColorName(HighlightColor color) => Strings.Get("HighlightColor_" + Enum.GetName(color));

    // A filled circle in the rule's color beside its name, as macOS's palette shows it.
    public static IconElement Swatch(HighlightColor color) => new PathIcon
    {
        Data = new EllipseGeometry { Center = new Windows.Foundation.Point(8, 8), RadiusX = 6, RadiusY = 6 },
        Foreground = new SolidColorBrush(SwatchColor(color)),
    };

    // "Rows where status = active", the cell menu's line for a rule it offers.
    public static string QuickTitle(HighlightRule rule)
    {
        ArgumentNullException.ThrowIfNull(rule);
        var condition = rule.Operator == FilterOperator.IsNull
            ? Strings.Format("HighlightConditionIsNull", rule.Column)
            : Strings.Format("HighlightConditionEquals", rule.Column, Short(HighlightRuleEditing.FirstText(rule)));
        return Strings.Format(rule.Target == HighlightTarget.Cell ? "GridMenuHighlightCells" : "GridMenuHighlightRows",
            condition);
    }

    private static Windows.UI.Color SwatchColor(HighlightColor color) => color switch
    {
        HighlightColor.Red => Windows.UI.Color.FromArgb(0xFF, 0xD1, 0x34, 0x38),
        HighlightColor.Orange => Windows.UI.Color.FromArgb(0xFF, 0xF7, 0x63, 0x0C),
        HighlightColor.Yellow => Windows.UI.Color.FromArgb(0xFF, 0xFF, 0xB9, 0x00),
        HighlightColor.Green => Windows.UI.Color.FromArgb(0xFF, 0x10, 0x7C, 0x10),
        HighlightColor.Blue => Windows.UI.Color.FromArgb(0xFF, 0x00, 0x78, 0xD4),
        HighlightColor.Purple => Windows.UI.Color.FromArgb(0xFF, 0x87, 0x64, 0xB8),
        _ => Windows.UI.Color.FromArgb(0xFF, 0x7A, 0x75, 0x74),
    };

    private static string Short(string text) => text.Length <= 40 ? text : string.Concat(text.AsSpan(0, 40), "…");

    private void Publish(IReadOnlyList<HighlightRule> rules)
    {
        _rules = rules;
        _apply(rules);
    }

    private void Add()
    {
        var rule = HighlightRule.New(_columns[0].Name);
        _expanded.Add(rule.Id);
        Publish([.. _rules, rule]);
        Rebuild(rule.Id);
    }

    // Values typed change the rule in place, so the box keeps the keyboard; a new condition lays its boxes out again.
    private void Edit(HighlightRule rule, bool layout)
    {
        Publish(HighlightRuleEditing.Replace(_rules, rule));
        if (layout)
        {
            Rebuild(rule.Id);
        }
        else if (_summaries.TryGetValue(rule.Id, out var summary))
        {
            summary.Text = Summary(rule);
        }
    }

    private void Rebuild(Guid? focus)
    {
        _list.Children.Clear();
        _summaries.Clear();
        if (_rules.Count == 0)
        {
            _list.Children.Add(new TextBlock { Text = Strings.Get("HighlightRulesEmpty"), TextWrapping = TextWrapping.Wrap });
            return;
        }
        for (var index = 0; index < _rules.Count; index++)
        {
            var expander = RuleExpander(_rules[index], index);
            _list.Children.Add(expander);
            if (focus == _rules[index].Id)
            {
                expander.StartBringIntoView();
            }
        }
    }

    private Expander RuleExpander(HighlightRule rule, int index)
    {
        var title = new TextBlock { Text = Strings.Format("HighlightRuleTitle", index + 1) };
        var summary = new TextBlock
        {
            Text = Summary(rule),
            TextWrapping = TextWrapping.Wrap,
            Foreground = (Brush)Application.Current.Resources["TextFillColorSecondaryBrush"],
            Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"],
        };
        _summaries[rule.Id] = summary;
        var header = new StackPanel { Spacing = 2 };
        header.Children.Add(title);
        header.Children.Add(summary);
        var expander = new Expander
        {
            Header = header,
            HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
            IsExpanded = _expanded.Contains(rule.Id),
            Content = RuleFields(rule, index),
        };
        AutomationProperties.SetName(expander, title.Text);
        AutomationProperties.SetAutomationId(expander, "HighlightRule" + index);
        expander.Expanding += (_, _) => _expanded.Add(rule.Id);
        expander.Collapsed += (_, _) => _expanded.Remove(rule.Id);
        return expander;
    }

    private StackPanel RuleFields(HighlightRule rule, int index)
    {
        var fields = new StackPanel { Spacing = 12 };
        var enabled = new ToggleSwitch { Header = Strings.Get("HighlightRuleEnabled"), IsOn = rule.Enabled };
        AutomationProperties.SetAutomationId(enabled, "HighlightRuleEnabled" + index);
        enabled.Toggled += (_, _) => Edit(Current(rule) with { Enabled = enabled.IsOn }, layout: false);
        fields.Children.Add(enabled);

        var column = Combo("HighlightRuleColumn", "HighlightRuleColumn" + index);
        foreach (var choice in _columns)
        {
            var repeated = _columns.Count(other => other.Name == choice.Name) > 1;
            column.Items.Add(repeated
                ? Strings.Format("HighlightRuleColumnNumbered", choice.Name, choice.Occurrence + 1)
                : choice.Name);
        }
        var at = _columns.ToList().IndexOf(new RuleColumn(rule.Column, rule.ColumnOccurrence));
        if (at < 0)
        {
            column.Items.Add(Strings.Format("HighlightRuleColumnUnavailable", rule.Column));
            at = column.Items.Count - 1;
        }
        column.SelectedIndex = at;
        column.SelectionChanged += (_, _) =>
        {
            if (column.SelectedIndex >= 0 && column.SelectedIndex < _columns.Count)
            {
                var picked = _columns[column.SelectedIndex];
                Edit(Current(rule) with { Column = picked.Name, ColumnOccurrence = picked.Occurrence }, layout: true);
            }
        };
        fields.Children.Add(column);

        var condition = Combo("HighlightRuleCondition", "HighlightRuleCondition" + index);
        foreach (var op in HighlightRuleEditing.Operators)
        {
            condition.Items.Add(Strings.Get("FilterOp_" + Enum.GetName(op)));
        }
        condition.SelectedIndex = HighlightRuleEditing.Operators.ToList().IndexOf(rule.Operator);
        condition.SelectionChanged += (_, _) =>
        {
            if (condition.SelectedIndex >= 0)
            {
                var op = HighlightRuleEditing.Operators[condition.SelectedIndex];
                Edit(HighlightRuleEditing.WithOperator(Current(rule), op), layout: true);
            }
        };
        fields.Children.Add(condition);
        AddValueBoxes(fields, rule, index);

        var color = Combo("HighlightRuleColor", "HighlightRuleColor" + index);
        foreach (var each in HighlightRuleEditing.Colors)
        {
            var item = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
            item.Children.Add(Swatch(each));
            item.Children.Add(new TextBlock { Text = ColorName(each) });
            AutomationProperties.SetName(item, ColorName(each));
            color.Items.Add(item);
        }
        color.SelectedIndex = (int)rule.Color;
        color.SelectionChanged += (_, _) =>
        {
            if (color.SelectedIndex >= 0)
            {
                Edit(Current(rule) with { Color = HighlightRuleEditing.Colors[color.SelectedIndex] }, layout: false);
            }
        };
        fields.Children.Add(color);

        var target = new RadioButtons { Header = Strings.Get("HighlightRuleTarget"), MaxColumns = 2 };
        AutomationProperties.SetAutomationId(target, "HighlightRuleTarget" + index);
        target.Items.Add(Strings.Get("HighlightTarget_Row"));
        target.Items.Add(Strings.Get("HighlightTarget_Cell"));
        target.SelectedIndex = rule.Target == HighlightTarget.Cell ? 1 : 0;
        target.SelectionChanged += (_, _) => Edit(
            Current(rule) with { Target = target.SelectedIndex == 1 ? HighlightTarget.Cell : HighlightTarget.Row },
            layout: false);
        fields.Children.Add(target);

        var matchCase = new CheckBox
        {
            Content = Strings.Get("HighlightRuleMatchCase"),
            IsChecked = rule.CaseSensitive,
            IsEnabled = HighlightRuleEditing.TakesCase(rule.Operator),
        };
        AutomationProperties.SetAutomationId(matchCase, "HighlightRuleMatchCase" + index);
        matchCase.Click += (_, _) => Edit(Current(rule) with { CaseSensitive = matchCase.IsChecked == true }, layout: false);
        fields.Children.Add(matchCase);

        var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        actions.Children.Add(ActionButton("HighlightRuleMoveUp", "HighlightRuleMoveUp" + index, index > 0,
            () => Move(rule, index, index - 1)));
        actions.Children.Add(ActionButton("HighlightRuleMoveDown", "HighlightRuleMoveDown" + index, index < _rules.Count - 1,
            () => Move(rule, index, index + 1)));
        actions.Children.Add(ActionButton("HighlightRuleRemove", "HighlightRuleRemove" + index, true, () =>
        {
            Publish([.. _rules.Where(kept => kept.Id != rule.Id)]);
            Rebuild(null);
        }));
        fields.Children.Add(actions);
        return fields;
    }

    private void AddValueBoxes(StackPanel fields, HighlightRule rule, int index)
    {
        var shape = TableFilterDraft.ShapeOf(rule.Operator);
        if (shape == FilterValueShape.None)
        {
            return;
        }
        var first = new TextBox
        {
            Header = Strings.Get(shape switch
            {
                FilterValueShape.Two => "HighlightRuleFrom",
                FilterValueShape.List => "HighlightRuleValues",
                _ => "HighlightRuleValue",
            }),
            Text = HighlightRuleEditing.FirstText(rule),
        };
        if (shape == FilterValueShape.List)
        {
            first.PlaceholderText = Strings.Get("HighlightRuleValuesPlaceholder");
        }
        AutomationProperties.SetAutomationId(first, "HighlightRuleValue" + index);
        fields.Children.Add(first);
        TextBox? second = null;
        if (shape == FilterValueShape.Two)
        {
            second = new TextBox { Header = Strings.Get("HighlightRuleTo"), Text = HighlightRuleEditing.SecondText(rule) };
            AutomationProperties.SetAutomationId(second, "HighlightRuleSecondValue" + index);
            fields.Children.Add(second);
        }
        void Changed() => Edit(HighlightRuleEditing.WithText(Current(rule), first.Text, second?.Text ?? string.Empty),
            layout: false);
        first.TextChanged += (_, _) => Changed();
        if (second is not null)
        {
            second.TextChanged += (_, _) => Changed();
        }
    }

    private void Move(HighlightRule rule, int from, int to)
    {
        Publish(HighlightRuleEditing.Move(_rules, from, to));
        Rebuild(rule.Id);
    }

    // The rule as it stands now, since each control's handler holds the rule it was built with.
    private HighlightRule Current(HighlightRule rule) => _rules.FirstOrDefault(kept => kept.Id == rule.Id) ?? rule;

    private string Summary(HighlightRule rule)
    {
        if (!HighlightRuleEditing.Names(rule, _columns))
        {
            return Strings.Get("HighlightRuleNoColumn");
        }
        if (!rule.Enabled)
        {
            return Strings.Get("HighlightRuleDisabled");
        }
        if (!rule.IsValid)
        {
            return Strings.Get("HighlightRuleNeedsValue");
        }
        var value = TableFilterDraft.ShapeOf(rule.Operator) switch
        {
            FilterValueShape.None => string.Empty,
            FilterValueShape.Two => Strings.Format("HighlightRuleRange", Short(HighlightRuleEditing.FirstText(rule)),
                Short(HighlightRuleEditing.SecondText(rule))),
            _ => Short(HighlightRuleEditing.FirstText(rule)),
        };
        return Strings.Format(
            "HighlightRuleSummary",
            rule.Column,
            Strings.Get("FilterOp_" + Enum.GetName(rule.Operator)),
            value,
            Strings.Get(rule.Target == HighlightTarget.Cell ? "HighlightTarget_Cell" : "HighlightTarget_Row"),
            ColorName(rule.Color));
    }

    private static ComboBox Combo(string header, string automationId)
    {
        var combo = new ComboBox { Header = Strings.Get(header), MinWidth = 240, MaxWidth = 400 };
        AutomationProperties.SetAutomationId(combo, automationId);
        return combo;
    }

    private static Button ActionButton(string text, string automationId, bool enabled, Action act)
    {
        var button = new Button { Content = Strings.Get(text), IsEnabled = enabled };
        AutomationProperties.SetAutomationId(button, automationId);
        button.Click += (_, _) => act();
        return button;
    }
}
