using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;

namespace InazumaPwsh;

internal static class DiagnosticContext
{
    private const int MaxLocations = 3;
    private const int TotalBudget = 2500;
    private const int MaxLineChars = 180;
    private const long MaxFileBytes = 2L * 1024 * 1024;
    private static readonly string[] IgnoredSegments = ["node_modules", ".venv", "site-packages", "bin", "obj"];
    private static readonly Regex DotnetFrame = new(@"\bat\s+(?:[^\r\n]*?\s+in\s+)?(?<file>(?:[A-Za-z]:[\\/]|\\\\[^\\\r\n]+[\\][^\\\r\n]+|[\\/]|\.{1,2}[\\/]|[^\s:\r\n]+[\\/])[^\r\n]+?\.[A-Za-z0-9]+):line\s+(?<line>\d+)", RegexOptions.Compiled | RegexOptions.IgnoreCase);
    private static readonly Regex PythonFrame = new(@"File\s+""(?<file>[^""]+)"",\s+line\s+(?<line>\d+)", RegexOptions.Compiled | RegexOptions.IgnoreCase);
    private static readonly Regex JsRustFrame = new(@"(?:\(|\bat\s+)(?<file>(?:[A-Za-z]:[\\/]|/)?[^\s()\r\n]+?\.[A-Za-z0-9]+):(?<line>\d+)(?::\d+)?\)?", RegexOptions.Compiled);

    public static void Add(JsonObject report, string workingDirectory)
    {
        if (report["diagnosticContext"] != null) return;
        var remaining = TotalBudget;
        var seen = new HashSet<string>(OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal);
        var contexts = new JsonArray();
        var root = ResolveWorkspaceRoot(workingDirectory);

        foreach (var item in GetCandidates(report))
        {
            if (contexts.Count >= MaxLocations || remaining < 200) break;
            var candidate = ResolveCandidate(item, root);
            if (candidate == null) continue;
            var key = $"{candidate.Path}:{candidate.Line}";
            if (!seen.Add(key)) continue;
            var context = ReadSymbolContext(candidate.Path, root, candidate.Line, remaining);
            if (context == null) continue;
            contexts.Add(context.Value.Node);
            remaining -= context.Value.Length;
        }

        if (contexts.Count > 0)
        {
            report["diagnosticContext"] = contexts;
            report["diagnosticContextHint"] = "Likely implementation symbols are attached. Fix the code before requesting another full symbol read.";
        }
    }

    private static IEnumerable<JsonObject> GetCandidates(JsonObject report)
    {
        foreach (var name in new[] { "failures", "diagnostics", "errors" })
        {
            if (report[name] is not JsonArray items) continue;
            foreach (var item in items.OfType<JsonObject>()) yield return item;
        }
    }

    private sealed record Candidate(string Path, int Line, bool FromStack);

    private static Candidate? ResolveCandidate(JsonObject item, string root)
    {
        if (item["errors"] is JsonArray errors)
        {
            foreach (var error in errors.OfType<JsonObject>())
            {
                var stack = error["stack"]?.GetValue<string>() ?? "";
                foreach (var frame in ExtractFrames(stack))
                {
                    var candidate = Normalize(root, frame.File, frame.Line);
                    if (candidate != null && !IsTestPath(candidate.Path)) return candidate with { FromStack = true };
                }
            }
        }

        var file = (item["file"] ?? item["path"])?.GetValue<string>();
        var line = item["line"]?.GetValue<int>() ?? 0;
        return file == null || line <= 0 ? null : Normalize(root, file, line);
    }

    private static IEnumerable<(string File, int Line)> ExtractFrames(string stack)
    {
        if (string.IsNullOrWhiteSpace(stack)) yield break;
        foreach (var line in stack.Replace("\r\n", "\n").Split('\n'))
        {
            foreach (var regex in new[] { DotnetFrame, PythonFrame, JsRustFrame })
            {
                var match = regex.Match(line);
                if (!match.Success || !int.TryParse(match.Groups["line"].Value, out var number)) continue;
                yield return (match.Groups["file"].Value, number);
                break;
            }
        }
    }

    private static Candidate? Normalize(string root, string rawPath, int line)
    {
        try
        {
            var cleaned = rawPath.Replace('/', Path.DirectorySeparatorChar);
            var fullPath = Path.IsPathFullyQualified(cleaned) ? Path.GetFullPath(cleaned) : Path.GetFullPath(Path.Combine(root, cleaned));
            var realPath = RealPath(fullPath);
            var realRoot = RealPath(root);
            var relative = Path.GetRelativePath(realRoot, realPath);
            if (Path.IsPathRooted(relative) || relative == ".." || relative.StartsWith(".." + Path.DirectorySeparatorChar, StringComparison.Ordinal)) return null;
            if (!File.Exists(realPath) || new FileInfo(realPath).Length > MaxFileBytes) return null;
            var segments = relative.Split(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
            if (segments.Any(segment => IgnoredSegments.Contains(segment, StringComparer.OrdinalIgnoreCase))) return null;
            return new Candidate(realPath, line, false);
        }
        catch (Exception exception) when (exception is ArgumentException or NotSupportedException or IOException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    private static (JsonObject Node, int Length)? ReadSymbolContext(string path, string root, int line, int budget)
    {
        try
        {
            var (lines, _, _) = FileOutline.ReadAndDecodeFile(path);
            if (line <= 0 || line > lines.Length) return null;
            var entries = FileOutline.GetOutline(path, lines, "code");
            var entry = entries.LastOrDefault(candidate => candidate.Start <= line && line <= Math.Max(candidate.End, FileOutline.GetDeclaredEnd(path, lines, candidate)))
                ?? entries.LastOrDefault(candidate => candidate.Start <= line);
            var start = entry?.Start ?? Math.Max(1, line - 3);
            var end = entry == null ? Math.Min(lines.Length, line + 3) : Math.Min(lines.Length, FileOutline.GetDeclaredEnd(path, lines, entry));
            var title = entry?.Title;
            var symbol = title == null ? null : FileOutline.GetDeclaredSymbol(title);
            var relative = Path.GetRelativePath(root, path).Replace(Path.DirectorySeparatorChar, '/');
            var codeBudget = Math.Max(200, budget * 2 / 3);
            var text = FormatLines(lines, start, end, codeBudget);
            if (text.Length == 0) return null;
            var diffBudget = Math.Max(100, budget - text.Length - 420);
            var diff = SemanticGitDiff.GetOverlappingDiff(root, relative, start, end, diffBudget);
            var node = new JsonObject
            {
                ["file"] = relative,
                ["line"] = line,
                ["symbol"] = symbol ?? $"L{start}-L{end}",
                ["title"] = title,
                ["startLine"] = start,
                ["endLine"] = end,
                ["code"] = text,
                ["gitDiff"] = diff
            };
            var serializedLength = node.ToJsonString(JsonDefaults.Options).Length;
            var relatedBudget = Math.Min(600, budget - serializedLength - 32);
            if (relatedBudget >= 180)
            {
                var related = ReadRelatedSymbols(root, path, symbol, title, relatedBudget);
                if (related.Count > 0) node["relatedSymbols"] = related;
                serializedLength = node.ToJsonString(JsonDefaults.Options).Length;
            }
            if (serializedLength > budget)
            {
                var overflow = serializedLength - budget + 16;
                foreach (var field in new[] { "gitDiff", "code" })
                {
                    if (node[field]?.GetValue<string>() is not { Length: > 64 } value) continue;
                    node[field] = PlaywrightResultParser.Truncate(value, Math.Max(64, value.Length - overflow));
                    overflow = node.ToJsonString(JsonDefaults.Options).Length - budget + 16;
                    if (overflow <= 0) break;
                }
                serializedLength = node.ToJsonString(JsonDefaults.Options).Length;
            }
            return serializedLength <= budget ? (node, serializedLength) : null;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            return null;
        }
    }

    private static JsonArray ReadRelatedSymbols(string root, string sourcePath, string? symbol, string? title, int budget)
    {
        var related = new JsonArray();
        if (string.IsNullOrWhiteSpace(title)) return related;
        var typeNames = Regex.Matches(title, @"\b[A-Z][A-Za-z0-9_]*\b")
            .Select(match => match.Value)
            .Where(value => !string.Equals(value, symbol, StringComparison.Ordinal))
            .Distinct(StringComparer.Ordinal)
            .Take(4)
            .ToArray();
        var files = SearchCodeFiles(root, 400);
        foreach (var typeName in typeNames)
        {
            foreach (var file in files)
            {
                var item = ReadDeclaration(root, file, typeName, "type", budget - related.ToJsonString(JsonDefaults.Options).Length);
                if (item == null) continue;
                related.Add(item);
                break;
            }
            if (related.Count >= 2) return related;
        }
        if (!string.IsNullOrWhiteSpace(symbol))
        {
            foreach (var file in files)
            {
                if (string.Equals(file, sourcePath, OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal)) continue;
                var caller = ReadCaller(root, file, symbol, budget - related.ToJsonString(JsonDefaults.Options).Length);
                if (caller == null) continue;
                related.Add(caller);
                if (related.Count >= 2) break;
            }
        }
        return related;
    }

    private static JsonObject? ReadDeclaration(string root, string file, string requestedSymbol, string kind, int budget)
    {
        if (budget < 120 || !File.Exists(file) || new FileInfo(file).Length > MaxFileBytes) return null;
        var (lines, _, _) = FileOutline.ReadAndDecodeFile(file);
        var entry = FileOutline.GetOutline(file, lines, "code")
            .FirstOrDefault(candidate => string.Equals(FileOutline.GetDeclaredSymbol(candidate.Title), requestedSymbol, StringComparison.Ordinal));
        if (entry == null) return null;
        var end = Math.Min(lines.Length, Math.Min(FileOutline.GetDeclaredEnd(file, lines, entry), entry.Start + 5));
        var node = new JsonObject
        {
            ["kind"] = kind,
            ["file"] = Path.GetRelativePath(root, file).Replace(Path.DirectorySeparatorChar, '/'),
            ["symbol"] = requestedSymbol,
            ["startLine"] = entry.Start,
            ["endLine"] = end,
            ["code"] = FormatLines(lines, entry.Start, end, Math.Max(80, budget - 140))
        };
        return node.ToJsonString(JsonDefaults.Options).Length <= budget ? node : null;
    }

    private static JsonObject? ReadCaller(string root, string file, string requestedSymbol, int budget)
    {
        if (budget < 140 || !File.Exists(file) || new FileInfo(file).Length > MaxFileBytes) return null;
        var (lines, _, _) = FileOutline.ReadAndDecodeFile(file);
        var text = string.Join('\n', lines);
        var match = Regex.Match(text, $@"\b{Regex.Escape(requestedSymbol)}\s*\(", RegexOptions.CultureInvariant);
        if (!match.Success) return null;
        var line = text.AsSpan(0, match.Index).Count('\n') + 1;
        var entry = FileOutline.GetOutline(file, lines, "code")
            .LastOrDefault(candidate => candidate.Start <= line && line <= candidate.End);
        if (entry == null) return null;
        var caller = FileOutline.GetDeclaredSymbol(entry.Title) ?? $"L{line}";
        if (string.Equals(caller, requestedSymbol, StringComparison.Ordinal)) return null;
        var start = Math.Max(entry.Start, line - 1);
        var end = Math.Min(lines.Length, Math.Min(entry.End, line + 2));
        var node = new JsonObject
        {
            ["kind"] = "caller",
            ["file"] = Path.GetRelativePath(root, file).Replace(Path.DirectorySeparatorChar, '/'),
            ["symbol"] = caller,
            ["startLine"] = start,
            ["endLine"] = end,
            ["code"] = FormatLines(lines, start, end, Math.Max(80, budget - 140))
        };
        return node.ToJsonString(JsonDefaults.Options).Length <= budget ? node : null;
    }

    private static List<string> SearchCodeFiles(string root, int maximum)
    {
        var result = new List<string>();
        var directories = new Stack<string>();
        directories.Push(root);
        while (directories.Count > 0 && result.Count < maximum)
        {
            var directory = directories.Pop();
            try
            {
                foreach (var file in Directory.EnumerateFiles(directory))
                {
                    var extension = Path.GetExtension(file).ToLowerInvariant();
                    if (extension is ".cs" or ".ts" or ".tsx" or ".js" or ".jsx" or ".mjs" or ".cjs" or ".py" or ".go" or ".rs" or ".java" or ".kt")
                        result.Add(file);
                    if (result.Count >= maximum) break;
                }
                foreach (var child in Directory.EnumerateDirectories(directory).Reverse())
                {
                    var name = Path.GetFileName(child);
                    if (IgnoredSegments.Contains(name, StringComparer.OrdinalIgnoreCase) || name is ".git" or ".github") continue;
                    directories.Push(child);
                }
            }
            catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
            {
            }
        }
        return result.OrderBy(file => file, OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal).ToList();
    }

    private static string FormatLines(string[] lines, int start, int end, int budget)
    {
        var builder = new StringBuilder();
        for (var number = start; number <= end; number++)
        {
            var content = lines[number - 1].TrimEnd();
            if (content.Length > MaxLineChars) content = content[..MaxLineChars] + "...";
            var formatted = $"{number}: {content}";
            if (builder.Length > 0 && builder.Length + 1 + formatted.Length > budget) break;
            if (builder.Length == 0 && formatted.Length > budget) return formatted[..Math.Max(0, budget)];
            if (builder.Length > 0) builder.Append('\n');
            builder.Append(formatted);
        }
        return builder.ToString();
    }

    private static string ResolveWorkspaceRoot(string workingDirectory)
    {
        try
        {
            var start = new ProcessStartInfo("git")
            {
                WorkingDirectory = workingDirectory,
                UseShellExecute = false,
                RedirectStandardInput = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                CreateNoWindow = true,
                StandardOutputEncoding = new UTF8Encoding(false),
                StandardErrorEncoding = new UTF8Encoding(false)
            };
            start.ArgumentList.Add("rev-parse");
            start.ArgumentList.Add("--show-toplevel");
            using var process = Process.Start(start);
            if (process == null) return RealPath(workingDirectory);
            process.StandardInput.Close();
            var output = process.StandardOutput.ReadToEndAsync();
            var error = process.StandardError.ReadToEndAsync();
            if (!process.WaitForExit(5000))
            {
                try
                {
                    process.Kill(entireProcessTree: true);
                    process.WaitForExit(1000);
                }
                catch (InvalidOperationException) { }
                if (process.HasExited)
                {
                    _ = output.GetAwaiter().GetResult();
                    _ = error.GetAwaiter().GetResult();
                }
                return RealPath(workingDirectory);
            }
            _ = error.GetAwaiter().GetResult();
            if (process.ExitCode == 0)
            {
                var root = output.GetAwaiter().GetResult().Trim();
                if (Directory.Exists(root)) return RealPath(root);
            }
        }
        catch (Exception exception) when (exception is IOException or InvalidOperationException or System.ComponentModel.Win32Exception or UnauthorizedAccessException) { }
        return RealPath(workingDirectory);
    }

    private static bool IsTestPath(string path)
    {
        var normalized = path.Replace(Path.DirectorySeparatorChar, '/').ToLowerInvariant();
        var name = Path.GetFileName(normalized);
        return normalized.Contains("/tests/") || normalized.Contains("/__tests__/") || normalized.StartsWith("tests/")
            || name.EndsWith(".test.ts", StringComparison.Ordinal) || name.EndsWith(".spec.ts", StringComparison.Ordinal)
            || name.EndsWith(".test.tsx", StringComparison.Ordinal) || name.EndsWith(".spec.tsx", StringComparison.Ordinal)
            || name.EndsWith(".test.js", StringComparison.Ordinal) || name.EndsWith(".spec.js", StringComparison.Ordinal)
            || name.EndsWith("tests.cs", StringComparison.Ordinal) || name.EndsWith("test.cs", StringComparison.Ordinal)
            || name.EndsWith("_test.py", StringComparison.Ordinal) || name.StartsWith("test_", StringComparison.Ordinal)
            || name.EndsWith("_test.rs", StringComparison.Ordinal);
    }

    private static string RealPath(string path)
    {
        var current = Path.GetPathRoot(path) ?? "";
        foreach (var segment in path[current.Length..].Split([Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar], StringSplitOptions.RemoveEmptyEntries))
        {
            current = Path.Combine(current, segment);
            try
            {
                if (new DirectoryInfo(current).LinkTarget != null && Directory.ResolveLinkTarget(current, true) is { } target) current = target.FullName;
            }
            catch (Exception exception) when (exception is IOException or UnauthorizedAccessException) { }
        }
        return current;
    }
}
