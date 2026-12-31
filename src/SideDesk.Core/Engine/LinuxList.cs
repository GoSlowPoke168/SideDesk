namespace SideDesk.Core.Engine;

/// <summary>Each Linux that the user added, in that order, kept for the next time: a line each with its name and its title.</summary>
sealed class LinuxList(string folder)
{
    readonly string _file = Path.Combine(folder, "linux.txt");

    /// <summary>The title is missing in a file from the first version, which knew one Linux and only its name.</summary>
    public IReadOnlyList<(string Name, string? Title)> Read()
    {
        try { return [.. File.ReadAllLines(_file).Select(l => l.Split('\t')).Where(p => p[0].Trim().Length > 0).Select(p => (p[0].Trim(), p.ElementAtOrDefault(1))).DistinctBy(l => l.Item1, StringComparer.OrdinalIgnoreCase)]; }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return []; }
    }

    public void Write(IEnumerable<(string Name, string Title)> all)
    {
        Directory.CreateDirectory(folder);
        File.WriteAllLines(_file, all.Select(l => $"{l.Name}\t{l.Title}"));
    }
}
