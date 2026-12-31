using SideDesk.Engine;

public sealed class SharpnessTests : IDisposable
{
    readonly string _folder = Path.Combine(Path.GetTempPath(), "sidedesk-" + Guid.NewGuid().ToString("N"));
    public void Dispose() { if (Directory.Exists(_folder)) Directory.Delete(_folder, true); }

    [Theory] [InlineData(true)] [InlineData(false)]
    public void The_choice_is_kept(bool sharp)
    {
        Sharpness.Choose(_folder, !sharp);
        Sharpness.Choose(_folder, sharp);
        Assert.Equal(sharp, Sharpness.IsSharp(_folder));
    }

}
