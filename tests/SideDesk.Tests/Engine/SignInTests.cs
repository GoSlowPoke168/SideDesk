using SideDesk.Engine;

public sealed class SignInTests : IDisposable
{
    readonly string _folder = Path.Combine(Path.GetTempPath(), "sidedesk-" + Guid.NewGuid().ToString("N"));
    string Secret => Path.Combine(_folder, "signin.dat");
    public void Dispose() { if (Directory.Exists(_folder)) Directory.Delete(_folder, true); }

    [Fact]
    public void The_password_is_asked_for_until_the_user_chooses_otherwise()
    {
        Assert.False(SignIn.UsesHello(_folder));
        SignIn.Choose(_folder, true);
        Assert.True(SignIn.UsesHello(_folder));
        Assert.False(SignIn.Ready(_folder));
        SignIn.Choose(_folder, false);
        Assert.False(SignIn.UsesHello(_folder));
    }

    [Fact]
    public void Choosing_the_password_deletes_the_stored_one()
    {
        SignIn.Choose(_folder, true);
        File.WriteAllText(Secret, "sealed");
        Assert.True(SignIn.Ready(_folder));
        SignIn.Choose(_folder, false);
        Assert.False(File.Exists(Secret));
    }
}
