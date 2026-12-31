using System.ComponentModel;
using System.Diagnostics;
using System.Text;

namespace SideDesk.Core.Linux;

/// <param name="Output">Both what it printed and its errors.</param>
public sealed record WslResult(int Code, string Output);

/// <param name="input">What the command reads, for example a script for sh.</param>
/// <param name="line">Gets every line while the command runs, on a background thread.</param>
public delegate Task<WslResult> WslRun(IReadOnlyList<string> arguments, string? input, Action<string>? line, CancellationToken cancel);

static class WslProcess
{
    static readonly string Program = Path.Combine(Environment.SystemDirectory, "wsl.exe");

    public static async Task<WslResult> RunAsync(IReadOnlyList<string> arguments, string? input, Action<string>? line, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        var utf8 = new UTF8Encoding(false);
        var info = new ProcessStartInfo(Program, arguments)
        {
            CreateNoWindow = true, WorkingDirectory = Environment.SystemDirectory,
            RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
            StandardInputEncoding = utf8, StandardOutputEncoding = utf8, StandardErrorEncoding = utf8,
        };
        info.Environment["WSL_UTF8"] = "1";
        using var process = Start(info);
        var output = new StringBuilder();
        void Add(string? text)
        {
            if (text is null) return;
            // An old wsl.exe writes its own messages as UTF-16.
            text = text.Replace("\0", "");
            lock (output) { output.Append(text).Append('\n'); line?.Invoke(text); }
        }
        process.OutputDataReceived += (_, e) => Add(e.Data);
        process.ErrorDataReceived += (_, e) => Add(e.Data);
        process.BeginOutputReadLine();
        process.BeginErrorReadLine();
        // The wsl.exe in System32 only starts another one, so all of them must end. That also ends the command in Linux.
        using (cancel.Register(() => { try { process.Kill(true); } catch (Exception e) when (e is InvalidOperationException or Win32Exception or AggregateException) { } }))
        {
            try
            {
                if (input is not null) await process.StandardInput.WriteAsync(input);
                process.StandardInput.Close();
            }
            catch (IOException) { }
            await process.WaitForExitAsync(CancellationToken.None);
        }
        cancel.ThrowIfCancellationRequested();
        return new(process.ExitCode, output.ToString());
    }

    /// <summary>Asks for an administrator. Its window stays visible, because Windows doesn't let SideDesk read what it says.</summary>
    public static async Task<int> ElevateAsync(IReadOnlyList<string> arguments, CancellationToken cancel)
    {
        using var process = Start(new ProcessStartInfo(Program, arguments) { UseShellExecute = true, Verb = "runas" });
        await process.WaitForExitAsync(cancel);
        return process.ExitCode;
    }

    static Process Start(ProcessStartInfo info)
    {
        try { return Process.Start(info)!; }
        catch (Win32Exception e) when (e.NativeErrorCode == 1223) { throw new InvalidOperationException("Windows needs an administrator's permission for this. Nothing was changed."); }
        catch (Win32Exception e) { throw new InvalidOperationException("WSL could not be started: " + e.Message); }
    }
}
