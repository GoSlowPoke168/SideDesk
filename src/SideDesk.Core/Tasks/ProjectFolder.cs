namespace SideDesk.Core;

/// <summary>Paths inside the user's own folder are shown and accepted without that part.</summary>
public static class ProjectFolder
{
    static readonly string Home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);

    /// <summary>The full path for typed or pasted text, or null when it can't be one.</summary>
    public static string? Resolve(string typed)
    {
        var text = Environment.ExpandEnvironmentVariables(typed.Trim().Trim('"').Trim());
        return text.Length == 0 ? null : Path.TrimEndingDirectorySeparator(Path.GetFullPath(text, Home));
    }

    public static string Shorten(string folder) =>
        folder.StartsWith(Home + '\\', StringComparison.OrdinalIgnoreCase) ? folder[(Home.Length + 1)..] : folder;
}
