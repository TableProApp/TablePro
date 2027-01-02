using TablePro.Editor.Model;
using TablePro.Editor.Rendering;
using TablePro.Graphics;
using TerraFX.Interop.DirectX;
using static TerraFX.Interop.DirectX.D2D1_DRAW_TEXT_OPTIONS;

namespace TablePro.Editor;

// Somebody else in the text. Color is the core's number for them, from 0 to 7.
public sealed record EditorPerson(string Name, int Color, IReadOnlyList<Selection> Selections);

// Everyone else's caret and selection. WinUI has no control for it. The bars don't blink, so nobody takes one for
// their own, and the name always stands beside the color.
public sealed partial class SqlEditor
{
    private IReadOnlyList<EditorPerson> _people = [];

    public IReadOnlyList<EditorPerson> People
    {
        get => _people;
        set
        {
            _people = value;
            Invalidate();
        }
    }

    // What others changed. The first line on screen stays where it is, and nothing scrolls to the caret.
    public void ApplyRemote(IReadOnlyList<SharedEdit> edits)
    {
        if (_layouts is null)
        {
            _model.ApplyRemote(edits);
            return;
        }

        var rows = _model.Rows;
        var top = Math.Clamp(FirstVisibleRow, 0, rows.RowCount - 1);
        var offset = rows.RowSpan(top).Start;
        var into = _scrollY - top * _layouts.LineHeight;
        void Follow(object? sender, TextChange change) => offset = Selection.MapRemote(offset, change, after: true);
        Document.Changed += Follow;
        try
        {
            _model.ApplyRemote(edits);
        }
        finally
        {
            Document.Changed -= Follow;
        }

        // At the top there is nothing to hold: what is put in above the first line shows.
        if (top > 0 || into > 0)
        {
            SetScroll(_scrollX, rows.RowOf(offset) * _layouts.LineHeight + into);
        }
    }

    // Polite, so Narrator finishes what it is saying, and only the last one waits.
    public void AnnounceQuietly(string text) => _peer?.AnnounceQuietly(text);

    private unsafe void DrawPeople(
        ID2D1DeviceContext* context,
        LineLayout layout,
        (int Start, int End, bool LastOfLine) row,
        (int Column, int Length) composition,
        System.Numerics.Vector2 origin,
        float lineHeight,
        float right)
    {
        if (_people.Count == 0)
        {
            return;
        }

        float XAt(int offset)
        {
            var column = offset - row.Start;
            return origin.X + layout.XAt(column > composition.Column ? column + composition.Length : column);
        }

        var nameX = origin.X + layout.Width + _layouts!.CharWidth * 2;
        for (var index = 0; index < _people.Count; index++)
        {
            var person = _people[index];
            var brush = _brushes!.Person(person.Color);
            for (var i = 0; i < person.Selections.Count; i++)
            {
                var selection = person.Selections[i];
                if (!selection.IsEmpty && selection.End > row.Start && selection.Start <= row.End)
                {
                    var x1 = XAt(Math.Max(selection.Start, row.Start));
                    var x2 = XAt(Math.Min(selection.End, row.End));
                    var tint = _brushes.PersonTint(person.Color);
                    if (tint != null)
                    {
                        var box = Rect(x1, origin.Y, x2 - x1, lineHeight);
                        context->FillRectangle(&box, tint);
                    }

                    var line = Rect(x1, origin.Y + lineHeight - 1, x2 - x1, 1);
                    context->FillRectangle(&line, brush);
                }

                var at = selection.Active;
                if (at < row.Start || at > row.End || (at == row.End && !row.LastOfLine))
                {
                    continue;
                }

                DrawPersonCaret(context, brush, XAt(at), origin.Y, lineHeight, index);
                if (i == 0)
                {
                    nameX = DrawPersonName(context, brush, person.Name, nameX, origin.Y, right);
                }
            }
        }
    }

    // In a contrast theme everyone has the text's color, so the line itself differs: whole, in pieces or double.
    private unsafe void DrawPersonCaret(ID2D1DeviceContext* context, ID2D1Brush* brush, float x, float y, float height, int index)
    {
        var style = _brushes!.Palette.HighContrast ? index % 3 : 0;
        if (style == 1)
        {
            for (var piece = 0f; piece < height; piece += 4)
            {
                var part = Rect(x - 1, y + piece, 2, Math.Min(2, height - piece));
                context->FillRectangle(&part, brush);
            }

            return;
        }

        var bar = Rect(x - 1, y, style == 2 ? 1 : 2, height);
        context->FillRectangle(&bar, brush);
        if (style == 2)
        {
            var second = Rect(x + 1, y, 1, height);
            context->FillRectangle(&second, brush);
        }
    }

    // After the end of the line, and not at all where it has no room: the list of people still has the name. It never
    // covers SQL.
    private unsafe float DrawPersonName(ID2D1DeviceContext* context, ID2D1Brush* brush, string name, float x, float y, float right)
    {
        var label = _layouts!.Get(name, [], 0, 0, 1000, _brushes!);
        if (x + label.Width > right)
        {
            return x;
        }

        context->DrawTextLayout(new D2D_POINT_2F(x, y), label.Layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
        return x + label.Width + _layouts.CharWidth * 2;
    }
}
