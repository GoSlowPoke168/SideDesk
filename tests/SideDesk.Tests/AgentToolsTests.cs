using SideDesk.Core;

public sealed class AgentToolsTests : IDisposable
{
    readonly string _file = Path.GetTempFileName();

    public void Dispose() => File.Delete(_file);

    AgentTool? Added(string json, string id = "mine")
    {
        File.WriteAllText(_file, json);
        return AgentTools.With(_file).FirstOrDefault(t => t.Id == id);
    }

    [Fact]
    public void The_user_can_add_a_tool()
    {
        var tool = Added("""[{ "id": "mine", "name": "My agent", "program": "C:\\tools\\mine.exe", "args": ["run", "--task={prompt}"], "labels": ["my-client"] },]""")!;
        Assert.Equal(("My agent", "mine", @"C:\tools\mine.exe"), (tool.Name, tool.Process, tool.Program));
        Assert.Equal(["run", "--task=fix \"it\""], tool.Arguments("fix \"it\""));
        Assert.Equal(["my-client"], tool.Labels);
    }

    [Theory]
    [InlineData("claude", @".local\bin\claude.exe", @"node_modules\@anthropic-ai\claude-code\node_modules\@anthropic-ai\claude-code-win32-arm64\claude.exe")]
    [InlineData("codex", @"Programs\OpenAI\Codex\bin\codex.exe", @"node_modules\@openai\codex\node_modules\@openai\codex-win32-arm64\vendor\aarch64-pc-windows-msvc\bin\codex.exe")]
    [InlineData("opencode", @".opencode\bin\opencode.exe", @"node_modules\@opencode\cli\bin\opencode.exe")]
    public void What_npm_installed_is_found_in_any_of_its_folders(string id, string own, string npm)
    {
        var root = Directory.CreateTempSubdirectory().FullName;
        try
        {
            string home = Path.Combine(root, "home"), nvm = Path.Combine(root, "nodejs");
            string? Find() => AgentTools.ById(id)!.Find($"relative;; {nvm} ;", p => System.Text.RegularExpressions.Regex.Replace(p, "%[A-Z]+%", _ => home));
            string Write(string folder, string file)
            {
                var path = Path.Combine(folder, file);
                Directory.CreateDirectory(Path.GetDirectoryName(path)!);
                File.WriteAllText(path, "");
                return path;
            }
            Write(nvm, id + ".cmd");
            Assert.Null(Find());
            Assert.Equal(Write(Path.Combine(home, "npm"), npm), Find());
            Assert.Equal(Write(home, own), Find());
            Assert.Equal(Write(nvm, npm), Find());
            Assert.Equal(Write(nvm, npm.Replace("arm64", "x64").Replace("aarch64", "x86_64")), Find());
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public void A_batch_file_is_never_given_a_task() => Assert.Equal("", Added("""[{ "id": "mine", "name": "Mine", "program": "C:\\tools\\mine.cmd" }]""")!.Program);

    [Theory]
    [InlineData("{ not json")]
    [InlineData("[null, { \"id\": \"x\" }]")]
    [InlineData("null")]
    public void A_damaged_file_leaves_the_built_in_tools(string json)
    {
        File.WriteAllText(_file, json);
        Assert.Contains(AgentTools.With(_file), t => t.Id == "claude");
    }

    [Fact]
    public void A_built_in_tool_is_not_replaced() => Assert.Equal("Claude Code", Added("""[{ "id": "claude", "name": "Other" }]""", "claude")!.Name);

    [Fact]
    public void Ids_and_labels_are_unique()
    {
        Assert.Distinct(AgentTools.All.Select(t => t.Id));
        Assert.Distinct(AgentTools.All.SelectMany(t => t.Labels));
    }
}
