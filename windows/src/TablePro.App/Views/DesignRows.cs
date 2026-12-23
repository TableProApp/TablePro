using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The rows of the designer's index and foreign key lists: what each holds, its mark and its Edit and Remove buttons.
internal static class DesignRows
{
    public static ListViewItem Index(TableDesignerView view, TableDesign design, DesignIndex index)
    {
        var current = index.Current;
        var keys = Strings.List(current.Keys.Select(Key));
        var kind = current.Primary
            ? Strings.Get("DesignPrimaryIndex")
            : Strings.Get(current.Unique ? "DesignUniqueIndex" : "DesignPlainIndex");
        var row = Row(view, index.Mark, current.Name, keys, kind, current.Predicate ?? string.Empty);
        AutomationProperties.SetAutomationId(row.Item, "DesignIndexRow");
        if (!index.IsPrimary)
        {
            row.Buttons(
                design,
                current.Name,
                index.IsRemoved,
                index.Original is null,
                design.CanEditIndex(index),
                index.Removal,
                async () => await view.EditIndexAsync(index).ConfigureAwait(true),
                () => design.RemoveIndex(index),
                () => design.RestoreIndex(index),
                "DesignEditIndex",
                "DesignRemoveIndex",
                "DesignRestoreIndex");
        }

        return row.Item;
    }

    public static ListViewItem ForeignKey(TableDesignerView view, TableDesign design, DesignForeignKey key)
    {
        var current = key.Current;
        var target = current.RefSchema is { } schema ? $"{schema}.{current.RefTable}" : current.RefTable;
        var references = Strings.Format(
            "DesignForeignKeyReferences", Strings.List(current.Columns), target, Strings.List(current.RefColumns));
        var actions = Strings.Format(
            "DesignForeignKeyActions",
            current.OnDelete is { } delete ? DesignText.Action(delete) : Strings.Get("DesignActionDatabase"),
            current.OnUpdate is { } update ? DesignText.Action(update) : Strings.Get("DesignActionDatabase"));
        var row = Row(view, key.Mark, current.Name, references, actions, string.Empty);
        AutomationProperties.SetAutomationId(row.Item, "DesignForeignKeyRow");
        row.Buttons(
            design,
            current.Name,
            key.IsRemoved,
            key.Original is null,
            design.CanEditForeignKey(key),
            key.Removal,
            async () => await view.EditForeignKeyAsync(key).ConfigureAwait(true),
            () => design.RemoveForeignKey(key),
            () => design.RestoreForeignKey(key),
            "DesignEditForeignKey",
            "DesignRemoveForeignKey",
            "DesignRestoreForeignKey");
        return row.Item;
    }

    public static string Key(DraftIndexKey key) => key switch
    {
        DraftIndexKey.Column { Descending: true } column => Strings.Format("DesignKeyDescending", column.Name),
        DraftIndexKey.Column column => column.Name,
        DraftIndexKey.Expression { Descending: true } expression => Strings.Format("DesignKeyDescending", expression.Sql),
        DraftIndexKey.Expression expression => expression.Sql,
        _ => string.Empty,
    };

    private static ListRow Row(TableDesignerView view, DesignMark mark, string name, string first, string second, string third)
    {
        var root = new Grid { ColumnSpacing = 12, Padding = new Thickness(0, 6, 0, 6) };
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(4) });
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(2, GridUnitType.Star), MaxWidth = 200 });
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(2, GridUnitType.Star) });
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var strip = new Border { Width = 4, CornerRadius = new CornerRadius(2), Style = view.MarkStyle(mark) };
        root.Children.Add(strip);
        var texts = new[] { name, first, second, third };
        for (var index = 0; index < texts.Length; index++)
        {
            var text = new TextBlock
            {
                Text = texts[index],
                TextTrimming = TextTrimming.CharacterEllipsis,
                VerticalAlignment = VerticalAlignment.Center,
            };
            // A narrow tab cuts the texts short.
            ToolTipService.SetToolTip(text, texts[index].Length > 0 ? texts[index] : null);
            Grid.SetColumn(text, index + 1);
            root.Children.Add(text);
        }

        root.Opacity = mark == DesignMark.Removed ? 0.55 : 1;
        var item = new ListViewItem { Content = root, HorizontalContentAlignment = HorizontalAlignment.Stretch };
        AutomationProperties.SetName(item, Strings.Sentences(name, DesignText.Mark(mark)));
        AutomationProperties.SetItemStatus(item, DesignText.Mark(mark));
        return new ListRow(root, item);
    }

    private sealed class ListRow(Grid root, ListViewItem item)
    {
        public Grid Root { get; } = root;

        public ListViewItem Item { get; } = item;

        public void Buttons(
            TableDesign design,
            string name,
            bool removed,
            bool drafted,
            bool editable,
            ChangeRefusal? removal,
            Action edit,
            Action remove,
            Action restore,
            string editText,
            string removeText,
            string restoreText)
        {
            var panel = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 4, VerticalAlignment = VerticalAlignment.Center };
            if (removed)
            {
                panel.Children.Add(Button(Symbol.Undo, restoreText, name, design.CanEdit, null, restore));
            }
            else
            {
                // One the table has is removed and a new one added, so only a drafted entry opens its form again.
                if (drafted)
                {
                    panel.Children.Add(Button(Symbol.Edit, editText, name, editable, null, edit));
                }

                panel.Children.Add(Button(Symbol.Delete, removeText, name, design.CanEdit && removal is null, removal, remove));
            }

            Grid.SetColumn(panel, 5);
            Root.Children.Add(panel);
        }

        // A disabled button takes no pointer, so the reason it is off sits on the cell around it.
        private static Border Button(Symbol symbol, string text, string name, bool enabled, ChangeRefusal? refusal, Action invoke)
        {
            var button = new Button
            {
                Content = new SymbolIcon(symbol),
                Padding = new Thickness(8, 4, 8, 4),
                IsEnabled = enabled,
            };
            AutomationProperties.SetAutomationId(button, text);
            AutomationProperties.SetName(button, Strings.Format(text + "Named", name));
            var reason = refusal is not null ? DesignText.Refusal(refusal) : null;
            AutomationProperties.SetHelpText(button, reason ?? string.Empty);
            button.Click += (_, _) => invoke();
            var holder = new Border
            {
                Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
                Child = button,
            };
            ToolTipService.SetToolTip(holder, reason ?? Strings.Get(text));
            return holder;
        }
    }
}
