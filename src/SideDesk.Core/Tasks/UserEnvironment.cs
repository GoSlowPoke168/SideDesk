using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;

namespace SideDesk.Core;

/// <summary>The variables a program gets when the user opens it from the Start menu.</summary>
static class UserEnvironment
{
    /// <summary>SideDesk may have been opened from an agent's session, whose variables would change how a new one looks and works.</summary>
    public static void Apply(ProcessStartInfo info)
    {
        if (!OpenProcessToken(GetCurrentProcess(), 0x000A, out var token)) throw new Win32Exception();   // query, duplicate
        try
        {
            if (!CreateEnvironmentBlock(out var block, token, false)) throw new Win32Exception();
            try
            {
                info.Environment.Clear();
                for (var at = block; Marshal.PtrToStringUni(at) is { Length: > 0 } entry; at += (entry.Length + 1) * 2)
                    // Windows keeps a folder per drive in names that begin with "=".
                    if (entry.IndexOf('=', 1) is > 0 and var split && entry[0] != '=') info.Environment[entry[..split]] = entry[(split + 1)..];
            }
            finally { DestroyEnvironmentBlock(block); }
        }
        finally { CloseHandle(token); }
    }

    [DllImport("kernel32.dll")] static extern nint GetCurrentProcess();
    [DllImport("kernel32.dll")] static extern bool CloseHandle(nint handle);
    [DllImport("advapi32.dll", SetLastError = true)] static extern bool OpenProcessToken(nint process, uint access, out nint token);
    [DllImport("userenv.dll", SetLastError = true)] static extern bool CreateEnvironmentBlock(out nint block, nint token, bool inherit);
    [DllImport("userenv.dll")] static extern bool DestroyEnvironmentBlock(nint block);
}
