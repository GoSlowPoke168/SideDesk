using SideDesk.Core;

namespace SideDesk.Live;

/// <summary>One live copy of part of another window, drawn by Windows over this window's content.</summary>
sealed class Thumbnail : IDisposable
{
    const uint AllFields = 0x1F;
    readonly nint _id;

    Thumbnail(nint id, nint source, Tile tile) => (_id, Source, Tile) = (id, source, tile);

    public nint Source { get; }
    public Tile Tile { get; }

    public static Thumbnail? Create(nint window, nint source, Tile tile) =>
        source != 0 && Native.DwmRegisterThumbnail(window, source, out var id) == 0 ? new(id, source, tile) : null;

    /// <summary>False once the source window is gone.</summary>
    /// <param name="within">Only what lies inside this area is drawn, for example while its page is scrolled.</param>
    public bool Place(PixelRect at, double opacity, bool visible, PixelRect? within = null)
    {
        var seen = within is { } area ? at.Inside(area) : at;
        var scale = at.Width > 0 ? Tile.Width / (double)at.Width : 0;
        int X(int x) => Tile.X + (int)Math.Round((x - at.X) * scale);
        int Y(int y) => Tile.Y + (int)Math.Round((y - at.Y) * scale);
        return Native.DwmUpdateThumbnailProperties(_id, new ThumbnailProperties
        {
            Flags = AllFields,
            Destination = new() { Left = seen.X, Top = seen.Y, Right = seen.X + seen.Width, Bottom = seen.Y + seen.Height },
            Source = seen == at ? new() { Left = Tile.X, Top = Tile.Y, Right = Tile.X + Tile.Width, Bottom = Tile.Y + Tile.Height }
                : new() { Left = X(seen.X), Top = Y(seen.Y), Right = X(seen.X + seen.Width), Bottom = Y(seen.Y + seen.Height) },
            Opacity = (byte)Math.Round(opacity * 255), Visible = visible && seen.Width > 0 && seen.Height > 0, ClientAreaOnly = true,
        }) == 0;
    }

    public void Dispose() => Native.DwmUnregisterThumbnail(_id);
}
