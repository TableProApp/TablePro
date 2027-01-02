using System.Globalization;
using System.Text;

namespace TablePro.App.Model;

public enum ResultCellKind
{
    Null,
    Text,
    Number,
    Boolean,
    Binary,
    Other,
}

public readonly record struct ResultCellToken(ResultCellKind Kind, string Text)
{
    public static ResultCellToken Null { get; } = new(ResultCellKind.Null, string.Empty);

    public string DisplayText => Kind == ResultCellKind.Null ? "NULL" : Text;
}

public interface IResultComparisonSource
{
    IReadOnlyList<string> Columns { get; }

    int RowCount { get; }

    bool Truncated { get; }

    ResultCellToken ReadCell(int row, int column);
}

public sealed record ResultColumnPair(int? LeftIndex, int? RightIndex, string Name)
{
    public bool IsMatched => LeftIndex is not null && RightIndex is not null;

    public bool IsLeftOnly => LeftIndex is not null && RightIndex is null;

    public bool IsRightOnly => LeftIndex is null && RightIndex is not null;
}

public enum ResultRowDiffKind
{
    Same,
    Changed,
    OnlyLeft,
    OnlyRight,
}

public sealed record ResultComparisonRow(
    ResultRowDiffKind Kind,
    int? LeftRow,
    int? RightRow,
    IReadOnlyList<int> ChangedPairs);

public sealed record ResultComparisonSummary(int Same, int Changed, int OnlyLeft, int OnlyRight)
{
    public int Differences => Changed + OnlyLeft + OnlyRight;
}

public sealed record ResultComparisonResult(
    IReadOnlyList<ResultColumnPair> Pairs,
    IReadOnlyList<ResultComparisonRow> Rows,
    ResultComparisonSummary Summary,
    bool Truncated);

public sealed class DuplicateComparisonKeyException(string message) : InvalidOperationException(message);

public static class ResultComparisonEngine
{
    // Pairs exact column names first, then case-insensitive names, matching duplicate names by occurrence.
    public static IReadOnlyList<ResultColumnPair> PairColumns(
        IReadOnlyList<string> leftColumns,
        IReadOnlyList<string> rightColumns)
    {
        ArgumentNullException.ThrowIfNull(leftColumns);
        ArgumentNullException.ThrowIfNull(rightColumns);

        var rightMatched = new bool[rightColumns.Count];
        var pairs = new List<ResultColumnPair>();
        var leftMatched = new bool[leftColumns.Count];

        // Exact matches first so differing cases do not steal an exact column pair.
        for (var left = 0; left < leftColumns.Count; left++)
        {
            var match = FindUnmatched(rightColumns, rightMatched, leftColumns[left], StringComparison.Ordinal);
            if (match >= 0)
            {
                leftMatched[left] = true;
                rightMatched[match] = true;
                pairs.Add(new ResultColumnPair(left, match, leftColumns[left]));
            }
        }

        for (var left = 0; left < leftColumns.Count; left++)
        {
            if (leftMatched[left])
            {
                continue;
            }

            var match = FindUnmatched(rightColumns, rightMatched, leftColumns[left], StringComparison.OrdinalIgnoreCase);
            if (match >= 0)
            {
                leftMatched[left] = true;
                rightMatched[match] = true;
                pairs.Add(new ResultColumnPair(left, match, leftColumns[left]));
            }
            else
            {
                pairs.Add(new ResultColumnPair(left, null, leftColumns[left]));
            }
        }

        for (var right = 0; right < rightColumns.Count; right++)
        {
            if (!rightMatched[right])
            {
                pairs.Add(new ResultColumnPair(null, right, rightColumns[right]));
            }
        }

        return pairs;
    }

    public static ResultComparisonResult Compare(
        IResultComparisonSource left,
        IResultComparisonSource right,
        IReadOnlyList<int> keyPairIndices,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(left);
        ArgumentNullException.ThrowIfNull(right);
        ArgumentNullException.ThrowIfNull(keyPairIndices);

        var pairs = PairColumns(left.Columns, right.Columns);
        var rows = keyPairIndices.Count > 0
            ? CompareByKeys(left, right, pairs, keyPairIndices, cancellationToken)
            : CompareMultiset(left, right, pairs, cancellationToken);

        int same = 0, changed = 0, onlyLeft = 0, onlyRight = 0;
        foreach (var row in rows)
        {
            switch (row.Kind)
            {
                case ResultRowDiffKind.Same:
                    same++;
                    break;
                case ResultRowDiffKind.Changed:
                    changed++;
                    break;
                case ResultRowDiffKind.OnlyLeft:
                    onlyLeft++;
                    break;
                case ResultRowDiffKind.OnlyRight:
                    onlyRight++;
                    break;
            }
        }

        return new ResultComparisonResult(
            pairs,
            rows,
            new ResultComparisonSummary(same, changed, onlyLeft, onlyRight),
            left.Truncated || right.Truncated);
    }

    private static List<ResultComparisonRow> CompareByKeys(
        IResultComparisonSource left,
        IResultComparisonSource right,
        IReadOnlyList<ResultColumnPair> pairs,
        IReadOnlyList<int> keyPairIndices,
        CancellationToken cancellationToken)
    {
        foreach (var pairIndex in keyPairIndices)
        {
            if (pairIndex < 0 || pairIndex >= pairs.Count || !pairs[pairIndex].IsMatched)
            {
                throw new ArgumentException("Every key column must exist in both result sets.", nameof(keyPairIndices));
            }
        }

        var rightByKey = new Dictionary<string, int>(StringComparer.Ordinal);
        for (var row = 0; row < right.RowCount; row++)
        {
            cancellationToken.ThrowIfCancellationRequested();
            var key = BuildKey(right, pairs, keyPairIndices, row, useLeft: false);
            if (!rightByKey.TryAdd(key, row))
            {
                throw new DuplicateComparisonKeyException("The right result contains duplicate key values.");
            }
        }

        var seenLeft = new HashSet<string>(StringComparer.Ordinal);
        var output = new List<ResultComparisonRow>();
        var matchedRight = new HashSet<int>();

        for (var leftRow = 0; leftRow < left.RowCount; leftRow++)
        {
            cancellationToken.ThrowIfCancellationRequested();
            var key = BuildKey(left, pairs, keyPairIndices, leftRow, useLeft: true);
            if (!seenLeft.Add(key))
            {
                throw new DuplicateComparisonKeyException("The left result contains duplicate key values.");
            }

            if (!rightByKey.TryGetValue(key, out var rightRow))
            {
                output.Add(new ResultComparisonRow(ResultRowDiffKind.OnlyLeft, leftRow, null, []));
                continue;
            }

            matchedRight.Add(rightRow);
            var changedPairs = FindChangedPairs(left, right, pairs, leftRow, rightRow);
            output.Add(new ResultComparisonRow(
                changedPairs.Count == 0 ? ResultRowDiffKind.Same : ResultRowDiffKind.Changed,
                leftRow,
                rightRow,
                changedPairs));
        }

        for (var rightRow = 0; rightRow < right.RowCount; rightRow++)
        {
            cancellationToken.ThrowIfCancellationRequested();
            if (!matchedRight.Contains(rightRow))
            {
                output.Add(new ResultComparisonRow(ResultRowDiffKind.OnlyRight, null, rightRow, []));
            }
        }

        return output;
    }

    private static List<ResultComparisonRow> CompareMultiset(
        IResultComparisonSource left,
        IResultComparisonSource right,
        IReadOnlyList<ResultColumnPair> pairs,
        CancellationToken cancellationToken)
    {
        var matchedPairs = pairs
            .Select((pair, index) => (pair, index))
            .Where(item => item.pair.IsMatched)
            .Select(item => item.index)
            .ToList();

        if (matchedPairs.Count == 0)
        {
            var disjoint = new List<ResultComparisonRow>(left.RowCount + right.RowCount);
            for (var leftRow = 0; leftRow < left.RowCount; leftRow++)
            {
                cancellationToken.ThrowIfCancellationRequested();
                disjoint.Add(new ResultComparisonRow(ResultRowDiffKind.OnlyLeft, leftRow, null, []));
            }

            for (var rightRow = 0; rightRow < right.RowCount; rightRow++)
            {
                cancellationToken.ThrowIfCancellationRequested();
                disjoint.Add(new ResultComparisonRow(ResultRowDiffKind.OnlyRight, null, rightRow, []));
            }

            return disjoint;
        }

        var rightBuckets = new Dictionary<string, Queue<int>>(StringComparer.Ordinal);
        for (var row = 0; row < right.RowCount; row++)
        {
            cancellationToken.ThrowIfCancellationRequested();
            var signature = BuildKey(right, pairs, matchedPairs, row, useLeft: false);
            if (!rightBuckets.TryGetValue(signature, out var bucket))
            {
                bucket = new Queue<int>();
                rightBuckets[signature] = bucket;
            }

            bucket.Enqueue(row);
        }

        var output = new List<ResultComparisonRow>();
        var consumedRight = new HashSet<int>();
        for (var leftRow = 0; leftRow < left.RowCount; leftRow++)
        {
            cancellationToken.ThrowIfCancellationRequested();
            var signature = BuildKey(left, pairs, matchedPairs, leftRow, useLeft: true);
            if (rightBuckets.TryGetValue(signature, out var bucket) && bucket.Count > 0)
            {
                var rightRow = bucket.Dequeue();
                consumedRight.Add(rightRow);
                output.Add(new ResultComparisonRow(ResultRowDiffKind.Same, leftRow, rightRow, []));
            }
            else
            {
                output.Add(new ResultComparisonRow(ResultRowDiffKind.OnlyLeft, leftRow, null, []));
            }
        }

        for (var rightRow = 0; rightRow < right.RowCount; rightRow++)
        {
            cancellationToken.ThrowIfCancellationRequested();
            if (!consumedRight.Contains(rightRow))
            {
                output.Add(new ResultComparisonRow(ResultRowDiffKind.OnlyRight, null, rightRow, []));
            }
        }

        return output;
    }

    private static List<int> FindChangedPairs(
        IResultComparisonSource left,
        IResultComparisonSource right,
        IReadOnlyList<ResultColumnPair> pairs,
        int leftRow,
        int rightRow)
    {
        var changed = new List<int>();
        for (var index = 0; index < pairs.Count; index++)
        {
            var pair = pairs[index];
            if (pair.LeftIndex is not { } leftCol || pair.RightIndex is not { } rightCol)
            {
                continue;
            }

            if (!left.ReadCell(leftRow, leftCol).Equals(right.ReadCell(rightRow, rightCol)))
            {
                changed.Add(index);
            }
        }

        return changed;
    }

    private static string BuildKey(
        IResultComparisonSource source,
        IReadOnlyList<ResultColumnPair> pairs,
        IReadOnlyList<int> pairIndices,
        int row,
        bool useLeft)
    {
        var builder = new StringBuilder();
        foreach (var pairIndex in pairIndices)
        {
            var pair = pairs[pairIndex];
            var column = useLeft ? pair.LeftIndex!.Value : pair.RightIndex!.Value;
            var token = source.ReadCell(row, column);
            // Prefix kind and length so NULL, empty text, and delimiters never collide.
            builder.Append((int)token.Kind).Append(':').Append(token.Text.Length.ToString(CultureInfo.InvariantCulture))
                .Append(':').Append(token.Text).Append('|');
        }

        return builder.ToString();
    }

    private static int FindUnmatched(
        IReadOnlyList<string> columns,
        bool[] matched,
        string name,
        StringComparison comparison)
    {
        for (var index = 0; index < columns.Count; index++)
        {
            if (!matched[index] && string.Equals(columns[index], name, comparison))
            {
                return index;
            }
        }

        return -1;
    }
}
