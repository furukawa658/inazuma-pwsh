[![VS Marketplace](https://img.shields.io/visual-studio-marketplace/v/ShunsukeF.inazuma-pwsh)](https://marketplace.visualstudio.com/items?itemName=ShunsukeF.inazuma-pwsh)
[![Install in VS Code](https://img.shields.io/badge/install-VS%20Code-007ACC?logo=visualstudiocode&logoColor=white)](https://marketplace.visualstudio.com/items?itemName=ShunsukeF.inazuma-pwsh)
[![License: MIT](https://img.shields.io/github/license/furukawa658/inazuma-pwsh)](https://github.com/furukawa658/inazuma-pwsh/blob/main/LICENSE)

![Zuma reduces a 137,000-character log to a 1% serialized response and returns the likely symbol with the matching Git diff](https://raw.githubusercontent.com/furukawa658/inazuma-pwsh/main/vscode-extension/media/context-to-fix.gif)

Zuma summarizes a build log and returns the likely source symbol with the matching Git diff.

# Zuma MCP - 99% Smaller Serialized Responses vs Source Data

**No PowerShell required for log compression, smart file reads, or loop protection.**

**Turn a 137,000-character source log into a serialized MCP response about 1% as large.**

Stop your agent from repeatedly reading full files and giant build logs. Zuma MCP gives Copilot and Claude Code focused reads, structured failure diagnostics, and loop protection. When a build or test fails, Zuma can return the likely implementation symbol, a bounded source excerpt, and only the matching Git diff hunk in the first response.

**Native Rust + C# core** | **Up to 99% smaller serialized MCP response payloads versus source data** | **Loop circuit breaker** | **No Zuma-operated external service**

[VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=ShunsukeF.inazuma-pwsh) | [GitHub repository](https://github.com/furukawa658/inazuma-pwsh)

## Measured context savings

| Scenario | Raw source | Zuma response | Returned |
| --- | ---: | --- | ---: |
| 137,000-character execution log | 137,000 chars | `summarize_log` | **1%** (about 1,370) |
| Appended one-line log delta | 137,000+ chars | `query_capsule` | **0.125%** |
| 68,000-character Markdown design | 68,000 chars | `peek_file` | **7%** (about 4,760) |
| 300 KB chat session handoff | 300 KB | `zuma_handoff` | **under 2%** (capped at 6,000) |

These measurements compare serialized MCP response characters with source characters. They are reproducible per-file and per-session response budgets, not whole-chat token or billing claims.

## Quick start

### VS Code

```text
ext install ShunsukeF.inazuma-pwsh
```

1. Trust the workspace, start the MCP server, and approve its tools.
2. Run **Zuma MCP: Setup Agent Instructions**.
3. Build or test normally. A failed structured result can include `diagnosticContext`, `code`, and `gitDiff`.

The extension registers its platform binary, MCP provider, and PowerShell worker automatically.

### Claude Code

1. Download the matching platform VSIX from [GitHub Releases](https://github.com/furukawa658/inazuma-pwsh/releases) and extract it.
2. Keep the files together under `server/<runtime>/`.
3. Register the executable with `claude mcp add zuma -- /absolute/path/to/InazumaPwsh` (`InazumaPwsh.exe` on Windows).
4. Add the routing rules from **Zuma MCP: Setup Agent Instructions** to `CLAUDE.md`.

PowerShell 7 is optional. Only `zuma_shell` requires it; file reading, diagnostics, and other tools remain available without `pwsh`.

## Why developers use Zuma

- **Fix from the first failure.** Attach the likely production symbol and matching Git diff hunk instead of asking the agent to read the whole failure path.
- **Read exactly what matters.** Inspect outlines, symbols, line ranges, grouped log errors, and bounded evidence capsules.
- **Do not replay unchanged reads.** Repeated file and log reads return a compact duplicate marker while the source is unchanged.
- **Stop repeated-failure loops.** A circuit breaker trips when the same command, failure, and Git diff repeat.
- **Run only the checks in scope.** Select affected tests and return only new compiler, lint, build, and test regressions.
- **Keep shell state.** Reuse PowerShell variables, modules, imports, and the working directory in a dedicated chat session.
- **Hand off a bounded next step.** Move goal, Git state, verification, and next action into a fresh chat without replaying the previous transcript.

![Measured before-and-after context reduction](https://raw.githubusercontent.com/furukawa658/inazuma-pwsh/main/vscode-extension/media/before-after.gif)

## Measured context reduction

On a 137,000-character log, Zuma returned a `store_capsule` response of 0.318% of the source size and a Delta Context response of 0.125% after the log grew by one line. The 1.0 Context API exposes seven purpose-based routers and preserves direct compatibility calls for existing clients. The packaged smoke test checks capsule budgets, context storage, compilation, parallel execution, cancellation, build, handoff, and parent lifetime.

These figures measure serialized MCP response characters against source characters. They are reproducible response-budget checks, not whole-chat token or billing measurements. The packaged real-smoke test, which CI runs on Windows, Linux, and macOS, fails if the initial response reaches 5% of the source or the delta response reaches 1%.

<details>
<summary>Explore all 7 purpose-built routers and compatibility tools</summary>

## Available Tools (7 Routers)

| Router | Operations |
| --- | --- |
| `zuma_task` | `set`, `get`, `clear` |
| `zuma_shell` | `execute`, `reset_session`, `list_sessions` |
| `zuma_execute` | `verify_all`, build, test, lint, type-check, and affected-test runners |
| `zuma_read` | File outlines, sections, symbols, log summaries, file search, and trace inspection |
| `zuma_context` | Capsules, semantic Git diff, context memory, compilation, and read planning |
| `zuma_gate` | `get`, `set`, `reset` execution-loop protection and `set_budget`, `clear_budget` output budgets |
| `zuma_handoff` | `prepare` a bounded chat handoff |

The existing direct tool names remain callable for compatibility. New clients should use the routers and pass the operation that selects the implementation.


### Task anchor

| Tool | Purpose |
| --- | --- |
| `set_task_anchor` | Register the current goal, target, acceptance criteria, out-of-scope items, and absolute allowed paths. Zuma appends the anchor to later tool responses. |
| `get_task_anchor` | Return the active task anchor. |
| `clear_task_anchor` | Clear the active task anchor after the task is complete or when a new unrelated task starts. |

Set an anchor once at the start of a substantial task and update it when the goal or scope changes. Path-bearing tool calls outside `allowedPaths` return a `scopeWarnings` entry; this is a reminder, not a filesystem sandbox. Anchor state stays in the Zuma server process and is not persisted with the chat or included in handoff logs.

### Execution Gate

| Tool | Purpose |
| --- | --- |
| `get_execution_gate` | Return the current `manual`, `incremental`, or `milestone` mode, repeat threshold, and tripped circuits. |
| `set_execution_gate` | Change the mode and gate thresholds for the current server process. |
| `reset_execution_gate` | Clear repeat-failure history and tripped circuit state. |

The circuit breaker is shared by typed diagnostic tools and test commands run through `execute_powershell`. It compares the command, structured failure signature, and Git diff. The default threshold is three identical failures. In `incremental` mode, an unscoped full test run is blocked and the agent is directed to `run_affected_tests` or a specific test target. `milestone` permits full suites.

### Persistent PowerShell 7 Sessions

| Tool | Purpose |
| --- | --- |
| `execute_powershell` | Run a script in a persistent session and return structured data, output, errors, exit code, and `fullLogPath` when truncated. |
| `list_powershell_sessions` | List active sessions with location, creation time, last-used time, and busy state. |
| `reset_powershell_session` | Recreate one worker and its session state. Files and OS environment settings are not reverted. |

### Structured diagnostics

| Tool | Purpose |
| --- | --- |
| `run_dotnet_build` | Run a build and return the exit code and SARIF compiler diagnostics. Warnings are omitted by default. |
| `run_dotnet_test` | Run `dotnet test` and return test counts and failures with file, line, message, and stack from its TRX reports. |
| `run_affected_tests` | Select tests from Git changes, untracked files, naming conventions, and relative imports, then run each detected runner once. |
| `verify_all` | Build an ordered verification plan from Git changes, stop at the first failed step, and run affected tests last. |
| `run_playwright` | Run locally installed Playwright and return test counts, failures, and attachment paths from its JSON report. |
| `inspect_playwright_trace` | Inspect a trace ZIP for failed actions, HTTP and console errors, and a DOM excerpt. |
| `run_bun_test` | Run `bun test` and return test counts and failures with file, line, message, and stack from its JUnit XML report. |
| `run_pytest` | Run pytest and return test counts and failures with file, line, and message from its JUnit XML report. |
| `run_vitest` | Run locally installed Vitest once (`vitest run`) and return test counts, failures, and file-level errors from its JSON report. |
| `run_tsc` | Run the locally installed TypeScript compiler (`tsc --noEmit`) and return diagnostics with file, line, column, code, and message. |
| `run_eslint` | Run the locally installed ESLint and return counts, per-rule counts, and problems with file, line, column, rule, and message. |
| `run_cargo_check` | Run `cargo check` and return Rust compiler errors and warnings with file, line, column, code, and message. |

### File and log reading

| Tool | Purpose |
| --- | --- |
| `peek_file` | Return a text file's type, encoding, line count, outline with line ranges, and a `FULL` or `PARTIAL` reading recommendation. |
| `read_section` | Return one outline entry by title search, or a line range, with line numbers and a `nextLine` for continuation. |
| `read_symbol` | Return one exact named declaration from a code file, including decorators and the complete symbol range. Overloads can be selected with `occurrence`. |
| `summarize_log` | Group matching log lines with counts and context, and return the last lines of the log. |
| `search_files` | Search text files under a directory with a regex and return per-file match counts and the first matching lines. |

Exact repeated `peek_file`, `read_section`, `read_symbol`, and `summarize_log` calls for the same file version return `status: "duplicate"` and omit the prior response body for five minutes. A changed file size or timestamp automatically invalidates the marker.

### Evidence capsules

| Tool | Purpose |
| --- | --- |
| `store_capsule` | Save a local file or supplied text as content-addressed evidence and return a compact capsule ID, source hash, counts, and query hint. |
| `query_capsule` | Return selected lines, regular-expression matches, or the appended delta from `baseCapsuleId`, omitting lines already returned in the same server process. |

Prefer `sourcePath` over `content` so large evidence does not enter the chat request. Capsules are local temporary plaintext, deduplicated by content hash, and limited to 20 MB each, 100 capsules, 200 MB total, and three days. Potential credentials or sensitive URLs block content from `query_capsule`; the local capsule remains available to the operating-system user. `ZUMA_CAPSULE_DIRECTORY` can override the default `%TEMP%/inazuma-pwsh-capsules` location.

### Context engine

| Tool | Purpose |
| --- | --- |
| `semantic_git_diff` | Compare a worktree with a Git revision and return declaration-level additions, removals, and modifications instead of a raw text diff. |
| `analyze_impact` | Return bounded changed symbols, syntactic callers, affected tests, risk, scope breaches, and recommended next actions for a change. |
| `remember_context` | Persist a fact, decision, unknown, next action, or invalidation marker under a stable key. |
| `query_context` | Search active structured records for one workspace without replaying prior source text. |
| `compile_context` | Compile the current Goal, Facts, Decisions, Unknowns, NextAction, Invalidated records, and evidence references under a character budget. |
| `plan_context_read` | Rank changed files, symbols, sections, and relative dependencies to propose the smallest next read for a question. |

Context records are local plaintext JSONL files separated by workspace hash under `%TEMP%/inazuma-pwsh-context`. Reusing a kind and key deactivates the older value; an `invalidated` record removes an old key from active queries. Secret-like values are redacted before storage. `ZUMA_CONTEXT_DIRECTORY` overrides the directory. No cloud service or model is called.

### Chat handoff

| Tool | Operation | Purpose |
| --- | --- | --- |
| `zuma_handoff` | `prepare` | Replays an explicitly selected VS Code chat session and returns a bounded local summary with Git state, the latest Zuma verification, and the next action. |

Handoff access is disabled by default. Enable `inazumaPwsh.handoff.enabled` in a trusted workspace, then call `zuma_handoff` with `operation: prepare` without a session to list candidates. Select one `sessionId` or `sessionPath` for a second call and pass `nextActionHint`. Zuma does not read an unsent editor draft as the next action, never silently chooses the newest chat, and never saves the handoff unless a client explicitly keeps the returned text.

### Native Rust + C# Architecture

Every packaged platform starts the Rust MCP front end for UTF-8 Markdown and code outlines, explicit line ranges, Git-aware search, log summaries, C#/TypeScript Tree-sitter symbol parsing, semantic diffs, and impact analysis. It forwards PowerShell sessions, unsupported languages, non-UTF-8 fallback, and build/test diagnostics to the self-contained C# compatibility core when required.

### Asynchronous tool calls

Clients using MCP protocol revision `2026-07-28` and the `io.modelcontextprotocol/tasks` extension can request PowerShell, build, test, lint, and type-check tools as MCP Tasks. Clients without Tasks opt-in retain synchronous responses. File-reading, log, and trace tools remain synchronous.

</details>

## Try it in a chat

After installing the extension and approving its MCP tools, ask your agent to use Zuma MCP. For example:

- "Use a dedicated Zuma MCP session for this chat. Set a task anchor for the target, acceptance criteria, and allowed paths. Load my module, then reuse it for the next commands."
- "Build this .NET project with Zuma MCP. Keep the task anchor focused on this build, then show the compiler errors first and consult the full log if compilation is outside the report."
- "Run this project's Playwright tests and summarize the failures and available trace paths."
- "Inspect this Playwright trace for failed actions, HTTP errors, and console errors."
- "Run the pytest suite with Zuma MCP and fix the first failure."
- "Run `bun test` with Zuma MCP and show me the failing files and lines."
- "Run Vitest with Zuma MCP for `src/utils` only and explain why the import failed."
- "Peek at this design document with Zuma MCP, then read only the section about approvals."
- "Read the `RunAsync` symbol in this C# file, then fix the cancellation path."
- "Summarize the errors in this build log with Zuma MCP before opening it."
- "List safe chat-handoff candidates, let me choose one, then prepare the next chat context."

The agent must choose and reuse a unique `sessionId` to keep chat state separate. Trace inspection complements browser-based visual checks; it does not verify how a page looks.

## What's new in 1.3.2

- **PowerShell-free core workflow.** Log compression, focused reads, semantic analysis, and loop protection remain available even when PowerShell 7 is not installed.
- **Marketplace-first measured value.** The listing leads with reproducible payload reductions and their source-to-response measurement boundaries.
- **Packaged release media.** Comparison GIFs ship with the extension instead of depending on stale external paths.

## What's new in 1.3.0

- **Lazy native runtimes.** UTF-8 code and Markdown reading plus semantic Git operations run in native Rust, while the C# compatibility core starts only when required.
- **Predictive impact context.** Failed checks can return bounded changed symbols, likely callers, affected tests, scope risk, and matching source context.
- **Normalized protocol surface.** Routers and direct compatibility calls share one dispatch path, including opt-in MCP Tasks.

## What's new in 1.2.1

- **Workspace-scoped handoff.** Candidate chat sessions are filtered to the active single-root or multi-root workspace.
- **Git-aware handoff.** The next chat receives bounded hunk summaries and keeps them when the response is trimmed.
- **Measured chat savings.** Handoffs record source and response bytes for both explicit paths and session IDs.

## What's new in 1.2.0

- **Predictive diagnostic context.** Failed structured builds and tests can attach the likely production symbol, source excerpt, and matching Git diff hunk in the same response.
- **One-click agent routing.** **Zuma MCP: Setup Agent Instructions** adds idempotent Copilot or Claude Code rules after confirmation.
- **Visible loop protection.** VS Code notifies the user when Zuma blocks a repeated build or test failure.

## What's new in 1.1.0

- **Ordered verification.** `verify_all` selects checks from tracked and untracked Git changes and returns the first failure plus compact step summaries.
- **Output budgets.** `zuma_gate` warns at 20% and 10% remaining and preserves essential handoff details after exhaustion.

## What's new in 1.0.0

- **Purpose-based routers.** The public MCP surface has seven routers instead of 33 flat tools.
- **Stable direct compatibility.** Existing direct tool names remain accepted by the implementation.
- **Status-bar coverage.** Savings and execution-gate status bars continue to report measured reads and calls.

## What's new in 0.14.0

- **Context Compiler.** `remember_context`, `query_context`, and `compile_context` keep facts, decisions, unknowns, next actions, evidence references, and invalidations as bounded local state.
- **Query-first Planner.** `plan_context_read` ranks changed files, outline symbols, source terms, and relative dependencies, then recommends the smallest `read_symbol` or `read_section` call.
- **Semantic Git Diff.** `semantic_git_diff` compares tracked and untracked worktree content at declaration level and returns additions, removals, and modifications without replaying a raw diff.
- **33-tool contract.** C# and Rust expose the same context tools, with packaged smoke coverage and workspace-scoped local JSONL storage.

## What's new in 0.13.0

- **Evidence Capsule + Delta Context.** Save large files and logs locally, then return a compact ID, targeted lines, regular-expression matches, or appended-only content.
- **Redundant Read Guard.** Repeated file outlines, section reads, symbol reads, and log summaries return a compact duplicate marker while the source is unchanged.
- **Response budgets in CI.** Packaged checks enforce a 5% initial capsule response and a 1% delta response against a 137,000-character source.

## What's new in 0.12.1

- **Marketplace clarity.** The listing now leads with log compression, focused file reads, task anchors, and handoff rather than implementation details.
- **Shorter onboarding.** The README starts with installation, measured examples, and the tools needed for the primary workflow.

Release notes for all versions are in [CHANGELOG.md](https://github.com/furukawa658/inazuma-pwsh/blob/main/CHANGELOG.md).

## Requirements and installation

- VS Code 1.101 or later. Windows x64 is the verified platform; Linux (x64, arm64) and macOS (x64, arm64) are supported but experimental (see "Notes").
- PowerShell 7 (`pwsh.exe` on Windows, `pwsh` on Linux/macOS) is optional. It is resolved only on the first `zuma_shell` call. The server searches `PATH` and standard install locations, or uses the `inazumaPwsh.pwshPath` setting / `INAZUMA_PWSH_PATH`. When unavailable, non-shell tools continue to work and `zuma_shell` returns `PWSH_NOT_FOUND` with installation guidance.
- The extension bundles a Rust MCP server, a self-contained C# compatibility core, and the worker script (`powershell-worker.ps1`) for every platform. The worker starts only when a persistent PowerShell session is created.
- A trusted workspace. The extension runs in the local extension host, including when a remote workspace is open; it does not switch to the remote shell or filesystem.
- Install the VSIX for your platform (win32-x64, linux-x64, linux-arm64, darwin-x64 or darwin-arm64) using **Extensions: Install from VSIX** or from the Visual Studio Code Marketplace. The extension registers its MCP server automatically; no `mcp.json` entry is required. Follow VS Code's prompts to trust the workspace, start the server, and approve tool calls.
- Build diagnostics require the .NET SDK; Playwright diagnostics require Node.js and a locally installed Playwright package. `run_bun_test` requires Bun on `PATH`, `run_pytest` requires a Python interpreter with pytest installed, and `run_vitest` requires Node.js and a locally installed Vitest package.

## Related tools

| When you need... | Extension | Role |
| --- | --- | --- |
| Long-term recall across chats | [Kioku](https://marketplace.visualstudio.com/items?itemName=ShunsukeF.kioku-search) | Saves and searches lessons from earlier tasks. |
| Overnight continuation with a credit limit | [Eien](https://marketplace.visualstudio.com/items?itemName=ShunsukeF.eien) | Resumes stalled work and stops at the configured budget. |
| A fresh chat before context gets overloaded | [Tsugi](https://marketplace.visualstudio.com/items?itemName=ShunsukeF.tsugi) | Creates a reviewed handoff prompt for the next chat. |
| A reusable workflow from a completed task | [Waza](https://marketplace.visualstudio.com/items?itemName=ShunsukeF.waza) | Compiles a selected workflow into an Agent Skill. |

The Zuma MCP project code is licensed under the MIT License, copyright 2026 Shunsuke F. Bundled third-party components retain their own licenses; see `LICENSE` and `THIRD-PARTY-NOTICES.txt` for details. Repository: https://github.com/furukawa658/inazuma-pwsh

## Notes

- Zuma MCP was formerly InazumaPwsh; the extension ID (`ShunsukeF.inazuma-pwsh`), setting keys (`inazumaPwsh.*`), environment variables, executable names, and the log folder keep their inazuma names for compatibility.
- Linux and macOS are experimental. On Linux/macOS there is no Job Object, so workers may be orphaned if the server process crashes.
- Details on sessions, output limits, cancellation, execution gates, and building from source are in [docs/reference.md](https://github.com/furukawa658/inazuma-pwsh/blob/main/docs/reference.md).

### Sessions and output

- Choose a unique `sessionId` for each chat and reuse it within that chat. If omitted, calls share the `default` session. Calls with the same ID run sequentially; different IDs can run concurrently.
- Variables, modules, and the current location are retained per session until `reset_powershell_session` or an unexpected worker process termination. This separation is not a security boundary.
- There are at most six sessions, including `default`. Idle sessions expire after 10 minutes.
- `maxOutputChars` limits `output` to 1,000 through 50,000 characters, with a default of 6,000. When output is truncated, the full log is saved locally.

Timeouts, `compactResponse`, Python standard input, MCP Tasks, execution gates, and the limits of each diagnostic tool are described in [docs/reference.md](https://github.com/furukawa658/inazuma-pwsh/blob/main/docs/reference.md).

### Safety and logs

Scripts run with the current user's permissions. Zuma MCP is not a security sandbox, and syntax checks do not restrict unauthorized system operations. Connect only trusted local clients, and do not put credentials in scripts. Avoid interactive commands, GUI prompts, authentication prompts, and elevation requests.

Full logs are saved as UTF-8 under `%TEMP%/inazuma-pwsh-logs/`. `fullLogPath` identifies an execution log; `fullReportPath`, when present, identifies detailed structured diagnostics. Logs older than 3 days, or beyond 200 MB in total, are deleted at server startup, and they may contain sensitive output. Review and remove them when no longer needed.

Cancellation and timeout behavior is described in [docs/reference.md](https://github.com/furukawa658/inazuma-pwsh/blob/main/docs/reference.md).

### Build and verification

Build commands, reproducibility notes, and the limits of the test suite are in [docs/reference.md](https://github.com/furukawa658/inazuma-pwsh/blob/main/docs/reference.md).
