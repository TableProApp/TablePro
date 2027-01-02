using System.Collections.ObjectModel;
using System.ComponentModel;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App.Views;

// No fill for a tag with no colour and in a contrast theme: the row then draws the dot in its own secondary colour.
public sealed partial class TagChip(string name, Brush? fill)
{
    public string Name { get; } = name;

    public Brush? Fill { get; } = fill;

    public Visibility PlainDotVisibility => Fill is null ? Visibility.Visible : Visibility.Collapsed;
}

public sealed partial class LibraryItem : INotifyPropertyChanged, IMergedRow<LibraryItem>
{
    private readonly Symbol _symbol;
    private bool _isRenaming;

    internal LibraryItem(LibraryNode node, string title, string detail, Symbol symbol, bool startsExpanded, IReadOnlyList<TagChip> tags)
    {
        Node = node;
        Title = title;
        Detail = detail;
        _symbol = symbol;
        StartsExpanded = startsExpanded;
        Tags = tags;
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    public LibraryNode Node { get; private set; }

    public string RowKey => Node.Key;

    public string Title { get; private set; }

    public string Detail { get; private set; }

    public bool StartsExpanded { get; internal set; }

    public IReadOnlyList<TagChip> Tags { get; private set; }

    public ObservableCollection<LibraryItem> Children { get; } = [];

    public void Take(LibraryItem newer)
    {
        ArgumentNullException.ThrowIfNull(newer);
        var changed = Title != newer.Title || Detail != newer.Detail || Look(Node) != Look(newer.Node)
            || !Node.Tags.SequenceEqual(newer.Node.Tags);
        Node = newer.Node;
        StartsExpanded = newer.StartsExpanded;
        if (changed)
        {
            (Title, Detail, Tags) = (newer.Title, newer.Detail, newer.Tags);
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(string.Empty));
        }
    }

    // What the icon and the Local only mark draw.
    private static (string? Engine, string? Color, bool LocalOnly) Look(LibraryNode node)
    {
        var connection = node.Connection ?? node.TeamConnection?.Connection;
        var engine = connection is null ? null : EngineCatalog.DisplayId(connection.EngineId, connection.RecordedType);
        return (engine, connection?.Color ?? node.Group?.Color, node.Connection?.LocalOnly == true);
    }

    // A recycled container binds again and needs an icon of its own.
    public IconElement Glyph => (Node.Connection ?? Node.TeamConnection?.Connection) is { } connection
        ? EngineIcons.Mark(EngineCatalog.DisplayId(connection.EngineId, connection.RecordedType), connection.Color)
        : GroupGlyph();

    public string AccessibleName => Strings.List(
        new[] { Title, IsLocalOnly ? Strings.Get("LibraryLocalOnly") : null, Detail }
            .OfType<string>()
            .Where(part => part.Length > 0)
            .Concat(Tags.Select(tag => tag.Name)));

    // Whatever the provider, as on the Mac: the flag keeps the connection here under any of them.
    public Visibility LocalOnlyVisibility => IsLocalOnly ? Visibility.Visible : Visibility.Collapsed;

    private bool IsLocalOnly => Node.Connection?.LocalOnly == true;

    public Style TitleStyle => (Style)Application.Current.Resources[
        Node.Kind is LibraryNodeKind.Favorites or LibraryNodeKind.Recent or LibraryNodeKind.AllConnections
            or LibraryNodeKind.TeamLibrary or LibraryNodeKind.Vault
            ? "BodyStrongTextBlockStyle"
            : "BodyTextBlockStyle"];

    public bool CanDrag => Node.Kind is LibraryNodeKind.Connection or LibraryNodeKind.Group;

    // Recent ranks itself, and the team's copies are the team's, so nothing drops there.
    public bool AllowDrop => Node.Kind != LibraryNodeKind.Recent
        && Node.Section is not (LibraryTree.RecentSection or LibraryTree.TeamSection);

    public bool CanRename => Node.Kind is LibraryNodeKind.Connection or LibraryNodeKind.Group;

    public bool IsRenaming
    {
        get => _isRenaming;
        set
        {
            if (_isRenaming != value)
            {
                _isRenaming = value;
                PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(TitleVisibility)));
                PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(RenameVisibility)));
            }
        }
    }

    public Visibility TitleVisibility => _isRenaming ? Visibility.Collapsed : Visibility.Visible;

    public Visibility RenameVisibility => _isRenaming ? Visibility.Visible : Visibility.Collapsed;

    public Visibility TagsVisibility => Tags.Count == 0 ? Visibility.Collapsed : Visibility.Visible;

    // A group's folder takes its colour, as on macOS.
    private SymbolIcon GroupGlyph()
    {
        var icon = new SymbolIcon(_symbol);
        if (Node.Group is { Color: { } color })
        {
            EngineIcons.Tint(icon, color);
        }

        return icon;
    }
}
