using System.Collections.ObjectModel;

namespace TablePro.App.Views;

// Partial, so C#/WinRT builds the vector an ItemsRepeater takes; a plain ObservableCollection<object> has none.
internal sealed partial class ExpanderItems : ObservableCollection<object>;
