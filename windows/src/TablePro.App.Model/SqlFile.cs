using System.Security.AccessControl;
using System.Text;

namespace TablePro.App.Model;

public enum SqlFileEncoding
{
    Utf8,
    Utf16LittleEndian,
    Utf16BigEndian,
    Utf32LittleEndian,
    Utf32BigEndian,
    Latin1,
}

// How a file's text was stored, so a save writes it back the same way.
public sealed record SqlFileFormat(SqlFileEncoding Encoding, bool ByteOrderMark)
{
    // What Save As writes.
    public static SqlFileFormat Utf8 { get; } = new(SqlFileEncoding.Utf8, ByteOrderMark: false);
}

// The file as it was read or written last; a write elsewhere, or an older copy restored over it, changes it.
public readonly record struct SqlFileStamp(DateTime LastWriteUtc, long Length);

public sealed record SqlFileRead(string Text, SqlFileFormat Format, SqlFileStamp Stamp);

// What a file tab opens with: its text, the file as last read or saved, and whether that read's text is unknown.
public sealed record SqlFileOpening(string Text, SqlFileRead? Baseline, bool BaselineUnknown)
{
    // A tab saved clean shows the file as it is now. One with unsaved text keeps it; a file written while the app was
    // closed then has a baseline whose text is unknown, so the tab reads as changed on disk and a save asks first.
    public static SqlFileOpening Restored(
        string sessionText,
        SqlFileStamp? savedStamp,
        bool unsaved,
        Func<SqlFileRead?> read)
    {
        ArgumentNullException.ThrowIfNull(sessionText);
        ArgumentNullException.ThrowIfNull(read);
        if (read() is not { } disk)
        {
            return new(sessionText, null, false);
        }

        if (!unsaved)
        {
            return new(disk.Text, disk, false);
        }

        // With no stamp kept, as when the file was gone at the last launch, what is there now is not what was saved.
        return savedStamp is { } stamp && stamp == disk.Stamp
            ? new(sessionText, disk, false)
            : new(sessionText, disk with { Stamp = savedStamp ?? default }, true);
    }
}

// The text holds a character the file's encoding cannot store, so the file was left as it was.
public sealed class SqlFileEncodingException : IOException
{
    public SqlFileEncodingException(string filePath, SqlFileEncoding encoding, string character, Exception inner)
        : base($"{filePath} cannot store {character} in {encoding}.", inner)
    {
        FilePath = filePath;
        FileEncoding = encoding;
        Character = character;
    }

    public string FilePath { get; }

    public SqlFileEncoding FileEncoding { get; }

    public string Character { get; }
}

// Another program wrote the file while it was being saved, so its text was left in place.
public sealed class SqlFileChangedException(string filePath) : IOException($"{filePath} changed while it was being saved.");

// Nothing can be created in the file's folder, where a save writes first, so the file was left as it was.
public sealed class SqlFileFolderException(string folder, Exception inner)
    : IOException($"No file can be created in {folder}.", inner)
{
    public string Folder { get; } = folder;
}

// The file was gone before its new version could take its name, so the one beside it is the only copy.
public sealed class SqlFileLeftBesideException(string writtenPath, Exception inner)
    : IOException($"The file is in {writtenPath}.", inner)
{
    public string WrittenPath { get; } = writtenPath;
}

// The encoding comes from the byte order mark, else strict UTF-8, else Latin-1, which takes any bytes.
public static class SqlFile
{
    private static readonly UTF8Encoding StrictUtf8 = new(false, throwOnInvalidBytes: true);

    // UTF-32 LE before UTF-16 LE, since its mark starts with UTF-16 LE's.
    private static readonly SqlFileEncoding[] MarkOrder =
    [
        SqlFileEncoding.Utf32LittleEndian,
        SqlFileEncoding.Utf32BigEndian,
        SqlFileEncoding.Utf8,
        SqlFileEncoding.Utf16LittleEndian,
        SqlFileEncoding.Utf16BigEndian,
    ];

    public static SqlFileRead Read(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        var (stamp, bytes) = HeldFile.Retry(() =>
        {
            // Windows lets no program write or replace the file while this is open, so the stamp is that of these bytes.
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            // Taken before the bytes, so elsewhere a write in between reads as a change later rather than going unseen.
            var stamp = Stamp(path) ?? throw new FileNotFoundException(null, path);
            using var bytes = new MemoryStream();
            stream.CopyTo(bytes);
            return (stamp, bytes.ToArray());
        });
        var (text, format) = Decode(bytes);
        return new SqlFileRead(text, format, stamp);
    }

    public static (string Text, SqlFileFormat Format) Decode(ReadOnlySpan<byte> bytes)
    {
        foreach (var encoding in MarkOrder)
        {
            var mark = Mark(encoding);
            if (bytes.StartsWith(mark))
            {
                return (ReadingEncoding(encoding).GetString(bytes[mark.Length..]), new SqlFileFormat(encoding, true));
            }
        }

        try
        {
            return (StrictUtf8.GetString(bytes), SqlFileFormat.Utf8);
        }
        catch (DecoderFallbackException)
        {
            return (Encoding.Latin1.GetString(bytes), new SqlFileFormat(SqlFileEncoding.Latin1, false));
        }
    }

    // Written beside the file, then moved over it, so a failed write leaves the old file whole. `replaces` is the version
    // the caller means to overwrite; without it, the one there now.
    public static SqlFileStamp Write(string path, string text, SqlFileFormat format, SqlFileStamp? replaces = null)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        ArgumentNullException.ThrowIfNull(text);
        ArgumentNullException.ThrowIfNull(format);
        byte[] body;
        try
        {
            body = WritingEncoding(format.Encoding).GetBytes(text);
        }
        catch (EncoderFallbackException exception)
        {
            throw new SqlFileEncodingException(path, format.Encoding, Unstorable(exception), exception);
        }

        var full = Target(path);
        WriteBeside(full, format.ByteOrderMark ? Mark(format.Encoding) : [], body, replaces ?? Stamp(full));
        return Stamp(full) ?? throw new FileNotFoundException(null, full);
    }

    // A failed write leaves the file at `full` as it was, and nothing beside it.
    internal static void WriteBeside(string full, ReadOnlySpan<byte> mark, ReadOnlySpan<byte> body, SqlFileStamp? replaced)
    {
        var temporary = Path.Combine(
            Path.GetDirectoryName(full) ?? string.Empty,
            $".{Path.GetFileName(full)}.{Path.GetRandomFileName()}.tmp");
        try
        {
            using (var stream = CreateIn(Path.GetDirectoryName(full) ?? string.Empty, temporary, full))
            {
                stream.Write(mark);
                stream.Write(body);
                // On disk before the move is, so a power cut after it cannot leave a file of zeros.
                stream.Flush(flushToDisk: true);
            }

            Place(temporary, full, replaced);
        }
        catch (Exception exception) when (replaced is not null && !File.Exists(full) && File.Exists(temporary))
        {
            // A replace that fails halfway can leave the new file as the only copy.
            throw new SqlFileLeftBesideException(temporary, exception);
        }
        catch
        {
            TryDelete(temporary);
            throw;
        }
    }

    // Moves the file written beside `full` over it. A `full` that no longer has the stamp `replaced` was written by another
    // program since, so it stays: the save fails, and the next one asks.
    public static void Place(string temporary, string full, SqlFileStamp? replaced) => HeldFile.Retry(() =>
    {
        if (Stamp(full) is not null)
        {
            // Lets no program write the file between the check and the replace, which needs the delete shared.
            using var unwritten = new FileStream(full, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
            if (Stamp(full) != replaced)
            {
                throw new SqlFileChangedException(full);
            }

            // Keeps the file's own attributes and access list, which a move would swap for the folder's.
            File.Replace(temporary, full, destinationBackupFileName: null, ignoreMetadataErrors: false);
        }
        else
        {
            File.Move(temporary, full);
        }
    });

    // A link stays a link: what it points at is written.
    internal static string Target(string path)
    {
        var info = new FileInfo(Path.GetFullPath(path));
        return info.LinkTarget is null ? info.FullName : info.ResolveLinkTarget(returnFinalTarget: true)?.FullName ?? info.FullName;
    }

    private static FileStream CreateIn(string folder, string temporary, string destination)
    {
        try
        {
            return CreateBeside(temporary, destination);
        }
        catch (UnauthorizedAccessException exception)
        {
            throw new SqlFileFolderException(folder, exception);
        }
    }

    // On Windows the new bytes take the access list of the file they replace from the first write, not the folder's.
    private static FileStream CreateBeside(string temporary, string destination)
    {
        if (OperatingSystem.IsWindows() && File.Exists(destination))
        {
            FileSecurity? security = null;
            try
            {
                security = new FileInfo(destination).GetAccessControl(AccessControlSections.Access);
            }
            catch (Exception exception) when (exception is UnauthorizedAccessException or IOException or InvalidOperationException)
            {
                // The access list cannot be read, as on some network shares; File.Replace still carries it over once the write is done.
            }

            if (security is not null)
            {
                return new FileInfo(temporary).Create(
                    FileMode.CreateNew, FileSystemRights.Write, FileShare.None, 4096, FileOptions.None, security);
            }
        }

        return new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None);
    }

    // Null when the file is gone or cannot be read.
    public static SqlFileRead? TryRead(string path)
    {
        try
        {
            return Read(path);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    // Null when the file is gone.
    public static SqlFileStamp? Stamp(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        FileInfo info;
        try
        {
            info = new FileInfo(Target(path));
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            // A link that leads nowhere is no file.
            return null;
        }

        return info.Exists ? new SqlFileStamp(info.LastWriteTimeUtc, info.Length) : null;
    }

    private static byte[] Mark(SqlFileEncoding encoding) => encoding switch
    {
        SqlFileEncoding.Utf8 => [0xEF, 0xBB, 0xBF],
        SqlFileEncoding.Utf16LittleEndian => [0xFF, 0xFE],
        SqlFileEncoding.Utf16BigEndian => [0xFE, 0xFF],
        SqlFileEncoding.Utf32LittleEndian => [0xFF, 0xFE, 0x00, 0x00],
        SqlFileEncoding.Utf32BigEndian => [0x00, 0x00, 0xFE, 0xFF],
        _ => [],
    };

    private static Encoding ReadingEncoding(SqlFileEncoding encoding) => encoding switch
    {
        SqlFileEncoding.Utf16LittleEndian => new UnicodeEncoding(bigEndian: false, byteOrderMark: false),
        SqlFileEncoding.Utf16BigEndian => new UnicodeEncoding(bigEndian: true, byteOrderMark: false),
        SqlFileEncoding.Utf32LittleEndian => new UTF32Encoding(bigEndian: false, byteOrderMark: false),
        SqlFileEncoding.Utf32BigEndian => new UTF32Encoding(bigEndian: true, byteOrderMark: false),
        SqlFileEncoding.Latin1 => Encoding.Latin1,
        _ => new UTF8Encoding(encoderShouldEmitUTF8Identifier: false),
    };

    // Each one refuses a character it cannot store instead of writing a question mark in its place.
    private static Encoding WritingEncoding(SqlFileEncoding encoding) => encoding switch
    {
        SqlFileEncoding.Utf16LittleEndian => new UnicodeEncoding(false, false, throwOnInvalidBytes: true),
        SqlFileEncoding.Utf16BigEndian => new UnicodeEncoding(true, false, throwOnInvalidBytes: true),
        SqlFileEncoding.Utf32LittleEndian => new UTF32Encoding(false, false, throwOnInvalidCharacters: true),
        SqlFileEncoding.Utf32BigEndian => new UTF32Encoding(true, false, throwOnInvalidCharacters: true),
        SqlFileEncoding.Latin1 => Encoding.GetEncoding(
            Encoding.Latin1.CodePage,
            EncoderFallback.ExceptionFallback,
            DecoderFallback.ReplacementFallback),
        _ => StrictUtf8,
    };

    private static string Unstorable(EncoderFallbackException exception) =>
        exception.CharUnknownHigh != '\0'
            ? new string([exception.CharUnknownHigh, exception.CharUnknownLow])
            : new string(exception.CharUnknown, 1);

    private static void TryDelete(string path)
    {
        try
        {
            File.Delete(path);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            // The write's own failure is the one to report.
        }
    }
}
