# v1.22 MCP client + shared second brain — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`) syntax.

**Goal:** LairZ can use tools from MCP servers (stdio), with per-tool permissions, so the owner's copy reaches the shared Obsidian second brain.

**Architecture:** A small generic MCP client in `src/mcp/` (JSON-RPC 2.0 over a child process's stdin/stdout). Servers come only from the local file `~/.config/lairz/mcp.toml` (never shipped in the repo; none exist by default). Their tools join the model's tool list as `mcp__<server>__<tool>` and run through the same agent loop, guard and approval popup as built-in tools.

**Tech Stack:** Rust, serde_json, toml (already deps), std::process. No new crates unless unavoidable.

**Spec:** this file (owner decisions 2026-12-09, recorded in the SDD ledger):
- Generic MCP client; the owner's servers live only in the local mcp.toml.
- Vault rules: reads never ask; writes are free only inside the configured free-write folder (owner: `Agents`), anywhere else they ask; delete/move always ask.
- Per-server allowed-tools list (keeps the tool list small for small models); `/mcp` command.
- Shared brain: one hub note for all AIs; LairZ tells the model where it is.

## Global Constraints
- Nothing user-specific in the repo: no vault path, no server names in defaults, docs use a placeholder example.
- No mcp.toml → no MCP code path runs, no extra tool schemas, behaviour identical to v1.19.2.
- MCP tools obey the permission modes: `plan` allows only tools classed read; the guard decides Run/Ask/AlwaysAsk like built-in tools; loop detection applies.
- A server that fails to start or times out never blocks the UI or the chat: its tools are left out and `/mcp` shows the error.
- Child processes are killed (process group) when LairZ exits or the server is disabled.
- Tool results are capped like other tools (`tools::cap`) and pass through secret masking at render time.

## mcp.toml format (Task 1 parses it)
```toml
[servers.notes]                 # server name: [a-z0-9_-]+, used in tool names
command = "npx"
args = ["-y", "some-mcp-server@1.2.3", "/path/to/vault"]
enabled = true                  # default true
timeout_s = 30                  # per request, default 30; startup gets 60
allowed_tools = []              # empty = all tools the server lists
read_tools = ["read_note", "search_notes"]   # never ask (allowed in plan mode)
write_tools = ["write_note", "patch_note"]   # ask, unless the path is inside free_write
always_ask_tools = ["delete_note", "move_note"]
path_args = ["path", "notePath"]  # argument names that hold a vault-relative path
free_write = ["Agents"] # path prefixes where write_tools run without asking
hub = "Agents/_index.md" # optional: shared-brain entry note
```
Tools not listed in read/write/always_ask are treated as write tools with no path (ask). Path check: normalize (no `..`, strip leading `/` and `./`), prefix match on whole path components.

## Review Focus
1. Server prints non-JSON lines or logs on stdout → skip them, don't crash.
2. Server dies mid-call → the call gets an error result, the tool_call id still gets exactly one result.
3. Path escape: `Agents/../../secret.md` or `AgentsX/x.md` must NOT count as inside free_write.
4. Huge tools/list (100+ tools) → only allowed_tools reach the model.
5. Esc/stop during an MCP call → the call is abandoned without freezing the UI.

---

### Task 1: MCP client core (`src/mcp/`)
**Files:** create `src/mcp/mod.rs` (config + manager), `src/mcp/client.rs` (one server: spawn, JSON-RPC), `src/mcp/fake.rs` (debug/test-only fake MCP server, like `src/tools/fake.rs`).
**Interfaces (produces):**
- `pub struct McpConfig { pub servers: BTreeMap<String, ServerCfg> }`, `pub fn load(path) -> Result<McpConfig, String>`; `ServerCfg` fields as in the toml above.
- `pub struct Client` with `fn start(name, &ServerCfg) -> Result<Client, String>` (spawn with process_group(0), `initialize` with `protocolVersion: "2025-06-18"`, `capabilities: {}`, `clientInfo: {name:"lairz", version}`, then `notifications/initialized`), `fn list_tools(&mut self) -> Result<Vec<McpTool>, String>` (handles `nextCursor` paging), `fn call(&mut self, tool, args: Value, cancel: &AtomicBool) -> Result<ToolOut, String>` (`tools/call`; result `content[]` text parts joined; `isError` → ok=false; image/other parts → `[image]`/`[<type>]` placeholder), `Drop` kills the group.
- `McpTool { name, description, input_schema: Value }`.
- Reader thread per client: reads stdout lines, ignores non-JSON lines and notifications, routes responses by id over a channel; per-request timeout.
- [ ] Tests first (with the fake server binary path or an in-process fake via `std::process::Command` on the test binary — follow how src/tools/fake.rs is run): initialize+list, paging, call ok, isError, non-JSON noise lines, server exits mid-call → Err, timeout → Err, cancel → Err quickly, config parse (defaults, bad name rejected).
- [ ] Implement; `cargo test` green, 0 warnings. Commit `wip: mcp client core`.

### Task 2: permissions + tool wiring
**Files:** `src/tools/mod.rs` (Kind::Mcp or classify into Read/Edit, schemas), `src/tools/guard.rs`, `src/convo.rs`/`src/app.rs` (start manager, dispatch calls), `src/mcp/mod.rs` (Manager: starts enabled servers on a thread at app start, holds clients + tool lists, status per server).
- Tool names to the model: `mcp__<server>__<tool>`; description prefixed `[<server>] `; parameters = the server's inputSchema (fallback `{"type":"object"}`). Only allowed_tools. In `plan` mode only read_tools are listed.
- Guard: read → Run in every mode; write with all path_args inside free_write → Run in auto/full, Ask in ask; write outside / unknown → Ask (Run only in full); always_ask → AlwaysAsk("<server> <tool> always asks"). Approval popup shows server, tool and the args JSON pretty (capped).
- Execution on the existing tool thread; cancel honoured.
- [ ] Tests first: path classification table (Review Focus 3), guard verdicts per mode, schema names, plan-mode filtering, a convo-level test with the fake MCP server (call runs, result returned with the right tool_call id; server dead → error result).
- [ ] Commit `wip: mcp tools in the agent loop`.

### Task 3: `/mcp` command + brain pointer + docs
- `/mcp`: lists servers: name, state (starting/ready/error: msg/disabled), tool count, allowed count; `/mcp restart <name>` restarts one.
- If a server has `hub` set and is ready: add ONE line to the system message: `Shared second brain: for non-trivial tasks first read "<hub>" with mcp__<server>__read_note (or the server's read tool), then only the notes it points to. Write notes only where allowed.` (exact read tool = first of read_tools containing "read", else omit the tool name). Still exactly one system message.
- README section "MCP servers" with a placeholder example; MAP.md lines.
- [ ] Tests first: /mcp output; system message contains the hub line only when hub set + ready; no mcp.toml → request identical to before (no tools added, no line).
- [ ] Commit `wip: /mcp and shared-brain pointer`.
