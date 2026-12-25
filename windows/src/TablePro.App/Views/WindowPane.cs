using Microsoft.UI.Xaml;

namespace TablePro.App.Views;

// A part of the window F6 moves to: what holds it, and what gives it the keyboard where it knows a better place than its
// first control.
internal sealed record WindowPane(DependencyObject Root, Action? Focus = null);
