using System.IO.Pipes;
using System.Security.Principal;

namespace SideDesk.Engine;

/// <summary>Like <see cref="PipeOptions.CurrentUserOnly"/>, but an app that runs as administrator still finds its own user's engine.</summary>
static class OwnPipe
{
    /// <summary>The engine may see who asks, but not act as the user.</summary>
    public static NamedPipeClientStream Client(string name, PipeOptions options = PipeOptions.None) =>
        new(".", name, PipeDirection.InOut, options, TokenImpersonationLevel.Identification);

    /// <summary>Throws when somebody else made the pipe.</summary>
    public static void Check(NamedPipeClientStream connected)
    {
        using var me = WindowsIdentity.GetCurrent();
        var owner = connected.GetAccessControl().GetOwner(typeof(SecurityIdentifier));
        if (owner is null || !owner.Equals(me.User) && !owner.Equals(me.Owner))
            throw new UnauthorizedAccessException("The desktop's pipe belongs to somebody else.");
    }
}
