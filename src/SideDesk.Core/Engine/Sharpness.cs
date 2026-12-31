using System.Runtime.InteropServices;

namespace SideDesk.Engine;

/// <summary>Whether the desktops are drawn at 150%, which is clearer and takes more than twice the memory. Used from the next start on.</summary>
public static class Sharpness
{
    /// <summary>What the user chose; until then it depends on whether their screen has the pixels to show the difference.</summary>
    public static bool IsSharp(string folder)
    {
        try { return File.ReadAllText(PathIn(folder)).Trim() != "standard"; }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return GetSystemMetrics(0) > 1920; }
    }

    public static void Choose(string folder, bool sharp)
    {
        Directory.CreateDirectory(folder);
        File.WriteAllText(PathIn(folder), sharp ? "sharp" : "standard");
    }

    static string PathIn(string folder) => Path.Combine(folder, "quality.txt");

    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
}
