using System.Globalization;
using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

internal static partial class Mapping
{
    public static HighlightRule Rule(Native.HighlightRuleRecord rule) => new(
        Guid.TryParse(rule.Id, CultureInfo.InvariantCulture, out var id) ? id : Guid.NewGuid(),
        rule.Enabled,
        rule.Column,
        checked((int)rule.ColumnOccurrence),
        Operator(rule.Op),
        Value(rule.Value),
        rule.CaseSensitive,
        Color(rule.Color),
        rule.Target == Native.HighlightTargetTag.Cell ? HighlightTarget.Cell : HighlightTarget.Row);

    public static Native.HighlightRuleRecord Rule(HighlightRule rule)
    {
        ArgumentNullException.ThrowIfNull(rule);
        ArgumentOutOfRangeException.ThrowIfNegative(rule.ColumnOccurrence);
        return new Native.HighlightRuleRecord(
            rule.Id.ToString("D"),
            rule.Enabled,
            rule.Column,
            (uint)rule.ColumnOccurrence,
            Operator(rule.Operator),
            Value(rule.Value),
            rule.CaseSensitive,
            Color(rule.Color),
            rule.Target == HighlightTarget.Cell ? Native.HighlightTargetTag.Cell : Native.HighlightTargetTag.Row);
    }

    public static HighlightColor Color(Native.HighlightColorTag color) => color switch
    {
        Native.HighlightColorTag.Red => HighlightColor.Red,
        Native.HighlightColorTag.Orange => HighlightColor.Orange,
        Native.HighlightColorTag.Yellow => HighlightColor.Yellow,
        Native.HighlightColorTag.Green => HighlightColor.Green,
        Native.HighlightColorTag.Blue => HighlightColor.Blue,
        Native.HighlightColorTag.Purple => HighlightColor.Purple,
        Native.HighlightColorTag.Gray => HighlightColor.Gray,
        _ => throw new InvalidOperationException($"The core sent a highlight colour this build does not know: {color}"),
    };

    private static Native.HighlightColorTag Color(HighlightColor color) => color switch
    {
        HighlightColor.Red => Native.HighlightColorTag.Red,
        HighlightColor.Orange => Native.HighlightColorTag.Orange,
        HighlightColor.Yellow => Native.HighlightColorTag.Yellow,
        HighlightColor.Green => Native.HighlightColorTag.Green,
        HighlightColor.Blue => Native.HighlightColorTag.Blue,
        HighlightColor.Purple => Native.HighlightColorTag.Purple,
        HighlightColor.Gray => Native.HighlightColorTag.Gray,
        _ => throw new ArgumentOutOfRangeException(nameof(color), color, "A highlight colour the core does not know."),
    };

    public static Native.GridOverlay Overlay(PendingOverlay overlay) => new(
        [.. overlay.Cells.Select(cell => new Native.OverlayCell(
            checked((ulong)cell.Row), checked((uint)cell.Column), Pending(cell.Cell)))],
        [.. overlay.ModifiedRows.Select(row => checked((ulong)row))],
        [.. overlay.DeletedRows.Select(row => checked((ulong)row))],
        [.. overlay.Drafts.Select(draft => new Native.OverlayRow([.. draft.Select(Pending)]))]);

    private static Native.PendingCell Pending(PendingCell cell) => new(
        cell.Kind switch
        {
            PendingKind.Null => Native.PendingKind.Null,
            PendingKind.Default => Native.PendingKind.Default,
            _ => Native.PendingKind.Value,
        },
        cell.Text,
        cell.Float,
        cell.Toggle,
        Storage(cell.Storage),
        cell.ByteLength is { } length ? checked((ulong)length) : null);
}
