namespace SideDesk.Engine;

/// <summary>Whether the user signs in to the agent desktop with Windows Hello or types the Windows password each time. Used from the next start on.</summary>
public static class SignIn
{
    public static bool UsesHello(string folder)
    {
        try { return File.ReadAllText(PathIn(folder)).Trim() == "hello"; }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return false; }
    }

    /// <summary>Whether the next start asks Windows Hello instead of the password.</summary>
    public static bool Ready(string folder) => UsesHello(folder) && File.Exists(SecretIn(folder));

    public static void Choose(string folder, bool hello)
    {
        Directory.CreateDirectory(folder);
        File.WriteAllText(PathIn(folder), hello ? "hello" : "password");
        if (!hello) File.Delete(SecretIn(folder));
    }

    static string PathIn(string folder) => Path.Combine(folder, "signin.txt");

    /// <summary>The encrypted password.</summary>
    internal static string SecretIn(string folder) => Path.Combine(folder, "signin.dat");
}
