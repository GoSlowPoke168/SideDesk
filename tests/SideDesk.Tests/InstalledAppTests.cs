using SideDesk.Core;

public class InstalledAppTests
{
    static readonly string Home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), Windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows);

    [Fact]
    public void Starts_a_program_directly_and_a_store_app_through_windows()
    {
        Assert.Equal(new AppStart(@"C:\Chrome\chrome.exe", "--x", @"C:\Chrome"), new InstalledApp("Chrome", "Chrome", @"C:\Chrome\chrome.exe", "--x").Start);
        Assert.Equal(new AppStart(Windows + @"\System32\cmd.exe", "", Home), new InstalledApp("c", "cmd", Windows + @"\System32\cmd.exe", null).Start);
        Assert.Equal(new AppStart(@"shell:AppsFolder\Calc!App", "", null), new InstalledApp("Calc!App", "Calculator", null, null).Start);
        Assert.Equal(new AppStart(@"shell:AppsFolder\svc", "", null), new InstalledApp("svc", "Services", @"C:\w\services.msc", null).Start);
        Assert.Equal(new AppStart(Home, "", null), new InstalledApp("Microsoft.Windows.Explorer", "File Explorer", "::{52205FD8}", null).Start);
    }

    [Theory]
    [InlineData("Chrome", @"C:\c\chrome.exe", true)]
    [InlineData("Services", @"C:\w\services.msc", true)]
    [InlineData("Uninstall Zoom", @"C:\z\Installer.exe", false)]
    [InlineData("Remove it", @"C:\z\unins000.exe", false)]
    [InlineData("Setup", @"C:\w\msiexec.exe", false)]
    [InlineData("Node.js website", "https://nodejs.org/", false)]
    [InlineData("7-Zip Help", @"C:\7\7-zip.chm", false)]
    [InlineData("SideDesk", @"C:\s\SideDesk.exe", false)]
    public void Offers_only_what_can_be_used(string name, string target, bool offered) =>
        Assert.Equal(offered, InstalledApp.Offer([new("id", name, target, null)]).Count == 1);

    [Fact]
    public void Offers_store_apps_and_sorts_by_name() =>
        Assert.Equal(["calculator", "File Explorer", "Zed"], InstalledApp.Offer(
            [new("z", "Zed", @"C:\z.exe", null), new("Microsoft.Windows.Explorer", "File Explorer", "::{5}", null), new("c!App", "calculator", null, null), new("odd", "Odd", null, null)]).Select(a => a.Name));
}
