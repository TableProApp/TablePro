using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using TablePro.Editor.Model;
using TablePro.Editor.Model.Vim;
using TablePro.Graphics;
using TablePro.Interop;
using Windows.Foundation;
using Windows.System;

namespace TablePro.Editor;

// A saved query's keyword or a built-in statement, filled in field by field as the macOS editor does
// (windows/docs/decisions/0056-snippets-with-tab-stops.md).
public sealed partial class SqlEditor
{
    private int _choiceGeneration;
    private MenuFlyout? _choiceMenu;

    public bool IsSnippetActive => _model.Snippet is not null;

    // start..end becomes the snippet's text as one undo step, with its first field selected. The template is in the
    // syntax every app reads (core ADR 0129); text with no field goes in as written with the caret it places.
    public void InsertSnippet(string template, int start, int end)
    {
        ArgumentNullException.ThrowIfNull(template);
        CloseCompletion();
        var snippet = ToEditorSnippet(SqlSnippet.Read(TextDocument.Normalize(template)));
        Edit(() => _model.InsertSnippet(snippet, start, end));
    }

    internal static EditorSnippet ToEditorSnippet(SqlSnippet read)
    {
        ArgumentNullException.ThrowIfNull(read);
        return new EditorSnippet(
            read.Text,
            [.. read.Fields.Select(field => new EditorSnippetField([.. field.Ranges.Select(ToSpan)], field.Choices))],
            read.Final is { } final ? ToSpan(final) : null);
    }

    private static SnippetSpan ToSpan(Range range) => new(range.Start.Value, range.End.Value - range.Start.Value);

    // After the completion list, so Tab still takes a completion. Escape also goes on to Vim, which leaves Insert mode.
    private bool HandleSnippetKey(VirtualKey key, bool control, bool shift, bool alt)
    {
        if (_model.Snippet is null || control || alt)
        {
            return false;
        }
        switch (key)
        {
            case VirtualKey.Tab when _vim is null || _vim.Mode.IsInsert():
                Edit(() =>
                {
                    if (shift)
                    {
                        _model.PreviousSnippetField();
                    }
                    else
                    {
                        _model.NextSnippetField();
                    }
                });
                return true;
            case VirtualKey.Escape:
                _model.EndSnippet();
                return _vim is null;
            default:
                return false;
        }
    }

    // Every move bumps the generation, so a menu still open for the field just left cannot fill this one.
    private void OnSnippetChanged()
    {
        Invalidate();
        _choiceGeneration++;
        _choiceMenu?.Hide();
        _choiceMenu = null;
        if (_model.Snippet is not { } snippet || snippet.CurrentChoices.Count == 0 || snippet.CurrentRanges.Count == 0)
        {
            return;
        }
        var generation = _choiceGeneration;
        var choices = snippet.CurrentChoices;
        var anchor = snippet.CurrentRanges[0].Start;
        // After the key that selected the field, as the macOS editor opens its menu.
        DispatcherQueue.TryEnqueueUi(() => ShowChoices(choices, anchor, generation));
    }

    private void ShowChoices(IReadOnlyList<string> choices, int anchor, int generation)
    {
        if (generation != _choiceGeneration || _disposed || !_loaded || XamlRoot is null)
        {
            return;
        }
        var menu = new MenuFlyout();
        foreach (var choice in choices)
        {
            var item = new MenuFlyoutItem { Text = choice };
            item.Click += (_, _) => PickChoice(choice, generation);
            menu.Items.Add(item);
        }
        _choiceMenu = menu;
        var caret = CaretRect(anchor);
        menu.ShowAt(this, new FlyoutShowOptions { Position = new Point(caret.X, caret.Bottom) });
    }

    // A pick that arrives after the snippet moved on, or ended, is dropped.
    private void PickChoice(string choice, int generation)
    {
        if (generation != _choiceGeneration || _model.Snippet is null)
        {
            return;
        }
        Edit(() => _model.ChooseSnippetValue(choice));
        Focus(FocusState.Programmatic);
    }

    // Each field's copies, outlined as the macOS editor marks them while a snippet is filled in.
    private List<SnippetSpan>? SnippetOutlines() => _model.Snippet?.AllRanges.ToList();
}
