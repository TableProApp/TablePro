using TablePro.DataGrid.Model;
using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.DataGrid;

public sealed partial class DataGridView
{
    private IGridTints? _tints;
    private int _tintVersion;

    // The host's highlight colours and find marks; null draws none.
    public IGridTints? Tints
    {
        get => _tints;
        set
        {
            if (ReferenceEquals(_tints, value))
            {
                return;
            }
            _tints = value;
            TintsChanged();
        }
    }

    public string MatchStatus { get; set; } = HostStrings.Get("GridFindMatchStatus");

    public string CurrentMatchStatus { get; set; } = HostStrings.Get("GridFindCurrentStatus");

    // What the tints answer changed: the rows on screen draw again, their text kept.
    public void TintsChanged()
    {
        _tintVersion++;
        InvalidateRows();
        RaiseStatusChanges();
    }

    internal int TintVersion => _tintVersion;

    internal GridTint TintOf(int row, int column) =>
        _tints is null || !Contains(row, column) ? default : _tints.TintOf(row, column);

    // The words a screen reader says for a cell's tint, as Linux says "Highlighted red".
    private string TintStatus(int row, int column)
    {
        var tint = _tints is null || !Contains(row, column) ? default : _tints.KnownTintOf(row, column);
        var find = tint.Find switch
        {
            FindMark.Current => CurrentMatchStatus,
            FindMark.Match => MatchStatus,
            _ => string.Empty,
        };
        var highlight = tint.Highlight is { } color
            ? HostStrings.Get("GridHighlighted_" + Enum.GetName(color))
            : string.Empty;
        return Join(find, highlight);
    }

    private static string Join(string first, string second) =>
        first.Length == 0 ? second : second.Length == 0 ? first : HostStrings.Format("GridStatusJoin", first, second);
}
