using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Automation.Provider;
using Microsoft.UI.Xaml.Automation.Text;
using TablePro.Graphics;
using Windows.Foundation;

namespace TablePro.Terminal.Automation;

// The Text pattern over the screen the control drew, with offsets in UTF-16 from the core's text model, and the new
// lines read out as notifications (core render.md 4.4). History is read by scrolling it into view.
internal sealed partial class TerminalAutomationPeer(TerminalControl terminal) : FrameworkElementAutomationPeer(terminal), ITextProvider2
{
    internal TerminalControl Terminal { get; } = terminal;

    internal string Text => Terminal.View?.Text ?? string.Empty;

    public ITextRangeProvider DocumentRange => new TerminalTextRange(this, 0, Text.Length);

    public SupportedTextSelection SupportedTextSelection => SupportedTextSelection.Single;

    // With nothing selected, the caret as an empty range, as the Text pattern's clients look for it.
    public ITextRangeProvider[] GetSelection() =>
        Terminal.View?.Selection is { } selection
            ? [new TerminalTextRange(this, selection.Start, selection.End)]
            : Terminal.View?.Caret is { } caret
                ? [new TerminalTextRange(this, caret, caret)]
                : [];

    public ITextRangeProvider[] GetVisibleRanges() => [DocumentRange];

    public ITextRangeProvider RangeFromChild(IRawElementProviderSimple childElement) => DocumentRange;

    public ITextRangeProvider RangeFromPoint(Point screenLocation)
    {
        var offset = Terminal.OffsetAt(Terminal.FromUiaClient(screenLocation)) ?? 0;
        return new TerminalTextRange(this, offset, offset);
    }

    public ITextRangeProvider RangeFromAnnotation(IRawElementProviderSimple annotationElement) => DocumentRange;

    public ITextRangeProvider GetCaretRange(out bool isActive)
    {
        isActive = Terminal.FocusState != Microsoft.UI.Xaml.FocusState.Unfocused;
        var caret = Terminal.View?.Caret ?? 0;
        return new TerminalTextRange(this, caret, caret);
    }

    internal IRawElementProviderSimple Provider => ProviderFromPeer(this);

    internal void RaiseTextChanged()
    {
        if (ListenerExists(AutomationEvents.TextPatternOnTextChanged))
        {
            RaiseAutomationEvent(AutomationEvents.TextPatternOnTextChanged);
        }
    }

    internal void RaiseSelectionChanged()
    {
        if (ListenerExists(AutomationEvents.TextPatternOnTextSelectionChanged))
        {
            RaiseAutomationEvent(AutomationEvents.TextPatternOnTextSelectionChanged);
        }
    }

    // New output, said once and in order, as the macOS and Linux views announce it.
    internal void Announce(string text)
    {
        if (!string.IsNullOrWhiteSpace(text))
        {
            RaiseNotificationEvent(
                AutomationNotificationKind.ActionCompleted,
                AutomationNotificationProcessing.All,
                text,
                "TerminalTextOutput");
        }
    }

    protected override object GetPatternCore(PatternInterface patternInterface) =>
        patternInterface is PatternInterface.Text or PatternInterface.Text2 ? this : base.GetPatternCore(patternInterface);

    protected override AutomationControlType GetAutomationControlTypeCore() => AutomationControlType.Text;

    protected override string GetClassNameCore() => nameof(TerminalControl);

    protected override AutomationLiveSetting GetLiveSettingCore() => AutomationLiveSetting.Polite;

    protected override string GetNameCore()
    {
        var name = base.GetNameCore();
        return string.IsNullOrEmpty(name) ? HostStrings.Get("TerminalAutomationName") : name;
    }
}
