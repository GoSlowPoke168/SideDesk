using Microsoft.Win32;
using SideDesk.Core;

namespace SideDesk.Engine.Tests;

// They change PATH and the current folder for the whole process.
[CollectionDefinition("alone", DisableParallelization = true)]
public sealed class Alone;

[Collection("alone")]
public sealed class ProgramSearchTests : IDisposable
{
    private const string AppPaths = @"Software\Microsoft\Windows\CurrentVersion\App Paths";

    private readonly Folder folder = new();
    private readonly string? path = Environment.GetEnvironmentVariable("PATH");
    private readonly string current = Environment.CurrentDirectory;
    // No real program has this name.
    private readonly string name = $"sidedesk-test-{Guid.NewGuid():N}";

    public void Dispose()
    {
        Environment.SetEnvironmentVariable("PATH", path);
        Environment.CurrentDirectory = current;
        folder.Dispose();
    }

    private static void SetPath(string value) => Environment.SetEnvironmentVariable("PATH", value);

    private string Add(string inFolder, string ending)
    {
        Directory.CreateDirectory(Path.Combine(folder.Path, inFolder));
        return folder.Write(Path.Combine(inFolder, name + ending), "");
    }

    [Fact]
    public void WindowsOwnProgramsAreFound()
    {
        var system = Environment.SystemDirectory;
        SetPath(system);
        Assert.Equal(Path.Combine(system, "cmd.exe"), ProgramSearch.Find("cmd"), true);
        Assert.Equal(Path.Combine(system, "services.msc"), ProgramSearch.Find("services.msc"), true);
        Assert.Equal(Path.Combine(system, "services.exe"), ProgramSearch.Find(" services "), true);
    }

    [Fact]
    public void EndingsHaveAnOrderAndTheFirstFolderCounts()
    {
        SetPath($"{folder.Path}\\a;{folder.Path}\\b");
        var last = Add("b", ".exe");
        Assert.Equal(last, ProgramSearch.Find(name));
        foreach (var ending in new[] { ".msc", ".bat", ".cmd", ".exe" })
            Assert.Equal(Add("a", ending), ProgramSearch.Find(name));
        Add("a", ".txt");
        Assert.EndsWith(".txt", ProgramSearch.Find(name + ".txt"));
        Assert.EndsWith("a\\" + name + ".bat", ProgramSearch.Find(name + ".bat"));
        Assert.Null(ProgramSearch.Find(name + ".com"));
        // A folder of that name is no program.
        Directory.CreateDirectory(Path.Combine(folder.Path, "a", name + ".dir"));
        Assert.Null(ProgramSearch.Find(name + ".dir"));
    }

    [Fact]
    public void EntriesOfThePathCanBeOdd()
    {
        var program = Add("é x", ".exe");
        Environment.CurrentDirectory = folder.Path;
        SetPath($";;. ;é x;C:;<|>?*;\\\\;\" \"");
        Assert.Null(ProgramSearch.Find(name));
        SetPath($"Q:\\none\\;<|>; \"{Path.GetDirectoryName(program)}\\\" ;");
        Assert.Equal(program, ProgramSearch.Find(name));
        SetPath("");
        Assert.Null(ProgramSearch.Find(name));
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("  ")]
    [InlineData(".")]
    [InlineData("..")]
    [InlineData(@"System32\cmd.exe")]
    [InlineData("System32/cmd.exe")]
    [InlineData(@"C:\Windows\System32\cmd.exe")]
    [InlineData("C:cmd.exe")]
    [InlineData("cmd.exe:x")]
    [InlineData("\"cmd\"")]
    [InlineData("cmd?")]
    [InlineData("cm*")]
    [InlineData("cmd\0")]
    [InlineData("cmd\n.exe")]
    [InlineData("\ud800")]
    public void WhatIsNoFileNameIsNotFound(string? bad)
    {
        SetPath($@"{Environment.SystemDirectory};C:\Windows");
        Assert.Null(ProgramSearch.Find(bad!));
    }

    [Theory]
    [InlineData(250)]
    [InlineData(300)]
    [InlineData(40_000)]
    public void ALongNameIsNotFound(int length)
    {
        Assert.Null(ProgramSearch.Find(new string('x', length)));
        Assert.Null(ProgramSearch.Find(new string('x', length) + ".exe"));
    }

    [Fact]
    public void WhatTheUserHasRegisteredIsFoundAfterThePath()
    {
        var program = Add("registered", ".exe");
        SetPath("");
        Assert.Null(ProgramSearch.Find(name));
        try
        {
            using (var key = Registry.CurrentUser.CreateSubKey($@"{AppPaths}\{name}.exe", true, RegistryOptions.Volatile))
            {
                key.SetValue(null, $"\"{program}\"");
                Assert.Equal(program, ProgramSearch.Find(name));
                Assert.Equal(program, ProgramSearch.Find(name + ".EXE"));
                Assert.Null(ProgramSearch.Find(name + ".cmd"));
                SetPath(folder.Path + "\\first");
                Assert.Equal(Add("first", ".bat"), ProgramSearch.Find(name));
                SetPath("");
                foreach (var gone in new[] { program + ".gone", "relative.exe", "" })
                {
                    key.SetValue(null, gone);
                    Assert.Null(ProgramSearch.Find(name));
                }
            }
        }
        finally
        {
            Registry.CurrentUser.DeleteSubKey($@"{AppPaths}\{name}.exe", false);
        }
    }

    [Fact]
    public void WhatTheMachineHasRegisteredIsFound()
    {
        SetPath("");
        using var machine = Registry.LocalMachine.OpenSubKey(AppPaths)!;
        using var user = Registry.CurrentUser.OpenSubKey(AppPaths);
        var (file, program) = machine.GetSubKeyNames().Except(user?.GetSubKeyNames() ?? [], StringComparer.OrdinalIgnoreCase)
            .Select(file => (file, Registry.GetValue($@"{machine.Name}\{file}", null, null) as string)).First(found => File.Exists(found.Item2));
        Assert.Equal(Path.GetFullPath(program!), ProgramSearch.Find(file));
    }
}
