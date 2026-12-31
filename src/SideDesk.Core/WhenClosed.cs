namespace SideDesk.Core;

/// <summary>What closing the main window does: SideDesk stays in the system tray, or stops together with its desktops.</summary>
public static class WhenClosed
{
    public static bool Stops(string folder)
    {
        try { return File.ReadAllText(PathIn(folder)).Trim() == "stop"; }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return false; }
    }

    /// <summary>False until the user has chosen, or has been told where SideDesk went.</summary>
    public static bool IsKnown(string folder) => File.Exists(PathIn(folder));

    public static void Choose(string folder, bool stop)
    {
        Directory.CreateDirectory(folder);
        File.WriteAllText(PathIn(folder), stop ? "stop" : "tray");
    }

    static string PathIn(string folder) => Path.Combine(folder, "closing.txt");
}
