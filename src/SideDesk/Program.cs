using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using SideDesk.Demo;

namespace SideDesk;

static class Program
{
    public const string AllowDesktopArgument = "--allow-desktop";
    const string Show = "SideDesk.Show", Quit = "SideDesk.Quit";

    [STAThread]
    static int Main(string[] args)
    {
        // The app starts itself like this with an administrator's approval; see App.AllowDesktopAsync.
        if (args.Contains(AllowDesktopArgument)) return Native.WTSEnableChildSessions(true) ? 0 : 1;

        // Both are for the installer.
        if (args.Contains("--quit")) return QuitOther() ? 0 : 1;
        if (args.Contains("--forget")) return Forget();

        var demo = DemoOptions.Parse(args);
        using var show = new EventWaitHandle(false, EventResetMode.AutoReset, demo is null ? Show : "SideDesk.Demo.Show", out var first);
        if (!first)
        {
            Native.AllowSetForegroundWindow(-1);
            show.Set();
            return 0;
        }

        using var quit = demo is null ? new EventWaitHandle(false, EventResetMode.AutoReset, Quit) : null;
        WinRT.ComWrappersSupport.InitializeComWrappers();
        Application.Start(_ =>
        {
            SynchronizationContext.SetSynchronizationContext(new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread()));
            var app = new App(show, quit, demo);
        });
        return 0;
    }

    /// <summary>Closes the SideDesk that is open, pop-outs included. True once it has gone.</summary>
    static bool QuitOther()
    {
        for (var tries = 0; tries < 60; tries++)
        {
            if (!EventWaitHandle.TryOpenExisting(Show, out var open)) return true;
            open.Dispose();
            if (EventWaitHandle.TryOpenExisting(Quit, out var quit)) using (quit) quit.Set();
            Thread.Sleep(250);
        }
        return false;
    }

    /// <summary>Removes what Windows keeps for SideDesk: the key that Windows Hello guards, and the notifications.</summary>
    static int Forget()
    {
        WinRT.ComWrappersSupport.InitializeComWrappers();
        try { Windows.Security.Credentials.KeyCredentialManager.DeleteAsync("SideDesk").AsTask().Wait(10_000); } catch (Exception e) when (e is AggregateException or System.Runtime.InteropServices.COMException) { }
        try { Microsoft.Windows.AppNotifications.AppNotificationManager.Default.UnregisterAll(); } catch (System.Runtime.InteropServices.COMException) { }
        return 0;
    }
}
