using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Editor.Model;
using Windows.System;

namespace TablePro.App;

// The menu's keys, set from the keymap in each window.
public sealed partial class MainWindow
{
    // An accelerator sits on one element, so each window sets its own; every keyed item gets a label, a space for none.
    private void ShowKeys()
    {
        var keymap = DisplaySettings.Keymap;
        if (ReferenceEquals(_keysShown, keymap))
        {
            return;
        }

        _keysShown = keymap;
        ToolTipService.SetToolTip(SidebarToggleButton, DisplaySettings.Tip(Strings.Get("ObjectPaneTip"), "toggleTableBrowser"));
        foreach (var (item, action) in KeyedItems())
        {
            item.KeyboardAcceleratorTextOverride = DisplaySettings.KeyLabel(action);
        }

        foreach (var (item, action) in AcceleratedItems())
        {
            item.KeyboardAccelerators.Clear();
            foreach (var accelerator in Accelerators(keymap, action))
            {
                item.KeyboardAccelerators.Add(accelerator);
            }
        }

        // A submenu's items are not in the tree until it opens, and the panes' keys have no item, so the window's content
        // holds them and runs them.
        foreach (var accelerator in _rootKeys)
        {
            Root.KeyboardAccelerators.Remove(accelerator);
        }

        _rootKeys.Clear();
        Root.KeyboardAcceleratorPlacementMode = KeyboardAcceleratorPlacementMode.Hidden;
        foreach (var (item, action) in SubmenuAcceleratedItems())
        {
            AddRootKeys(keymap, action, () => item.IsEnabled, () => PaletteCommands.Run(item));
        }

        AddRootKeys(keymap, "focusNextPane", () => NothingOver, () => StepPane(1));
        AddRootKeys(keymap, "focusPreviousPane", () => NothingOver, () => StepPane(-1));
    }

    private void AddRootKeys(EffectiveKeymap keymap, string action, Func<bool> canRun, Action run)
    {
        foreach (var accelerator in Accelerators(keymap, action))
        {
            accelerator.Invoked += (_, args) =>
            {
                if (canRun())
                {
                    args.Handled = true;
                    run();
                }
            };
            Root.KeyboardAccelerators.Add(accelerator);
            _rootKeys.Add(accelerator);
        }
    }

    // The palette and a dialog keep the keyboard until they close.
    private bool NothingOver => _palette is not { IsOpen: true } && !WindowDialogs.IsOpen(Root.XamlRoot);

    // TabView answers these only while the focus is in its strip. The window's content answers them from anywhere, and
    // TabView's own go, so one press never runs twice.
    private void AddTabKeys()
    {
        TitleBarTabs.KeyboardAccelerators.Clear();
        AddTabKey(VirtualKey.Tab, VirtualKeyModifiers.Control, () => StepTab(1));
        AddTabKey(VirtualKey.Tab, VirtualKeyModifiers.Control | VirtualKeyModifiers.Shift, () => StepTab(-1));
        AddTabKey(VirtualKey.F4, VirtualKeyModifiers.Control, () =>
        {
            if (MenuCloseTab.IsEnabled)
            {
                Workspace?.CloseActiveTab();
            }
        });
    }

    private void AddTabKey(VirtualKey key, VirtualKeyModifiers modifiers, Action run)
    {
        var accelerator = new KeyboardAccelerator { Key = key, Modifiers = modifiers };
        accelerator.Invoked += (_, args) =>
        {
            if (TitleBarTabs.Visibility == Visibility.Visible && NothingOver)
            {
                args.Handled = true;
                run();
            }
        };
        Root.KeyboardAccelerators.Add(accelerator);
    }

    // Every connection's tabs in the order the strip shows them.
    private void StepTab(int step)
    {
        var next = TabStrip.Step(TitleBarTabs.SelectedIndex, TitleBarTabs.TabItems.Count, step);
        if (next >= 0 && next != TitleBarTabs.SelectedIndex)
        {
            TitleBarTabs.SelectedIndex = next;
        }
    }

    private static IEnumerable<KeyboardAccelerator> Accelerators(EffectiveKeymap keymap, string action)
    {
        foreach (var chord in keymap.KeysOf(action))
        {
            if (EditorKey.VirtualKeyOf(chord.Key) is { } code)
            {
                yield return new KeyboardAccelerator
                {
                    Key = (VirtualKey)code,
                    Modifiers = (chord.Control ? VirtualKeyModifiers.Control : VirtualKeyModifiers.None)
                        | (chord.Alt ? VirtualKeyModifiers.Menu : VirtualKeyModifiers.None)
                        | (chord.Shift ? VirtualKeyModifiers.Shift : VirtualKeyModifiers.None),
                };
            }
        }
    }

    // The menu items whose keys the keymap sets; MenuDocumentation keeps F1, which no preset moves.
    private (MenuFlyoutItem Item, string Action)[] AcceleratedItems() =>
    [
        (MenuNewConnection, "newConnection"),
        (MenuOpenFile, "openFile"),
        (MenuCommandPalette, "quickSwitcher"),
        (MenuNewQueryTab, "newTab"),
        (MenuCloseTab, "closeTab"),
        (MenuReopenTab, "reopenClosedTab"),
        (MenuSaveChanges, "saveChanges"),
        (MenuSaveAs, "saveAs"),
        (MenuDiscardChanges, "discardChanges"),
        (MenuExportResults, "exportResults"),
        (MenuSettings, "showSettings"),
        (MenuAddRow, "addRow"),
        (MenuDuplicateRow, "duplicateRow"),
        (MenuPreviewSql, "previewSQL"),
        (MenuShowConnections, "manageConnections"),
        (MenuShowObjects, "toggleTableBrowser"),
        (MenuFilterObjects, "focusSidebarSearch"),
        (MenuShowHistory, "toggleHistory"),
        (MenuRefresh, "refresh"),
        (MenuSwitchDatabase, "openDatabase"),
        (MenuRun, "executeAllStatements"),
        (MenuRunStatement, "executeQuery"),
        (MenuStop, "cancelQuery"),
        (MenuFilterRows, "toggleFilters"),
        (MenuCopyWithHeaders, "copyWithHeaders"),
    ];

    // Keyed items in a submenu, which the palette leaves out: their text names a format, not the command.
    private (MenuFlyoutItem Item, string Action)[] SubmenuAcceleratedItems() =>
    [
        (MenuCopyAsJson, "copyAsJson"),
    ];

    // The editor, the grid and Windows answer these keys themselves, so their items only name them.
    private (MenuFlyoutItem Item, string Action)[] KeyedItems() =>
    [
        .. AcceleratedItems(),
        .. SubmenuAcceleratedItems(),
        (MenuUndo, "undo"),
        (MenuRedo, "redo"),
        (MenuCut, "cut"),
        (MenuCopy, "copy"),
        (MenuPaste, "paste"),
        (MenuSelectAll, "selectAll"),
        (MenuFind, "find"),
        (MenuReplace, "findAndReplace"),
        (MenuFormatQuery, "formatQuery"),
        (MenuDeleteRows, "delete"),
    ];
}
