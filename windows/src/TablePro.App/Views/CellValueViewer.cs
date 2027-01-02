using System.Runtime.InteropServices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Graphics;
using TablePro.Interop;
using Windows.Graphics.Imaging;
using Microsoft.Windows.Storage.Pickers;
using Windows.Storage.Streams;

namespace TablePro.App.Views;

// What came of a file put in a cell. OutgrowsSession: the change is too large for the session file, so only a save keeps
// it past a restart.
internal abstract record CellLoad
{
    private CellLoad()
    {
    }

    public sealed record Loaded(bool OutgrowsSession) : CellLoad;

    public sealed record Refused(string Message) : CellLoad;
}

// One cell's whole value: a picture where the system decodes the bytes, JSON laid out, the text, or a binary value's
// hex dump, with Save to file and Load from file for binary cells.
internal static class CellValueViewer
{
    private const double ViewerHeight = 400;

    // Wide enough for a 16-byte hex dump line (78 characters) at the default size.
    private const double ViewerWidth = 720;

    private const int DecodedSide = 2048;

    // A larger picture shows as its hex: the decode size bounds the pixels kept, not the work the codec does to make them.
    private const long MaximumPixels = 64L * 1024 * 1024;

    private enum Mode
    {
        Image,
        Json,
        EmbeddedJson,
        Uuid,
        Timestamp,
        Text,
        Hex,
    }

    public static async Task ShowAsync(
        FrameworkElement owner,
        CellValue value,
        Func<Task<ReadOnlyMemory<byte>?>>? readWhole = null,
        Func<ReadOnlyMemory<byte>, CellLoad>? setBytes = null)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(value);
        var current = value;
        var closed = false;
        var updatingBar = false;
        var shownCut = false;
        Picture? picture = current.IsWholeBinary && current.Bytes is { Length: > 0 } initialBytes
            ? await DecodeAsync(initialBytes.ToArray()).ConfigureAwait(true)
            : null;
        Image? image = null;
        try
        {
            var json = current.Json();
            var embeddedJson = json is null && current.Text is { } wholeText && !current.TextCut
                ? DisplayAs.ExtractEmbeddedJson(wholeText)
                : null;
            IReadOnlyList<DisplayAsEntry> uuidForms = current.Bytes is { } rawBytes && current.IsWholeBinary && rawBytes.Length == 16
                ? DisplayAs.UuidFromBytes(rawBytes.Span)
                : current.Text is { } uuidCandidate && !current.TextCut
                    ? DisplayAs.UuidFromText(uuidCandidate)
                    : [];
            var detectedTimestamp = current.Text is { } tsCandidate && !current.TextCut
                ? DisplayAs.DetectTimestampUnit(tsCandidate)
                : null;
            var swappedTimeBox = new CheckBox
            {
                Content = Strings.Get("ValueViewerUuidSwappedTime"),
                Visibility = Visibility.Collapsed,
            };
            AutomationProperties.SetAutomationId(swappedTimeBox, "ValueViewerUuidSwappedTime");
            var bar = new SelectorBar();
            AutomationProperties.SetName(bar, Strings.Get("ValueViewerModes"));
            AutomationProperties.SetAutomationId(bar, "ValueViewerModes");

            var notice = new InfoBar
            {
                IsClosable = false,
                Severity = InfoBarSeverity.Informational,
                Message = Strings.Get("ValueViewerCut"),
            };
            AutomationProperties.SetAutomationId(notice, "ValueViewerNotice");
            var text = new TextBox
            {
                IsReadOnly = true,
                AcceptsReturn = true,
                IsSpellCheckEnabled = false,
                TextWrapping = TextWrapping.Wrap,
                FontFamily = new FontFamily("Cascadia Mono, Consolas, Courier New"),
                Height = ViewerHeight,
                // NULL and DEFAULT are no text, so they show as the grid words them, apart from a value that reads so.
                PlaceholderText = current.IsDefault
                    ? Strings.Get("GridDefaultText")
                    : current.IsNull ? Strings.Get("GridMenuNull") : string.Empty,
            };
            ScrollViewer.SetVerticalScrollBarVisibility(text, ScrollBarVisibility.Auto);
            AutomationProperties.SetName(text, current.Column);
            AutomationProperties.SetAutomationId(text, "ValueViewerText");
            // A picture smaller than the viewer shows at its own size, a larger one fits.
            image = new Image
            {
                Source = picture?.Source,
                Stretch = Stretch.Uniform,
                HorizontalAlignment = HorizontalAlignment.Left,
                MaxWidth = picture?.Width ?? 0,
                MaxHeight = Math.Min(ViewerHeight, picture?.Height ?? 0),
            };
            AutomationProperties.SetName(image, current.Column);
            AutomationProperties.SetAutomationId(image, "ValueViewerImage");
            var copy = new Button { Content = Strings.Get("ValueViewerCopy"), IsEnabled = current.CanCopy };
            AutomationProperties.SetAutomationId(copy, "ValueViewerCopy");
            var saveFile = new Button
            {
                Content = Strings.Get("ValueViewerSaveFile"),
                Visibility = current.Bytes is not null ? Visibility.Visible : Visibility.Collapsed,
                IsEnabled = current.Bytes is not null,
            };
            AutomationProperties.SetAutomationId(saveFile, "ValueViewerSaveFile");
            var loadFile = new Button
            {
                Content = Strings.Get("ValueViewerLoadFile"),
                Visibility = setBytes is not null ? Visibility.Visible : Visibility.Collapsed,
            };
            AutomationProperties.SetAutomationId(loadFile, "ValueViewerLoadFile");

            // Copy takes what the chosen view shows, so the clipboard matches its layout and what it says was cut; a
            // picture copies as one, and a dump as plain hex.
            string? copied = null;
            copy.Click += async (_, _) =>
            {
                if (copied is null && current.IsWholeBinary && current.Bytes is { } picked)
                {
                    await CopyPictureAsync(picked.ToArray(), notice).ConfigureAwait(true);
                }
                else
                {
                    Copy(copied ?? current.CopyText() ?? string.Empty, notice);
                }
            };
            // What the bar said of the view goes along with what it says next.
            string WithCut(string message) => shownCut ? message + " " + Strings.Get("ValueViewerCut") : message;

            // One file at a time, and a picker already open takes no second one.
            void SetWorking(bool working)
            {
                saveFile.IsEnabled = !working && current.Bytes is not null;
                loadFile.IsEnabled = !working;
            }

            saveFile.Click += async (_, _) =>
            {
                if (owner.XamlRoot is not { } root || current.Bytes is not { } shownBytes)
                {
                    return;
                }

                SetWorking(true);
                try
                {
                    var extension = CellBinaryFile.Extension(shownBytes.Span);
                    var picker = new FileSavePicker(root.ContentIslandEnvironment.AppWindowId)
                    {
                        SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
                        SuggestedFileName = Strings.Get("ValueViewerDefaultFileName") + extension,
                    };
                    if (extension != CellBinaryFile.UnknownExtension)
                    {
                        picker.FileTypeChoices.Add(
                            Strings.Format("ValueViewerPictureFile", extension[1..].ToUpperInvariant()), [extension]);
                    }

                    picker.FileTypeChoices.Add(
                        Strings.Get("ValueViewerBinaryFile"), [CellBinaryFile.UnknownExtension]);
                    if (await picker.PickSaveFileAsync() is not { Path: { } path })
                    {
                        return;
                    }

                    var failure = await SaveAsync(path).ConfigureAwait(true);
                    if (!closed)
                    {
                        Tell(
                            notice,
                            failure is null ? InfoBarSeverity.Success : InfoBarSeverity.Warning,
                            WithCut(failure ?? Strings.Format("ValueViewerSaved", Path.GetFileName(path))));
                    }
                    else if (failure is not null)
                    {
                        await FileDialogs.ShowSaveFailedAsync(owner, path, failure).ConfigureAwait(true);
                    }
                }
                finally
                {
                    SetWorking(false);
                }
            };

            // Null once the file holds the whole value, otherwise why it doesn't.
            async Task<string?> SaveAsync(string path)
            {
                var whole = current.IsWholeBinary || readWhole is null
                    ? current.Bytes
                    : await readWhole().ConfigureAwait(true);
                if (whole is not { } bytes || bytes.Length != current.ByteLength)
                {
                    return Strings.Get("ValueViewerSaveUnavailable");
                }

                try
                {
                    await Task.Run(() => CellBinaryFile.Write(path, bytes.Span)).ConfigureAwait(true);
                    return null;
                }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException)
                {
                    return FileDialogs.SaveFailure(error);
                }
                catch (Exception error) when (error is InvalidOperationException or NotSupportedException)
                {
                    return Strings.Get("ValueViewerSaveFailed");
                }
            }

            void Show(Mode mode)
            {
                swappedTimeBox.Visibility = mode == Mode.Uuid && current.IsWholeBinary && current.Bytes is { Length: 16 }
                    ? Visibility.Visible
                    : Visibility.Collapsed;
                var (shown, cut) = mode switch
                {
                    Mode.Json => json!.Value,
                    Mode.EmbeddedJson => (embeddedJson ?? string.Empty, false),
                    Mode.Uuid => (FormatUuidEntries(current, uuidForms, swappedTimeBox.IsChecked == true), false),
                    Mode.Timestamp => (FormatTimestampEntries(current.Text ?? string.Empty, detectedTimestamp), false),
                    Mode.Hex => current.Dump(),
                    Mode.Text => (current.Text ?? string.Empty, current.TextCut),
                    _ => (string.Empty, false),
                };
                // A wrapped line would break the dump's columns.
                var columns = mode == Mode.Hex;
                text.TextWrapping = columns ? TextWrapping.NoWrap : TextWrapping.Wrap;
                ScrollViewer.SetHorizontalScrollBarVisibility(
                    text, columns ? ScrollBarVisibility.Auto : ScrollBarVisibility.Disabled);
                image.Visibility = mode == Mode.Image ? Visibility.Visible : Visibility.Collapsed;
                text.Visibility = mode == Mode.Image ? Visibility.Collapsed : Visibility.Visible;
                text.Text = shown;
                copied = mode switch
                {
                    Mode.Image => null,
                    Mode.Hex => current.CopyText(),
                    _ => shown,
                };
                notice.Severity = InfoBarSeverity.Informational;
                notice.Message = Strings.Get("ValueViewerCut");
                notice.IsOpen = cut;
                shownCut = cut;
            }

            void RebuildModes()
            {
                var modes = new List<Mode>();
                if (picture is not null)
                {
                    modes.Add(Mode.Image);
                }

                if (json is not null)
                {
                    modes.Add(Mode.Json);
                }
                else if (embeddedJson is not null)
                {
                    modes.Add(Mode.EmbeddedJson);
                }

                // Keep Text/Hex ahead of heuristic UUID/Timestamp modes so 16-byte hashes or 10-digit IDs open normally.
                modes.Add(current.Bytes is null ? Mode.Text : Mode.Hex);

                if (uuidForms.Count > 0)
                {
                    modes.Add(Mode.Uuid);
                }

                if (detectedTimestamp is not null)
                {
                    modes.Add(Mode.Timestamp);
                }
                bar.Items.Clear();
                foreach (var mode in modes)
                {
                    var item = new SelectorBarItem { Text = Strings.Get("ValueViewer" + mode), Tag = mode };
                    AutomationProperties.SetAutomationId(item, "ValueViewer" + mode + "Item");
                    bar.Items.Add(item);
                }

                bar.Visibility = modes.Count > 1 ? Visibility.Visible : Visibility.Collapsed;
                updatingBar = true;
                try
                {
                    bar.SelectedItem = bar.Items[0];
                }
                finally
                {
                    updatingBar = false;
                }

                Show(modes[0]);
            }

            loadFile.Click += async (_, _) =>
            {
                if (owner.XamlRoot is not { } root || setBytes is null)
                {
                    return;
                }

                SetWorking(true);
                try
                {
                    var picker = new FileOpenPicker(root.ContentIslandEnvironment.AppWindowId)
                    {
                        SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
                    };
                    picker.FileTypeFilter.Add("*");
                    if (await picker.PickSingleFileAsync() is not { Path: { } path } || closed)
                    {
                        return;
                    }

                    var read = await Task.Run(() => CellBinaryFile.Read(path)).ConfigureAwait(true);
                    if (closed)
                    {
                        return;
                    }

                    switch (read)
                    {
                        case BinaryFileRead.TooLarge tooLarge:
                            Tell(
                                notice,
                                InfoBarSeverity.Warning,
                                Strings.Format("ValueViewerFileTooLarge", tooLarge.LimitBytes / (1024 * 1024)));
                            break;
                        case BinaryFileRead.Ok ok:
                            await LoadAsync(ok.Bytes, Path.GetFileName(path)).ConfigureAwait(true);
                            break;
                        default:
                            Tell(notice, InfoBarSeverity.Warning, Strings.Get("ValueViewerLoadFailed"));
                            break;
                    }
                }
                finally
                {
                    SetWorking(false);
                }
            };

            async Task LoadAsync(ReadOnlyMemory<byte> bytes, string file)
            {
                var load = setBytes(bytes);
                if (load is CellLoad.Refused refused)
                {
                    Tell(notice, InfoBarSeverity.Warning, refused.Message);
                    return;
                }

                var decoded = bytes.Length > 0 ? await DecodeAsync(bytes.ToArray()).ConfigureAwait(true) : null;
                if (closed)
                {
                    decoded?.Dispose();
                    return;
                }

                var previous = picture;
                picture = decoded;
                current = new CellValue(current.Column, null, false, bytes, bytes.Length, IsDefault: false);
                json = null;
                embeddedJson = null;
                detectedTimestamp = null;
                uuidForms = bytes.Length == 16 ? DisplayAs.UuidFromBytes(bytes.Span) : [];
                updatingBar = true;
                try
                {
                    swappedTimeBox.IsChecked = false;
                }
                finally
                {
                    updatingBar = false;
                }
                text.PlaceholderText = string.Empty;
                image.Source = picture?.Source;
                image.MaxWidth = picture?.Width ?? 0;
                image.MaxHeight = Math.Min(ViewerHeight, picture?.Height ?? 0);
                previous?.Dispose();
                copy.IsEnabled = current.CanCopy;
                saveFile.Visibility = Visibility.Visible;
                RebuildModes();
                var outgrows = load is CellLoad.Loaded { OutgrowsSession: true };
                Tell(
                    notice,
                    outgrows ? InfoBarSeverity.Warning : InfoBarSeverity.Success,
                    WithCut(Strings.Format(outgrows ? "ValueViewerLoadedOutgrown" : "ValueViewerLoaded", file)));
            }

            bar.SelectionChanged += (sender, _) =>
            {
                if (!updatingBar && sender.SelectedItem?.Tag is Mode mode)
                {
                    Show(mode);
                }
            };
            swappedTimeBox.Checked += (_, _) =>
            {
                if (!updatingBar && bar.SelectedItem?.Tag is Mode.Uuid)
                {
                    Show(Mode.Uuid);
                }
            };
            swappedTimeBox.Unchecked += (_, _) =>
            {
                if (!updatingBar && bar.SelectedItem?.Tag is Mode.Uuid)
                {
                    Show(Mode.Uuid);
                }
            };
            RebuildModes();

            var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, VerticalAlignment = VerticalAlignment.Center };
            actions.Children.Add(loadFile);
            actions.Children.Add(saveFile);
            actions.Children.Add(copy);
            var top = new Grid { ColumnSpacing = 12 };
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            top.Children.Add(bar);
            Grid.SetColumn(actions, 1);
            top.Children.Add(actions);
            var content = new StackPanel { Spacing = 8 };
            content.Children.Add(top);
            content.Children.Add(swappedTimeBox);
            content.Children.Add(notice);
            content.Children.Add(image);
            content.Children.Add(text);

            var dialog = new ContentDialog
            {
                RequestedTheme = owner.ActualTheme,
                Title = Strings.Format("ValueViewerTitle", current.Column),
                // As wide as the dialog lets it be, whichever view shows.
                Content = new FieldGrid { Children = { content } },
                CloseButtonText = Strings.Get("ValueViewerClose"),
                DefaultButton = ContentDialogButton.Close,
            };
            // ContentDialog caps its width at 548 by default, too narrow for a value.
            dialog.Resources["ContentDialogMaxWidth"] = ViewerWidth + 48;
            AutomationProperties.SetAutomationId(dialog, "ValueViewer");
            await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        }
        finally
        {
            closed = true;
            if (image is not null)
            {
                image.Source = null;
            }

            picture?.Dispose();
        }
    }

    private static string FormatUuidEntries(
        CellValue current,
        IReadOnlyList<DisplayAsEntry> fallback,
        bool swappedTime)
    {
        var entries = swappedTime && current.IsWholeBinary && current.Bytes is { Length: 16 } bytes
            ? DisplayAs.UuidFromBytes(bytes.Span, swappedTime: true)
            : fallback;
        return string.Join('\n', entries.Select(entry => $"{UuidLabel(entry.Label)}: {entry.Value}"));
    }

    private static string UuidLabel(string label)
    {
        var key = label switch
        {
            "Hyphenated" => "ValueViewerUuidForm_Hyphenated",
            "Uppercase" => "ValueViewerUuidForm_Uppercase",
            "Compact" => "ValueViewerUuidForm_Compact",
            "Compact uppercase" => "ValueViewerUuidForm_CompactUpper",
            "Braced" => "ValueViewerUuidForm_Braced",
            "URN" => "ValueViewerUuidForm_Urn",
            "Swapped-time hex" => "ValueViewerUuidForm_SwappedTimeHex",
            "Base64" => "ValueViewerUuidForm_Base64",
            _ => null,
        };
        return key is null ? label : Strings.Get(key);
    }

    private static string FormatTimestampEntries(string text, TimestampUnit? detected)
    {
        TimestampUnit[] units =
        [
            TimestampUnit.Seconds,
            TimestampUnit.Milliseconds,
            TimestampUnit.Microseconds,
            TimestampUnit.Nanoseconds,
        ];
        var ordered = detected is { } first
            ? units.OrderByDescending(unit => unit == first).ToArray()
            : units;
        var lines = new List<string>(ordered.Length);
        foreach (var unit in ordered)
        {
            if (DisplayAs.FormatUnixTimestamp(text, unit) is { } formatted)
            {
                lines.Add($"{Strings.Get("ValueViewerTimestampUnit_" + unit)}: {formatted}");
            }
        }

        return string.Join('\n', lines);
    }

    private static void Copy(string text, InfoBar notice)
    {
        if (!ClipboardText.TrySet(text))
        {
            ShowCopyFailed(notice);
        }
    }

    private static async Task CopyPictureAsync(byte[] bytes, InfoBar notice)
    {
        using var stream = new InMemoryRandomAccessStream();
        using (var writer = new DataWriter(stream))
        {
            writer.WriteBytes(bytes);
            await writer.StoreAsync();
            writer.DetachStream();
        }

        stream.Seek(0);
        if (!ClipboardText.TrySetPicture(RandomAccessStreamReference.CreateFromStream(stream)))
        {
            ShowCopyFailed(notice);
        }
    }

    private static void ShowCopyFailed(InfoBar notice) =>
        Tell(notice, InfoBarSeverity.Warning, Strings.Get("ValueViewerCopyFailed"));

    // Closed first, since Narrator reads the bar as it opens and not when its message changes.
    private static void Tell(InfoBar notice, InfoBarSeverity severity, string message)
    {
        notice.IsOpen = false;
        notice.Severity = severity;
        notice.Message = message;
        notice.IsOpen = true;
    }

    // Null where no codec on the system reads the bytes as an image, or the image is too large to decode here. Only
    // the first frame is decoded, through the frame's own size: an animated GIF's canvas can be far larger than its
    // frames, and BitmapImage would allocate the canvas.
    private static async Task<Picture?> DecodeAsync(byte[] bytes)
    {
        using var stream = new InMemoryRandomAccessStream();
        using (var writer = new DataWriter(stream))
        {
            writer.WriteBytes(bytes);
            await writer.StoreAsync();
            writer.DetachStream();
        }

        try
        {
            stream.Seek(0);
            var decoder = await BitmapDecoder.CreateAsync(stream);
            var (width, height) = (decoder.PixelWidth, decoder.PixelHeight);
            if (width == 0 || height == 0 || (long)width * height > MaximumPixels)
            {
                return null;
            }

            // A picture larger than the viewer is decoded at a size it can show, its longer side bounded.
            var scale = Math.Min(1.0, (double)DecodedSide / Math.Max(width, height));
            var transform = new BitmapTransform
            {
                ScaledWidth = Math.Max(1u, (uint)Math.Round(width * scale)),
                ScaledHeight = Math.Max(1u, (uint)Math.Round(height * scale)),
                InterpolationMode = BitmapInterpolationMode.Fant,
            };
            using var bitmap = await decoder.GetSoftwareBitmapAsync(
                BitmapPixelFormat.Bgra8,
                BitmapAlphaMode.Premultiplied,
                transform,
                ExifOrientationMode.RespectExifOrientation,
                ColorManagementMode.ColorManageToSRgb);
            var source = new SoftwareBitmapSource();
            try
            {
                await source.SetBitmapAsync(bitmap);
            }
            catch
            {
                source.Dispose();
                throw;
            }

            return new Picture(source, bitmap.PixelWidth, bitmap.PixelHeight);
        }
        catch (Exception error) when (error is COMException or ArgumentException or OutOfMemoryException)
        {
            return null;
        }
    }

    private sealed record Picture(SoftwareBitmapSource Source, int Width, int Height) : IDisposable
    {
        public void Dispose() => Source.Dispose();
    }
}
