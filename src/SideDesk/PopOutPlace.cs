using Windows.Graphics;

namespace SideDesk;

static class PopOutPlace
{
    /// <summary>A free place for one more window like the first: under it, then in the columns to its left, then to its right.</summary>
    public static RectInt32 Next(RectInt32 area, RectInt32 first, IReadOnlyList<RectInt32> taken, int gap)
    {
        var steps = Enumerable.Range(-20, 41).ToList();
        var places =
            from column in steps.OrderBy(Math.Abs).ThenBy(c => c)
            from row in steps.OrderBy(Math.Abs).ThenByDescending(r => r)
            select first with { X = first.X + column * (first.Width + gap), Y = first.Y + row * (first.Height + gap) };
        foreach (var p in places)
            if (p.X >= area.X && p.Y >= area.Y && p.X + p.Width <= area.X + area.Width && p.Y + p.Height <= area.Y + area.Height && !taken.Any(t => Overlap(p, t))) return p;
        // The screen is full: a step down and to the left for each one, so every title stays visible.
        var step = 40 * taken.Count;
        return first with { X = Math.Max(area.X, first.X - step), Y = Math.Min(area.Y + area.Height - first.Height, first.Y + step) };
    }

    static bool Overlap(RectInt32 a, RectInt32 b) => a.X < b.X + b.Width && b.X < a.X + a.Width && a.Y < b.Y + b.Height && b.Y < a.Y + a.Height;
}
