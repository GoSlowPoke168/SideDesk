using System.Runtime.InteropServices;
using System.Text;

// Stands in for the real SideDeskCli.exe in tests, and under another name for an engine. It turns nothing on or off.
if (args is ["wait"])
{
    Console.In.ReadToEnd();
    return 0;
}

var folder = AppContext.BaseDirectory;
var window = GetConsoleWindow() == 0 ? "no window" : "a window";
File.WriteAllLines(Path.Combine(folder, "asked.txt"), [window, .. args]);

using var output = Console.OpenStandardOutput();
output.Write(new byte[200_000]);
var answer = Path.Combine(folder, "answer.txt");
if (!File.Exists(answer))
    return 0;

var parts = File.ReadAllText(answer).Split('|');
using var error = Console.OpenStandardError();
error.Write(Encoding.UTF8.GetBytes(parts[1]));
return int.Parse(parts[0]);

[DllImport("kernel32.dll")]
static extern nint GetConsoleWindow();
