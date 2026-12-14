using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Provider;
using Microsoft.UI.Xaml.Automation.Text;
using TablePro.Terminal.Model;

namespace TablePro.Terminal.Automation;

// A range of the screen's text. A unit the terminal lacks falls back to the next larger one, as UIA asks: format to
// word, paragraph to line, page to document. The text changes with every frame, so each call clamps first.
internal sealed partial class TerminalTextRange(TerminalAutomationPeer peer, int start, int end) : ITextRangeProvider
{
    private const int IsReadOnlyAttribute = 40015;
    private const int FontNameAttribute = 40005;

    private int _start = start;
    private int _end = end;

    private string Text => peer.Text;

    public ITextRangeProvider Clone() => new TerminalTextRange(peer, _start, _end);

    public bool Compare(ITextRangeProvider textRangeProvider) =>
        textRangeProvider is TerminalTextRange other && other._start == _start && other._end == _end;

    public int CompareEndpoints(TextPatternRangeEndpoint endpoint, ITextRangeProvider textRangeProvider,
        TextPatternRangeEndpoint targetEndpoint)
    {
        Clamp();
        var other = (TerminalTextRange)textRangeProvider;
        other.Clamp();
        return Position(endpoint).CompareTo(other.Position(targetEndpoint));
    }

    public void ExpandToEnclosingUnit(TextUnit unit)
    {
        Clamp();
        (_start, _end) = Enclosing(unit, _start);
    }

    public ITextRangeProvider? FindAttribute(int attributeId, object value, bool backward) => null;

    public ITextRangeProvider? FindText(string text, bool backward, bool ignoreCase)
    {
        Clamp();
        if (string.IsNullOrEmpty(text))
        {
            return null;
        }

        var haystack = Text[_start.._end];
        var comparison = ignoreCase ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal;
        var at = backward ? haystack.LastIndexOf(text, comparison) : haystack.IndexOf(text, comparison);
        return at < 0 ? null : new TerminalTextRange(peer, _start + at, _start + at + text.Length);
    }

    public object? GetAttributeValue(int attributeId) => attributeId switch
    {
        IsReadOnlyAttribute => true,
        FontNameAttribute => peer.Terminal.Renderer?.FamilyName,
        _ => null,
    };

    public void GetBoundingRectangles(out double[] returnValue)
    {
        Clamp();
        var rects = peer.Terminal.View?.RangeRects(_start, _end) ?? [];
        returnValue = new double[rects.Count * 4];
        for (var index = 0; index < rects.Count; index++)
        {
            var cells = rects[index];
            var client = peer.Terminal.ToUiaClient(peer.Terminal.CellRect(cells.X, cells.Y, cells.Width, cells.Height));
            returnValue[index * 4] = client.X;
            returnValue[index * 4 + 1] = client.Y;
            returnValue[index * 4 + 2] = client.Width;
            returnValue[index * 4 + 3] = client.Height;
        }
    }

    public IRawElementProviderSimple GetEnclosingElement() => peer.Provider;

    // A cut at maxLength never splits a surrogate pair.
    public string GetText(int maxLength)
    {
        Clamp();
        var text = Text;
        var end = maxLength >= 0 ? _start + Math.Min(_end - _start, maxLength) : _end;
        if (end > _start && end < text.Length && char.IsLowSurrogate(text[end]) && char.IsHighSurrogate(text[end - 1]))
        {
            end--;
        }

        return text[_start..end];
    }

    public int Move(TextUnit unit, int count)
    {
        Clamp();
        if (count == 0)
        {
            return 0;
        }

        if (_start == _end)
        {
            var moved = Step(unit, ref _start, count);
            _end = _start;
            return moved;
        }

        (_start, _end) = Enclosing(unit, _start);
        var position = _start;
        var done = Step(unit, ref position, count);
        if (position >= Text.Length && count > 0)
        {
            (_start, _end) = (Text.Length, Text.Length);
            return done;
        }

        (_start, _end) = Enclosing(unit, position);
        return done;
    }

    public void MoveEndpointByRange(TextPatternRangeEndpoint endpoint, ITextRangeProvider textRangeProvider,
        TextPatternRangeEndpoint targetEndpoint)
    {
        var other = (TerminalTextRange)textRangeProvider;
        other.Clamp();
        SetPosition(endpoint, other.Position(targetEndpoint));
    }

    public int MoveEndpointByUnit(TextPatternRangeEndpoint endpoint, TextUnit unit, int count)
    {
        Clamp();
        var position = Position(endpoint);
        var moved = Step(unit, ref position, count);
        SetPosition(endpoint, position);
        return moved;
    }

    // The terminal's own selection, as a drag over the same cells makes it; one at a time.
    public void Select()
    {
        Clamp();
        peer.Terminal.SelectText(_start, _end);
    }

    public void AddToSelection() =>
        throw new InvalidOperationException("The terminal holds one selection.");

    public void RemoveFromSelection() =>
        throw new InvalidOperationException("The terminal holds one selection.");

    public void ScrollIntoView(bool alignToTop)
    {
    }

    public IRawElementProviderSimple[] GetChildren() => [];

    private int Position(TextPatternRangeEndpoint endpoint) => endpoint == TextPatternRangeEndpoint.Start ? _start : _end;

    private void SetPosition(TextPatternRangeEndpoint endpoint, int position)
    {
        position = Math.Clamp(position, 0, Text.Length);
        if (endpoint == TextPatternRangeEndpoint.Start)
        {
            _start = position;
            _end = Math.Max(_end, position);
        }
        else
        {
            _end = position;
            _start = Math.Min(_start, position);
        }
    }

    // A range kept across a frame can land inside a surrogate pair of the new text; it moves to the pair's start.
    private void Clamp()
    {
        var text = Text;
        _start = Boundary(text, Math.Clamp(_start, 0, text.Length));
        _end = Boundary(text, Math.Clamp(_end, _start, text.Length));
    }

    private static int Boundary(string text, int at) =>
        at > 0 && at < text.Length && char.IsLowSurrogate(text[at]) && char.IsHighSurrogate(text[at - 1]) ? at - 1 : at;

    private int Step(TextUnit unit, ref int position, int count)
    {
        var moved = 0;
        while (moved < Math.Abs(count))
        {
            var next = count > 0 ? Next(unit, position) : Previous(unit, position);
            if (next == position)
            {
                break;
            }

            position = next;
            moved++;
        }

        return count > 0 ? moved : -moved;
    }

    private int Next(TextUnit unit, int position) => unit switch
    {
        TextUnit.Character => TerminalTextUnits.NextCharacter(Text, position),
        TextUnit.Format or TextUnit.Word => TerminalTextUnits.NextWord(Text, position),
        TextUnit.Line or TextUnit.Paragraph => LineAfter(position),
        _ => Text.Length,
    };

    private int Previous(TextUnit unit, int position) => unit switch
    {
        TextUnit.Character => TerminalTextUnits.PreviousCharacter(Text, position),
        TextUnit.Format or TextUnit.Word => TerminalTextUnits.PreviousWord(Text, position),
        TextUnit.Line or TextUnit.Paragraph => LineBefore(position),
        _ => 0,
    };

    private (int Start, int End) Enclosing(TextUnit unit, int position)
    {
        var text = Text;
        switch (unit)
        {
            case TextUnit.Character:
                return position >= text.Length ? (position, position) : (position, TerminalTextUnits.NextCharacter(text, position));
            case TextUnit.Format:
            case TextUnit.Word:
                var probe = position < text.Length ? TerminalTextUnits.NextCharacter(text, position) : position;
                var start = TerminalTextUnits.PreviousWord(text, probe);
                return (start, TerminalTextUnits.NextWord(text, start));
            case TextUnit.Line:
            case TextUnit.Paragraph:
                return (LineStart(position), LineAfter(position));
            default:
                return (0, text.Length);
        }
    }

    private int LineStart(int position)
    {
        var view = peer.Terminal.View;
        return view?.LineAt(position) is { } line && view.LineRange(line) is { } range ? range.Start : 0;
    }

    // The start of the next line, past this one's line break, or the end of the text.
    private int LineAfter(int position)
    {
        var view = peer.Terminal.View;
        if (view?.LineAt(position) is not { } line)
        {
            return Text.Length;
        }

        return view.LineRange(line + 1) is { } next ? next.Start : Text.Length;
    }

    private int LineBefore(int position)
    {
        var view = peer.Terminal.View;
        if (view?.LineAt(position) is not { } line || view.LineRange(line) is not { } range)
        {
            return 0;
        }

        return position > range.Start ? range.Start : view.LineRange(line - 1) is { } previous ? previous.Start : 0;
    }
}
