namespace SideDesk.Core;

/// <summary>Something the user can open on their own screen.</summary>
/// <param name="Place">Where Windows finds its icon.</param>
/// <param name="Detail">What tells it apart from others, such as its path.</param>
public sealed record AppChoice(string Name, string Place, AppStart Start, string Detail = "")
{
    /// <summary>What a typed path, command or web address opens, like in Windows' own Run box; null when it is none of these.</summary>
    /// <param name="shortcut">The target and arguments of a shortcut file, or null when it has none.</param>
    public static AppChoice? Typed(string text, Func<string, (string Target, string Args)?> shortcut)
    {
        text = Environment.ExpandEnvironmentVariables(text.Trim());
        if (text.Length == 0) return null;
        if (Uri.TryCreate(text, UriKind.Absolute, out var address) && address.Scheme is "http" or "https" or "ms-settings" or "shell")
            return new(text, "", new(text, "", null), address.Scheme.StartsWith("http") ? "Website" : "Part of Windows");

        foreach (var (file, args) in Splits(text))
            if (Find(file) is { } found) return Of(found, args, shortcut);
        return null;
    }

    static AppChoice Of(string path, string args, Func<string, (string Target, string Args)?> shortcut)
    {
        var (name, detail) = (Path.GetFileName(Path.TrimEndingDirectorySeparator(path)), $"{path} {args}".TrimEnd());
        if (name.Length == 0) name = path;
        // Followed here, because Windows would open a browser's shortcut in the copy on the user's own desktop.
        if (path.EndsWith(".lnk", StringComparison.OrdinalIgnoreCase) && shortcut(path) is { } link && (File.Exists(link.Target) || Directory.Exists(link.Target)))
            return new(Path.GetFileNameWithoutExtension(path), path, StartOf(link.Target, $"{link.Args} {args}".Trim()), detail);
        return new(name, path, StartOf(path, args), detail);
    }

    static AppStart StartOf(string path, string args) => new(path, args, Directory.Exists(path) ? null : Path.GetDirectoryName(path));

    /// <summary>The ways to read the text as a file and its arguments, the longest file first: a path may hold spaces without quotes.</summary>
    static IEnumerable<(string File, string Args)> Splits(string text)
    {
        if (text[0] == '"')
        {
            var end = text.IndexOf('"', 1);
            yield return end < 0 ? (text[1..], "") : (text[1..end], text[(end + 1)..].Trim());
            yield break;
        }
        yield return (text, "");
        for (var at = text.LastIndexOf(' '); at > 0; at = text.LastIndexOf(' ', at - 1)) yield return (text[..at].TrimEnd(), text[(at + 1)..].Trim());
    }

    static string? Find(string file)
    {
        if (file.IndexOfAny(['\\', '/']) >= 0 || file.Contains(':'))
        {
            if (!Path.IsPathFullyQualified(file)) return null;
            return File.Exists(file) || Directory.Exists(file) ? Path.GetFullPath(file) : File.Exists(file + ".exe") ? Path.GetFullPath(file + ".exe") : null;
        }
        return ProgramSearch.Find(file);
    }
}
