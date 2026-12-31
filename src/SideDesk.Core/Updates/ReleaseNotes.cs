using System.Text.RegularExpressions;

namespace SideDesk.Core.Updates;

public enum NoteKind { Text, Heading, Item }

public sealed record NoteLine(NoteKind Kind, string Text);

/// <summary>The part of a release's notes that belongs in the app: headings, and what each item says first. The rest is on GitHub.</summary>
public static partial class ReleaseNotes
{
    [GeneratedRegex(@"\[([^\]]*)\]\([^)]*\)")] private static partial Regex Link();
    [GeneratedRegex(@"\*\*|__|`")] private static partial Regex Marks();
    [GeneratedRegex(@"^\*\*(.+?)\*\*")] private static partial Regex LeadIn();

    public static IReadOnlyList<NoteLine> Read(string markdown)
    {
        var lines = new List<NoteLine>();
        foreach (var raw in markdown.Split('\n'))
        {
            var line = raw.Trim();
            if (line.Length == 0) continue;
            if (line.StartsWith("```", StringComparison.Ordinal)) break;
            var kind = NoteKind.Text;
            if (line[0] == '#') (kind, line) = (NoteKind.Heading, line.TrimStart('#', ' '));
            else if (line.StartsWith("- ", StringComparison.Ordinal) || line.StartsWith("* ", StringComparison.Ordinal)) (kind, line) = (NoteKind.Item, line[2..].Trim());
            if (kind == NoteKind.Heading && (line.StartsWith("Download", StringComparison.OrdinalIgnoreCase) || line.StartsWith("Checksum", StringComparison.OrdinalIgnoreCase))) break;
            if (kind != NoteKind.Heading)
            {
                if (LeadIn().Match(line) is { Success: true } lead) line = lead.Groups[1].Value;
                else if (line.IndexOf(". ", StringComparison.Ordinal) is > 0 and var end) line = line[..(end + 1)];
                if (kind == NoteKind.Item) line = line.TrimEnd('.', ',', ':', ';');
            }
            line = Marks().Replace(Link().Replace(line, "$1"), "");
            if (line.Length > 0) lines.Add(new(kind, line));
        }
        return lines;
    }
}
