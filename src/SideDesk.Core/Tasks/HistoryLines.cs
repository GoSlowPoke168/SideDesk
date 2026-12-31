namespace SideDesk.Core;

public static class HistoryLines
{
    /// <summary>Changes only the lines that differ, so a list bound to <paramref name="shown"/> keeps its place.</summary>
    public static void Merge(IList<HistoryEntry> shown, IReadOnlyList<HistoryEntry> latest)
    {
        if (shown.Count > 0 && latest.Count > 0 && latest.Max(l => l.Id) < shown[0].Id) shown.Clear();
        var newest = shown.Count > 0 ? shown[0].Id : long.MinValue;
        foreach (var line in latest.OrderBy(l => l.Id))
        {
            if (line.Id > newest) { shown.Insert(0, line); continue; }
            for (var i = 0; i < shown.Count; i++)
                if (shown[i].Id == line.Id && shown[i] != line) shown[i] = line;
        }
    }

    /// <summary>"Clicked" becomes "clicked", to follow a separate "You".</summary>
    public static string AfterYou(string text)
    {
        if (text.StartsWith("You ", StringComparison.Ordinal)) text = text[4..];
        return text.Length == 0 ? text : char.ToLowerInvariant(text[0]) + text[1..];
    }
}
