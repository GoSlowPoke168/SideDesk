using System.Runtime.InteropServices;

namespace SideDesk.Demo;

/// <summary>Refuses every activation and keyboard focus for this program's windows, so that a check cannot interrupt the user.</summary>
static class NeverActive
{
    const int CbtHook = 5, Activate = 5, SetFocus = 9;

    delegate nint HookProc(int code, nint wParam, nint lParam);
    static readonly HookProc Refuse = OnHook;
    static Action<string>? _log;

    public static void Start(Action<string>? log)
    {
        _log = log;
        if (SetWindowsHookEx(CbtHook, Refuse, 0, GetCurrentThreadId()) == 0) throw new InvalidOperationException("The check cannot run without disturbing the user.");
    }

    static nint OnHook(int code, nint wParam, nint lParam)
    {
        if (code is not (Activate or SetFocus)) return CallNextHookEx(0, code, wParam, lParam);
        _log?.Invoke(code == Activate ? "refused activation" : "refused focus");
        return 1;
    }

    [DllImport("user32.dll", EntryPoint = "SetWindowsHookExW")] static extern nint SetWindowsHookEx(int hook, HookProc proc, nint module, uint thread);
    [DllImport("user32.dll")] static extern nint CallNextHookEx(nint hook, int code, nint wParam, nint lParam);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
}
