using TablePro.Interop;

namespace TablePro.DataGrid.Model;

public enum FindMark : byte
{
    None,
    Match,
    Current,
}

// What a cell draws behind its text besides a pending mark: a highlight rule's colour and a find match.
public readonly record struct GridTint(HighlightColor? Highlight, FindMark Find)
{
    public bool IsNone => Highlight is null && Find == FindMark.None;
}

// The host's tints, in display rows and columns, read on the UI thread as each row draws, so an answer is quick.
public interface IGridTints
{
    GridTint TintOf(int row, int column);

    // As TintOf, without asking for what is not known yet: a screen reader's status of a cell off screen.
    GridTint KnownTintOf(int row, int column);
}
