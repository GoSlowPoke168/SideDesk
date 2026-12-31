using System.Globalization;

namespace SideDesk.Core.Engine;

public static class TextPieces
{
    /// <summary>The text in pieces of at most so many chars. None ends inside what the reader sees as one character.</summary>
    public static IEnumerable<string> Cut(string text, int most = 2000)
    {
        for (var start = 0; start < text.Length;)
        {
            var length = LengthOfPiece(text.AsSpan(start), most);
            yield return text.Substring(start, length);
            start += length;
        }
    }

    private static int LengthOfPiece(ReadOnlySpan<char> rest, int most)
    {
        if (rest.Length <= most)
            return rest.Length;
        var length = 0;
        while (StringInfo.GetNextTextElementLength(rest[length..]) is var next && length + next <= most)
            length += next;
        if (length > 0)
            return length;
        // One character with endless accents. At least its code points stay whole.
        return char.IsHighSurrogate(rest[most - 1]) ? most - 1 : most;
    }
}
