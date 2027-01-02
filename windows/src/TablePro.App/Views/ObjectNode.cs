using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Runtime.CompilerServices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;
using Windows.UI.Text;

namespace TablePro.App.Views;

public enum ObjectNodeKind
{
    Schema,
    Folder,
    Item,
    ShowAll,
    FilterHint,

    // Under a table's row: its Columns, Indexes and Foreign keys, and what each holds.
    StructureFolder,
    Column,
    Index,
    ForeignKey,

    // Says why a table's structure could not be read.
    Note,
}

// A row of the object tree, or of the list that replaces it while filtering or showing a whole folder.
public sealed partial class ObjectNode : INotifyPropertyChanged, IMergedRow<ObjectNode>
{
    private string? _rowKey;
    private bool _hasUnrealizedChildren;
    private PendingObjectChange _pending;

    public ObjectNode(ObjectNodeKind kind, string title)
    {
        Kind = kind;
        Title = title;
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    public ObjectNodeKind Kind { get; }

    // Title tells a table's own rows apart: its columns, indexes and keys.
    public string RowKey => _rowKey ??= string.Join(
        '\0',
        Kind,
        Schema,
        Folder?.Kind,
        (Entry ?? Owner)?.Kind,
        (Entry ?? Owner)?.Schema,
        (Entry ?? Owner)?.Name,
        (Entry ?? Owner)?.ParentTable,
        Owner is null ? null : Title);

    public string Title { get; private set; }

    public string Detail { get; set; } = string.Empty;

    // The gap goes with the detail, so a name alone is not cut for the space after it.
    public string DetailAfterTitle => Detail.Length == 0 ? string.Empty : "\u2002" + Detail;

    public Symbol Icon { get; set; } = Symbol.Document;

    // Set once with the row, which RowKey is read from. The XAML compiler writes a setter, so init doesn't build.
    public string? Schema { get; internal set; }

    public ObjectEntry? Entry { get; internal set; }

    // The table a structure row belongs to.
    public ObjectEntry? Owner { get; internal set; }

    public ObjectFolder? Folder { get; set; }

    public ObservableCollection<ObjectNode> Children { get; } = [];

    public bool StartsExpanded { get; set; }

    public string AccessibleName
    {
        get
        {
            List<string> parts = [Title];
            if (!string.IsNullOrEmpty(Detail))
            {
                parts.Add(Detail);
            }

            switch (_pending)
            {
                case PendingObjectChange.Truncate:
                    parts.Add(Strings.Get("PendingTruncateName"));
                    break;
                case PendingObjectChange.Drop:
                    parts.Add(Strings.Get("PendingDropName"));
                    break;
                default:
                    break;
            }

            return parts.Count == 1 ? Title : Strings.List(parts);
        }
    }

    // A change held until Save, drawn after the name.
    public PendingObjectChange Pending
    {
        get => _pending;
        set
        {
            if (_pending == value)
            {
                return;
            }

            _pending = value;
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(Pending)));
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(PendingVisibility)));
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(PendingGlyph)));
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(PendingTip)));
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(TitleDecorations)));
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(AccessibleName)));
        }
    }

    public Visibility PendingVisibility => _pending == PendingObjectChange.None ? Visibility.Collapsed : Visibility.Visible;

    // Segoe Fluent Icons: Delete for a drop, Erase tool for an empty.
    public string PendingGlyph => _pending == PendingObjectChange.Drop ? "\uE74D" : "\uE75C";

    public string PendingTip => _pending switch
    {
        PendingObjectChange.Truncate => Strings.Get("PendingTruncateTip"),
        PendingObjectChange.Drop => Strings.Get("PendingDropTip"),
        _ => string.Empty,
    };

    public TextDecorations TitleDecorations =>
        _pending == PendingObjectChange.Drop ? TextDecorations.Strikethrough : TextDecorations.None;

    public bool HasUnrealizedChildren
    {
        get => _hasUnrealizedChildren;
        set => Set(ref _hasUnrealizedChildren, value);
    }

    public void Take(ObjectNode newer)
    {
        ArgumentNullException.ThrowIfNull(newer);
        var changed = Title != newer.Title || Detail != newer.Detail || Icon != newer.Icon;
        (Title, Detail, Icon) = (newer.Title, newer.Detail, newer.Icon);
        Folder = newer.Folder;
        StartsExpanded = newer.StartsExpanded;
        HasUnrealizedChildren = newer.HasUnrealizedChildren;
        Pending = newer.Pending;
        if (changed)
        {
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(string.Empty));
        }
    }

    // The tree's row and the object's tab show the same symbol.
    internal static Symbol IconOf(ObjectKind kind) => kind switch
    {
        ObjectKind.View or ObjectKind.MaterializedView => Symbol.View,
        ObjectKind.Sequence => Symbol.Sort,
        ObjectKind.Function or ObjectKind.Procedure => Symbol.Calculator,
        ObjectKind.Trigger => Symbol.Flag,
        ObjectKind.Key => Symbol.Tag,
        _ => Symbol.ViewAll,
    };

    private void Set(ref bool field, bool value, [CallerMemberName] string? name = null)
    {
        if (field == value)
        {
            return;
        }

        field = value;
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
    }
}
