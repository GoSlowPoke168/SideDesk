using System.IO;
using System.Security;
using Microsoft.Win32;

namespace SideDesk.Core;

/// <summary>Finds programs by name, as Windows' Run box does.</summary>
public static class ProgramSearch
{
    private const string AppPaths = @"Software\Microsoft\Windows\CurrentVersion\App Paths\";

    private static readonly string[] Endings = [".exe", ".cmd", ".bat", ".msc"];

    /// <summary>The full path of the program for a bare name such as notepad or services.msc. Null when there is none.</summary>
    public static string? Find(string name)
    {
        name = name?.Trim() ?? "";
        if (name.Trim('.').Length == 0 || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)
            return null;
        string[] files = Path.HasExtension(name) ? [name] : [.. Endings.Select(ending => name + ending)];
        var folders = (Environment.GetEnvironmentVariable("PATH") ?? "").Split(';').Select(entry => entry.Trim(' ', '"'));
        var inPath = folders.Where(Path.IsPathFullyQualified).SelectMany(folder => files.Select(file => Path.Combine(folder, file)));
        RegistryKey[] owners = [Registry.CurrentUser, Registry.LocalMachine];
        var registered = owners.SelectMany(owner => files.Select(file => Registered(owner, file)));
        return inPath.Concat(registered).FirstOrDefault(File.Exists) is { } found ? Path.GetFullPath(found) : null;
    }

    private static string? Registered(RegistryKey owner, string file)
    {
        try
        {
            using var key = owner.OpenSubKey(AppPaths + file);
            var program = (key?.GetValue(null) as string)?.Trim(' ', '"');
            return Path.IsPathFullyQualified(program ?? "") ? program : null;
        }
        // The last is for a name that is too long for a key.
        catch (Exception e) when (e is IOException or SecurityException or UnauthorizedAccessException or ArgumentException)
        {
            return null;
        }
    }
}
