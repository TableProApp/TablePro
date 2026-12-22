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

        // A submenu's items are not in the tree until it opens, so the window's content holds their keys and runs them.
        foreach (var accelerator in _submenuKeys)
        {
            Root.KeyboardAccelerators.Remove(accelerator);
        }

        _submenuKeys.Clear();
        Root.KeyboardAcceleratorPlacementMode = KeyboardAcceleratorPlacementMode.Hidden;
        foreach (var (item, action) in SubmenuAcceleratedItems())
        {
            foreach (var accelerator in Accelerators(keymap, action))
            {
                var target = item;
                accelerator.Invoked += (_, args) =>
                {
                    if (target.IsEnabled)
                    {
                        args.Handled = true;
                        PaletteCommands.Run(target);
                    }
                };
                Root.KeyboardAccelerators.Add(accelerator);
                _submenuKeys.Add(accelerator);
            }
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
