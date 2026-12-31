using System.Text.Json;
using Microsoft.UI.Windowing;
using Windows.Graphics;

namespace SideDesk;

/// <summary>Remembers where the first pop-out was, in screen pixels.</summary>
sealed class WindowMemory(string folder)
{
    readonly string _file = Path.Combine(folder, "mini.json");

    sealed record Place(int X, int Y, int Width, int Height);

    /// <summary>Null when nothing is saved or that screen is gone.</summary>
    public RectInt32? Read()
    {
        try
        {
            if (JsonSerializer.Deserialize<Place>(File.ReadAllText(_file)) is not { Width: > 0, Height: > 0 } p) return null;
            var rect = new RectInt32(p.X, p.Y, p.Width, p.Height);
            var area = DisplayArea.GetFromRect(rect, DisplayAreaFallback.None)?.WorkArea;
            var middle = p.X + p.Width / 2;
            return area is { } a && middle > a.X && middle < a.X + a.Width && p.Y >= a.Y && p.Y < a.Y + a.Height - 40 ? rect : null;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or JsonException) { return null; }
    }

    public void Write(RectInt32 r)
    {
        try
        {
            Directory.CreateDirectory(folder);
            File.WriteAllText(_file, JsonSerializer.Serialize(new Place(r.X, r.Y, r.Width, r.Height)));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }
}
