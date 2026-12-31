using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Text;

namespace SideDesk.Engine;

/// <summary>Turns desktops on and off with the SideDeskCli.exe in a folder. Each task ends when that is done, and fails with an
/// <see cref="InvalidOperationException"/> whose message is a sentence for the user.</summary>
public sealed class EngineSwitch(string folder)
{
    /// <summary>Can take minutes, since the user may have to sign in.</summary>
    public Task TurnOnWindows() => Run("up");

    public Task TurnOffWindows() => Run("down");

    public Task TurnOnLinux(string distro) => Run("up", "linux", Named(distro));

    public Task TurnOffLinux(string distro) => Run("down", "linux", Named(distro));

    /// <summary>Takes back what a crash of the engine left in the user's start entries. For once when the app starts.</summary>
    public Task Tidy() => Run("tidy");

    /// <param name="tool">The id of an AI tool.</param>
    public Task Connect(string tool) => Run("connect", tool);

    public Task Disconnect(string tool) => Run("disconnect", tool);

    private static string Named(string distro)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(distro);
        return distro;
    }

    private async Task Run(params string[] arguments)
    {
        var program = Path.GetFullPath(Path.Combine(folder, "SideDeskCli.exe"));
        // The list quotes each, so that a name with spaces or quotes stays one argument.
        var start = new ProcessStartInfo(program, arguments)
        {
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8,
        };
        using var process = new Process { StartInfo = start };
        try
        {
            process.Start();
        }
        catch (Win32Exception e)
        {
            throw new InvalidOperationException($"{program} couldn't be started: {e.Message}", e);
        }
        process.StandardInput.Close();
        // Both are read, or the program would wait once one is full.
        var output = process.StandardOutput.ReadToEndAsync();
        var error = (await process.StandardError.ReadToEndAsync().ConfigureAwait(false)).Trim();
        await output.ConfigureAwait(false);
        await process.WaitForExitAsync().ConfigureAwait(false);
        if (process.ExitCode != 0)
            throw new InvalidOperationException(error.Length > 0 ? error : $"SideDeskCli.exe ended with code {process.ExitCode}.");
    }
}
