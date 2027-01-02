using TablePro.Editor.Model;
using TablePro.Graphics;
using TerraFX.Interop.DirectX;
using Windows.UI;

namespace TablePro.Editor.Rendering;

internal sealed unsafe class Brushes : IStyleBrushes, IDisposable
{
    private const byte KeywordKind = 1;

    private readonly List<nint> _owned = [];
    private readonly ID2D1Brush*[] _syntax;
    private readonly ID2D1Brush*[] _people;
    private readonly ID2D1Brush*[] _peopleTints;

    public Brushes(ID2D1DeviceContext* context, Palette palette)
    {
        Palette = palette;
        Text = Create(context, palette.Text);
        LineNumber = Create(context, palette.LineNumber);
        CurrentLine = Create(context, palette.CurrentLine);
        Selection = Create(context, palette.Selection);
        SelectionText = palette.SelectionText is Color selected ? Create(context, selected) : null;
        FindMatch = Create(context, palette.FindMatch);
        CurrentStatement = Create(context, palette.CurrentStatement);
        BracketFill = Create(context, palette.BracketFill);
        BracketBorder = Create(context, palette.BracketBorder);
        FoldChip = Create(context, palette.FoldChip);
        _people = new ID2D1Brush*[PeopleColors.Count];
        _peopleTints = new ID2D1Brush*[PeopleColors.Count];
        for (var i = 0; i < PeopleColors.Count; i++)
        {
            var color = palette.People[i];
            _people[i] = Create(context, color);
            _peopleTints[i] = palette.HighContrast ? null : Create(context, Color.FromArgb(0x28, color.R, color.G, color.B));
        }
        _syntax = new ID2D1Brush*[palette.Syntax.Length];
        for (var i = 0; i < palette.Syntax.Length; i++)
        {
            _syntax[i] = palette.Syntax[i] is Color color ? Create(context, color) : null;
        }
    }

    public Palette Palette { get; }

    public ID2D1Brush* Text { get; }

    public ID2D1Brush* LineNumber { get; }

    public ID2D1Brush* CurrentLine { get; }

    public ID2D1Brush* Selection { get; }

    public ID2D1Brush* SelectionText { get; }

    public ID2D1Brush* FindMatch { get; }

    public ID2D1Brush* CurrentStatement { get; }

    public ID2D1Brush* BracketFill { get; }

    public ID2D1Brush* BracketBorder { get; }

    public ID2D1Brush* FoldChip { get; }

    // Kinds past the syntax table are the editor's own: SelectedText marks high-contrast selected text.
    public const byte SelectedText = 200;

    public ID2D1Brush* For(byte kind)
    {
        if (kind == SelectedText)
        {
            return SelectionText;
        }
        return kind < _syntax.Length ? _syntax[kind] : null;
    }

    public ID2D1Brush* Person(int color) => _people[color % PeopleColors.Count];

    // Null in high contrast, where a tint would be another background.
    public ID2D1Brush* PersonTint(int color) => _peopleTints[color % PeopleColors.Count];

    public bool IsBold(byte kind) => kind == KeywordKind && !Palette.HighContrast;

    public void Dispose()
    {
        foreach (var brush in _owned)
        {
            ((ID2D1Brush*)brush)->Release();
        }
        _owned.Clear();
    }

    private ID2D1Brush* Create(ID2D1DeviceContext* context, Color color)
    {
        var value = Palette.ToD2D(color);
        ID2D1SolidColorBrush* brush;
        NativeCom.Check(context->CreateSolidColorBrush(&value, null, &brush));
        _owned.Add((nint)brush);
        return (ID2D1Brush*)brush;
    }
}
