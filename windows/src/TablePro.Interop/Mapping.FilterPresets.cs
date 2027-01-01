using System.Globalization;
using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

internal static partial class Mapping
{
    public static FilterPreset Preset(Native.FilterPresetRecord preset) => new(
        Guid.TryParse(preset.Id, CultureInfo.InvariantCulture, out var id) ? id : Guid.NewGuid(),
        preset.Name,
        Filter(preset.Filter),
        preset.CreatedAtMs);

    public static Native.FilterPresetRecord Preset(FilterPreset preset)
    {
        ArgumentNullException.ThrowIfNull(preset);
        return new Native.FilterPresetRecord(
            preset.Id.ToString("D"),
            preset.Name,
            Filter(preset.Filter),
            preset.CreatedAtMs);
    }
}
