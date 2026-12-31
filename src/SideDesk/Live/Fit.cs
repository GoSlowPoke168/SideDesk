namespace SideDesk.Live;

public readonly record struct PixelRect(int X, int Y, int Width, int Height)
{
    public static PixelRect Between(PixelRect a, PixelRect b, double t)
    {
        int Mix(int from, int to) => (int)Math.Round(from + (to - from) * t);
        return new(Mix(a.X, b.X), Mix(a.Y, b.Y), Mix(a.Width, b.Width), Mix(a.Height, b.Height));
    }

    /// <summary>The part that lies in an area; empty when none does.</summary>
    public PixelRect Inside(PixelRect area)
    {
        var (left, top) = (Math.Max(X, area.X), Math.Max(Y, area.Y));
        return new(left, top, Math.Max(0, Math.Min(X + Width, area.X + area.Width) - left), Math.Max(0, Math.Min(Y + Height, area.Y + area.Height) - top));
    }
}

public static class Fit
{
    /// <summary>The largest centred 16:10 picture in an area, on whole screen pixels so it is never blurred.</summary>
    public static PixelRect Picture(double x, double y, double width, double height, double scale)
    {
        var w = Math.Floor(Math.Min(width, height * 1.6) * scale);
        var h = Math.Floor(w / 1.6);
        return new((int)Math.Round(x * scale + (width * scale - w) / 2), (int)Math.Round(y * scale + (height * scale - h) / 2), (int)Math.Max(w, 0), (int)Math.Max(h, 0));
    }
}
