# LairZ PC Control (tools + permission modes) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let the chat model in LairZ call tools (shell, files, web, todo, its own model servers) in an agent loop, gated by four permission modes and an approval popup; then subagents and `/multiagent`.

**Architecture:** New `src/tools/` module (schemas, runners, guard, parser, secret masking). `stream.rs` sends `tools` and collects `tool_calls`; `App` runs a loop: answer → guard each call → run / ask → append results → re-send, until an answer has no calls. UI adds tool lines and an approval popup.

**Tech Stack:** Rust, ratatui 0.29, crossterm 0.28, ureq 2, serde_json; new crates (2026-12-09 revision): `ignore`, `globset`, `regex`, `similar`, `libc` (all targets). No Python anywhere.

**Revised 2026-12-09:** versions renumbered (v1.17 = macOS, already shipped): this plan ships v1.18.0.0 → v1.21.0.0. Spec section "Revision 2026-12-09" wins where it differs.

**Spec:** `docs/superpowers/specs/2026-11-28-pc-control-tools-design.md`

## Global Constraints
- 4-level version `MAJOR.FEATURE.CHANGE.FIX` via `scripts/bump.sh`; one commit per version with a "Potential issues" section; push to `git@github-helyx7:helyx7/lairz.git` ONLY after the user says yes (ask every time).
- Never start/stop/restart real model units in tests (Qwen4 is running and in use); fake servers on free ports only.
- Always ONE system message (Qwen template 500s on 2+); tool instructions are joined into it.
- Shell = `config.shell` if set, else `$SHELL`, else `bash`, else `sh`; run `<shell> -c <cmd>`; stdin `/dev/null`; cwd = LairZ start dir (`/cd` changes it); timeout 120 s default, max 600 s; output cap 30 KB (head 15 KB + tail 15 KB).
- Modes: `plan` (start default), `ask`, `auto` (auto-edit), `full`. Remembered per profile in `profile.toml` `mode`; `full` is saved as `auto`.
- Popup choices in order: 1 allow this one, 2 allow for this task, 3 allow for this chat, 4 no — tell it what to do instead; esc = deny. Always-ask items show only 1 and 4.
- Max 3 broken tool calls in a row, then stop the loop with a visible error.
- Don't change the existing look outside the new chat elements; verify with colored screen-dump diffs vs v1.17 build.
- Tests use scratch `XDG_CONFIG_HOME` + `XDG_DATA_HOME`; tmux tests on `tmux -L ztest` with `default-shell /usr/bin/zsh`.
- Per-model `tools = true|false` in `models.toml`, default true.

## Review Focus
1. Model emits a tool call while the user hits esc esc mid-shell-command → child process killed, loop ends, no orphan.
2. Tool call arguments split over many SSE deltas, two calls in one answer (parallel calls with `index` 0 and 1) → both run in order, both results sent back with matching `tool_call_id`.
3. `server_restart` on the chat's own unit → stream ends, loader waits `/health`, loop resumes with result; if the server never comes back (loader failed) the loop stops with an error, not a hang.
4. Shell command output with invalid UTF-8 or a 50 MB dump → lossy decode, capped, UI stays responsive.
5. Model writes a script then runs it in `full` mode → always-ask fires (script in `ai_written`).

Each line has a test in the owning task (marked **RF n**).

---

## Who does what (revised 2026-12-09)
- Claude (main session) implements every task in order, TDD.
- Haiku teammate (Agent subagent, model haiku): after each version's tasks, reviews the diff (bugs, spec gaps, Global Constraints) → Claude fixes → `cargo test` + tmux e2e → Claude asks the user → commit + push.
- Order: 1 → 2 → 3 → 4 → 5 → 6 → 7 → **v1.18.0.0** → 8 → 9 → **v1.19.0.0** → 10 → 11 → 12 → **v1.20.0.0** → 13 → 14 → 15 → **v1.21.0.0**.

---

### Task 1: Tool registry and runners

**Files:**
- Create: `src/tools/mod.rs`, `src/tools/exec.rs` (shell, read, write, edit, todo), `src/tools/search.rs` (ls, glob, grep via `ignore` + `globset` + `regex`), `src/tools/web.rs` (web_fetch + HTML-to-text)
- Modify: `src/main.rs` (`mod tools;` only), `Cargo.toml` (add `ignore`, `globset`, `regex`, `similar`; move `libc` to all targets)

**Interfaces:**
- Produces:
  - `pub struct ToolCall { pub id: String, pub name: String, pub args: serde_json::Value }`
  - `pub enum Kind { Read, Edit, Exec, Server }`; `pub fn kind(name: &str) -> Option<Kind>`
    (read: read, ls, glob, grep, web_fetch, server_status, server_logs, todo; edit: write, edit; exec: shell; server: server_restart)
  - `pub fn schemas(shell_name: &str, plan: bool) -> serde_json::Value` — OpenAI `tools` array; `plan` = read kinds only.
  - `pub struct ToolCtx { pub cwd: PathBuf, pub shell: PathBuf, pub read_files: HashSet<PathBuf>, pub ai_written: HashSet<PathBuf>, pub todo: Vec<(String, bool)> }`
  - `pub fn resolve_shell(cfg_shell: &str) -> PathBuf`
  - `pub struct ToolOut { pub text: String, pub ok: bool }`
  - `pub fn run(call: &ToolCall, ctx: &mut ToolCtx, cancel: &Arc<AtomicBool>) -> ToolOut` (server tools excluded; App handles them in Task 10)
  - `pub fn cap(bytes: &[u8]) -> String` — lossy UTF-8, 30 KB head/tail cap with `\n… [N bytes cut] …\n`.

- [ ] **Step 1: Write failing tests** in `src/tools/exec.rs`:
  `resolve_shell("")` with `SHELL=/usr/bin/zsh` → `/usr/bin/zsh`; with `SHELL` unset → path ending `bash` or `sh`.
  `shell_runs_in_cwd`: `echo $PWD` in a temp cwd → text == cwd.
  `shell_timeout`: `sleep 5` with `timeout: 1` → `ok == false`, text contains `timed out after 1 s`.
  `shell_cancel` (**RF 1**): set `cancel` after 200 ms on `sleep 30` → returns < 2 s, `ok == false`, no child left (`pgrep -f "sleep 30"` empty — use a unique duration like `sleep 31.7`).
  `cap_big_and_invalid_utf8` (**RF 4**): 50 MB of `0xff` + text → result ≤ 31 KB, contains `bytes cut`.
  `edit_requires_unique`: `edit` with `old` occurring 0 or 2 times → `ok == false` with `found 0 times` / `found 2 times`.
  `write_existing_needs_read`: `write` on existing unread file → `ok == false`, `read it first`; after `read` → ok, path in `ai_written`.
  `glob`, `grep`, `ls` return relative paths sorted; `todo` replaces the list and echoes it.
- [ ] **Step 2: Run** `cargo test tools::` — Expected: FAIL (module missing).
- [ ] **Step 3: Implement** the interfaces. Shell: `Command::new(shell).arg("-c").arg(cmd)`, `process_group(0)`, poll `try_wait` every 50 ms, on timeout/cancel `libc::killpg(pgid, SIGKILL)`. Output = stdout + stderr + `exit code N`. `grep {pattern, path?, glob?}` = `ignore::WalkBuilder` (respects .gitignore, skips binary files) + `regex::Regex`, output `path:line:text`, max 200 hits; `glob {pattern}` = `globset` over the same walker; no external binaries. `web_fetch` via ureq, 20 s timeout, HTML tags stripped, capped. `read` supports `offset`/`limit` lines, prefixes line numbers.
- [ ] **Step 4: Run** `cargo test tools::` — Expected: PASS.
- [ ] **Step 5:** continue (no commit until v1.18.0.0).

### Task 2: Guard (strict)

**Files:** Create `src/tools/guard.rs`

**Interfaces:**
- Consumes: `ToolCall`, `Kind`, `ToolCtx` (Task 1); `ChatMode` (Task 4: `Plan | Ask | AutoEdit | Full`).
- Produces:
  - `pub enum Scope { Once, Task, Chat }`; `pub struct Grant { pub tool: String, pub key: String, pub scope: Scope }`
  - `pub fn grant_key(call: &ToolCall) -> String` (shell: trimmed command; edit/write: canonical path; server_restart: unit)
  - `pub enum Verdict { Run, Ask, AlwaysAsk(String), Refuse(String) }`
  - `pub fn check(call: &ToolCall, mode: ChatMode, ctx: &ToolCtx, grants: &[Grant], extra: &[String]) -> Verdict`
  - `pub fn split_commands(cmd: &str, fish: bool) -> Option<Vec<String>>` — None = can't parse cleanly.

Rules: Plan + non-read kind → `Refuse("plan mode: read-only")`. Read kinds → `Run`. AlwaysAsk beats everything incl. grants. Ask mode → `Ask` unless a matching grant. AutoEdit → edit kinds `Run` (unless always-ask), exec/server `Ask`. Full → `Run` unless always-ask.

Always-ask triggers (reason string names the trigger): words `sudo su doas dd mkfs wipefs shred`, `rm` with `-r`/`-R`/`-rf`/`--recursive`, `git push` with `-f`/`--force*`, `git reset --hard`, `git clean`, `chmod -R`, `chown -R`, `yay -S*`, `pacman -S*|-R*|-U`, `paru -S*`, `find … -delete|-exec rm`, `xargs` followed by rm/dd/chmod/chown, `bash|sh|zsh|fish -c`, `eval`, `$(`, backticks, `>`/`>>` onto an existing file outside `ctx.cwd`, any path outside `$HOME` for write/edit/shell, any path under `~/.ssh ~/.gnupg ~/.local/share/keyrings ~/.password-store` or named `*token* *secret* *.pem id_*`, running a path in `ctx.ai_written`, `split_commands → None`, plus every `extra` substring. `server_restart` of a unit other than the chat's → AlwaysAsk (App passes chat unit via `ctx`; add `pub chat_unit: Option<String>` to `ToolCtx`).

- [ ] **Step 1: Write failing tests**: table test `always_ask_cases` with at least: `sudo pacman -Syu`, `rm -rf build`, `ls && rm -r x`, `git push -f origin main`, `git push --force-with-lease`, `bash -c "ls"`, `zsh -c ls`, `echo $(cat x)`, `find . -name '*.o' -delete`, `echo hi > /etc/hosts`, `cat ~/.ssh/id_ed25519`, `yay -S foo`, unbalanced quote `echo "hi` → all AlwaysAsk. `fish_and_or`: `ls; and rm -r x` with fish=true → AlwaysAsk. `plain_cases`: `ls -la`, `cargo test`, `git status`, `echo hi > out.txt` (in cwd) → not AlwaysAsk.
  `modes`: shell `ls` → Plan Refuse, Ask Ask, AutoEdit Ask, Full Run; edit in cwd → Plan Refuse, Ask Ask, AutoEdit Run, Full Run.
  `grant_matches`: Chat grant for `cargo test` → Ask-mode `cargo test` Run, `cargo build` Ask; Chat grant never lifts `sudo ls`.
  `script_written_by_ai` (**RF 5**): path in `ai_written`, call `./fix.sh` and `zsh fix.sh` in Full → AlwaysAsk.
- [ ] **Step 2: Run** `cargo test guard::` — Expected: FAIL.
- [ ] **Step 3: Implement.** `split_commands`: char scanner tracking single/double quotes and backslash; split on `; && || | \n` (and fish `; and`/`; or` words); return None on unclosed quote or heredoc `<<`.
- [ ] **Step 4: Run** `cargo test guard::` — Expected: PASS.
- [ ] **Step 5:** continue.

### Task 3: Stream tool calls + text fallback parser

**Files:** Create `src/tools/parse.rs`; Modify `src/stream.rs`

**Interfaces:**
- Produces:
  - `Ev::ToolCalls(Vec<ToolCall>)` sent once before `Ev::Done` when the answer had calls.
  - `pub struct ToolAcc` with `fn push_delta(&mut self, v: &Value)` and `fn finish(self) -> Result<Vec<ToolCall>, String>` (merges `delta.tool_calls[i]` by `index`, concatenates `function.arguments` pieces).
  - `pub fn repair_json(s: &str) -> Option<Value>` — trailing commas, single → double quotes outside strings, close unclosed `{[` and strings.
  - `pub fn from_text(text: &str) -> Vec<ToolCall>` — `<tool_call>{…}</tool_call>` and ```` ```json {"name":…,"arguments":…} ``` ````; ids `text-0`, `text-1`.
  - `Ev::BadCall(String)` when `finish` fails (error text for the model).

- [ ] **Step 1: Write failing tests**: `acc_merges_split_args` (**RF 2**): deltas `{"index":0,"id":"a","function":{"name":"shell","arguments":"{\"cmd\":"}}`, `{"index":0,"function":{"arguments":"\"ls\"}"}}`, `{"index":1,"id":"b","function":{"name":"read","arguments":"{\"path\":\"x\"}"}}` → 2 calls, `args["cmd"] == "ls"`, order a, b. `repair_cases`: `{'a': 1,}` → `{"a":1}`; `{"a": [1, 2` → `{"a":[1,2]}`; `garbage` → None. `from_text_tag` and `from_text_fence` → 1 call each; plain prose with `{}` → 0.
- [ ] **Step 2: Run** `cargo test parse::` — FAIL.
- [ ] **Step 3: Implement**; change `stream::spawn(url, body)` signature unchanged; it always runs `ToolAcc` over deltas.
- [ ] **Step 4: Run** `cargo test` — PASS (existing stream tests too).

### Task 4: Modes per profile + config/model fields

**Files:** Modify `src/app.rs:295-320` (`ChatMode`), `src/app.rs:~990` (`/plan` `/build`), `COMMANDS` list, `src/profile.rs` (`Settings.mode: String`), `src/config.rs` (`shell: String` default `""`, `always_ask: Vec<String>` default empty, both `#[serde(default)]`), `src/model.rs` (`tools: bool` on `Model` + `Entry`, default true).

**Interfaces:**
- Produces: `ChatMode { Plan, Ask, AutoEdit, Full }`, `next()` cycles in that order, `name()` = `plan|ask|auto|full`, `ChatMode::parse(&str) -> Option<ChatMode>`; `App::set_mode(m)` saves `profile.toml` (`full` saved as `auto`); `/mode <plan|ask|auto|full>` (picker popup like other arg commands); `/cd <dir>` sets `tool_ctx.cwd`.
- [ ] **Step 1: Failing tests**: update tests at `app.rs:~2570` for the 4-step cycle; `mode_saved_per_profile`: set Ask → reload profile → Ask; set Full → reload → AutoEdit; fresh profile → Plan. `models_toml_tools_default_true` and `tools = false` parses.
- [ ] **Step 2–4:** run `cargo test` FAIL → implement → PASS. PLAN_NOTE still added in Plan.

### Task 5: Agent loop in App

**Files:** Create `src/convo.rs` (the loop: `pub struct Convo { pub msgs: Vec<Msg>, pub grants_task: Vec<Grant>, pub bad_calls: u8, pub queue: VecDeque<ToolCall> }` + step functions); Modify `src/app.rs` (`Msg`, `Role`, `send`, `drain_stream`, `finish_answer`, `stop_stream` call into `Convo`; App holds `convo: Convo`)

**Interfaces:**
- Consumes: Tasks 1–4.
- Produces:
  - `Role::Tool`; `Msg` gains `pub call: Option<ToolCall>` (assistant msg that made calls keeps them as `calls: Vec<ToolCall>`), `pub tool_id: Option<String>`, `pub tool_ok: bool`.
  - `pub struct Approval { pub call: ToolCall, pub reason: Option<String>, pub always: bool }`; `App.approval: Option<Approval>`; `App.grants: Vec<Grant>`; `App.tool_ctx: ToolCtx`; `App.bad_calls: u8`.
  - `pub fn answer_approval(&mut self, choice: Choice)` with `pub enum Choice { Once, Task, Chat, Tell(String), Deny }`.
  - Request body adds `"tools": schemas(..)` when `model.tools`; history sends assistant `tool_calls` + `{"role":"tool","tool_call_id":…,"content":…}` messages.
- Loop: `Ev::ToolCalls` → queue calls; on `Done` with a queue → for each in order: `guard::check` → Run: spawn worker thread for `exec::run`, show running line; Ask/AlwaysAsk: set `approval`, wait; Refuse: tool result = reason. When queue empty → re-send (same as `send` without a new user msg). `Ev::BadCall(e)` or `from_text` finding nothing parseable after a `<tool_call>` tag → tool-role message with the error + "valid tools: …", `bad_calls += 1`; at 3 → system msg `tool calls kept failing, stopped` and end loop. Successful call resets `bad_calls`. Task grants cleared when an answer arrives with no calls. Text fallback: if no native calls, run `from_text` on the answer text.
- [ ] **Step 1: Failing tests** (fake channel like `app.rs:~2528`): `loop_runs_read_and_resends` (Full mode, `read` call → tool msg exists, a second request was started); `ask_mode_waits_for_approval` (shell call → `approval.is_some()`, nothing ran); `deny_tells_model` (`Choice::Tell("use cargo check")` → tool msg contains it); `task_grant_cleared_after_final_answer`; `three_bad_calls_stop`; `esc_esc_cancels_running_tool` (**RF 1**, sets cancel flag, loop ends); `parallel_calls_ids_match` (**RF 2**).
- [ ] **Step 2–4:** FAIL → implement → `cargo test` PASS.

### Task 6: Chat tool lines

**Files:** Modify `src/ui.rs` (chat view)
- Assistant tool call line: `⚙ <tool>  <short arg>` (theme accent color, one line, cut with `fit_line`); result under it collapsed to 3 lines, dim; red `✗` prefix when `!tool_ok`. Ctrl-O expands (same toggle as thinking). Info line shows mode name in place of `plan`/`build` and cwd (dropped first by `fit_info` on narrow screens).
- [ ] **Step 1:** add render test (TestBackend) `tool_line_collapsed`: buffer contains `⚙ shell  ls`, at most 3 result lines.
- [ ] **Step 2–4:** FAIL → implement → PASS. Screen-dump diff vs v1.17 on a chat with no tools: identical except the mode word.

### Task 7: Approval popup

**Files:** Modify `src/ui.rs` (`draw_approval`), `src/main.rs` (keys before chat keys, like the forget popup at `main.rs:356`)
- Popup over faded backdrop (existing picker style). Shows tool, full command (wrapped) or unified diff for edit/write (red `-`/green `+`, max height 60 % then scroll ↑↓), `reason` line in orange when `always`. Options exactly as Global Constraints; keys `1` `2` `3` `4`, ↑↓ + ⏎, esc. `4` opens a one-line input in the popup; ⏎ sends `Choice::Tell(text)`.
- [ ] **Step 1:** test `popup_always_shows_two_options`: Approval{always:true} → buffer has `allow this one` and `tell it what to do`, not `for this chat`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Haiku review → fixes → ask user → commit v1.18.0.0**: `scripts/bump.sh 1.18.0.0`, commit `v1.18.0.0: tools, agent loop, permission modes` with Potential issues, push.

### Task 8: Secret masking

**Files:** Create `src/tools/secrets.rs`; Modify `src/ui.rs` (mask on render), `src/tools/exec.rs` (`web_fetch` check)
- `pub fn mask(s: &str) -> (String, Vec<String>)` — patterns: `gh[pousr]_[A-Za-z0-9]{20,}`, `github_pat_\w{20,}`, `sk-[A-Za-z0-9_-]{20,}`, `xox[abp]-\S+`, `AKIA[0-9A-Z]{16}`, `(password|passwd|token|secret|api_key)\s*[=:]\s*\S+`, `-----BEGIN [A-Z ]*PRIVATE KEY-----` … `END`. Replace with `•••masked•••`. Use the `regex` crate (compiled once in a `OnceLock`).
- `App.secrets_seen: Vec<String>` filled from tool outputs; `web_fetch` with a URL containing any seen secret → `ok=false`, `refused: URL contains a secret from this chat`.
- [ ] Tests: `mask_gh_token`, `mask_private_key_block`, `no_false_positive_on_prose("the password field")`, `web_fetch_refuses_secret_url`. FAIL → implement → PASS.

### Task 9: Diff + scroll polish in popup
- `pub fn diff_lines(old: &str, new: &str) -> Vec<(char, String)>` in `src/tools/mod.rs` using `similar::TextDiff::from_lines` unified, 3 lines context, cap 400 lines.
- [ ] Test `diff_basic`: one changed line → `-old`, `+new` with context. FAIL → implement → PASS.
- [ ] **Haiku review → fixes → ask user → commit v1.19.0.0** `approval diff view, secret masking`.

### Task 10: Server tools incl. self-restart

**Files:** Modify `src/app.rs` (server tool handling), `src/tools/mod.rs` (schemas)
- `server_status` → list models: name, unit, active (`stats::unit_active`), port, RAM/VRAM (`stats::unit_usage`). `server_logs {unit, lines≤200}` → `journalctl --user -u <unit> -n N --no-pager`, capped. `server_restart {unit}`: unit must belong to a model in `models.toml` else Refuse. Own unit (**RF 3**): drop stream, `stats::unit_ctl("restart", unit)`, start `loader::spawn(port, need)`, set `App.resume_after_load = true`; when loader reports ready → tool result `restarted, back up` → re-send; loader failed → tool msg `restart failed: <err>`, loop ends with system msg. Other unit → AlwaysAsk via guard, and existing memory popup (`plan_stops`) before starting.
- [ ] Tests: `restart_own_unit_waits_then_resumes` (fake loader channel ready → second request started); `restart_loader_fail_stops` (**RF 3**); `restart_unknown_unit_refused`.

### Task 11: Tool instructions in system note
- Add `TOOLS_NOTE` (joined into the single system message when tools on): shell name from `resolve_shell`, cwd, "use non-interactive flags", "never print secrets", "use read before write", "call server_logs before restarting". Fish shell adds "fish syntax: use `; and` / `set VAR value`".
- [ ] Test: `one_system_message_with_tools` → request `messages` has exactly 1 system role, contains `zsh` when `SHELL=/usr/bin/zsh`.

### Task 12: End-to-end in tmux

**Files:** Create `src/tools/fake.rs` (Rust SSE fake server; `pub fn serve(script: PathBuf) -> u16` binds 127.0.0.1:0; reused by unit tests) + hidden debug-only subcommand `lairz fake-server <script>` in `src/main.rs` (`#[cfg(debug_assertions)]`); script = JSON list of answers: native tool call, split-delta call, two parallel calls, broken JSON ×3, `<tool_call>` text call, final text).
- [ ] Run LairZ with scratch `HOME`/`XDG_*`, models.toml pointing at the fake port, in `tmux -L ztest` (`default-shell /usr/bin/zsh`). Check per scenario with `capture-pane -e`: mode cycle `plan→ask→auto→full`, popup options order, esc esc during `sleep`, bad calls stop at 3, screen-dump diff vs v1.17 with tools off is identical except the mode word.
- [ ] Real-model run ONLY if the user says yes at that moment (Qwen4 is in use); otherwise skip and say so.
- [ ] **Haiku review → fixes → ask user → commit v1.20.0.0** `server tools, broken-call repair, tool note`; update `MAP.md` (new `src/tools/` rows + "where to change": new tool → `tools/mod.rs` schema + `exec.rs`, permission rule → `guard.rs`), README feature list.

### Task 13: Helpers as tmux panes + `agent` tool + `/multiagent`

**Files:** Create `src/agents.rs` (queue, tmux control, handoff files), Modify `src/main.rs` (`agent` subcommand, `mod agents;`), `src/app.rs` (`COMMANDS`, panel state), `src/tools/mod.rs` (`agent` schema), `src/convo.rs` (headless-safe: helper runs the same `Convo`).

**Interfaces:**
- `lairz agent --dir <D> --model <name> --mode <plan|ask|auto|full>`: opens LairZ straight into a chat on that model, reads `<D>/task.md` as the first user message, `<D>/grants.json` (chat grants from main), no `agent` tool (depth 1); on final answer writes `<D>/report.md` (cap 4 KB) + `<D>/status` (`done` / `failed: <why>`) and exits after 2 s. esc esc in the pane → `failed: stopped by user`.
- `pub struct Helper { pub name: String, pub task: String, pub dir: PathBuf, pub state: HelperState }`; `pub enum HelperState { Queued, Running, Done(String), Failed(String) }`
- `pub enum Where { Window, Session, InProcess }`; `pub fn place() -> Where` — `$TMUX` set → Window (`tmux new-window -d -n agents` once per chat, then `split-window -t agents`); tmux on PATH → Session (`tmux new-session -d -s lairz-agents`); else InProcess (run `Convo` in a thread, old panel-only behavior).
- `pub fn start(h: &Helper, w: Where, exe: &Path, model: &str, mode: ChatMode) -> Result<(), String>`; `pub fn poll(h: &mut Helper)` reads `status`; `pub fn kill(h: &Helper)` = `tmux kill-pane -t <pane id>` (pane id saved from `-P -F '#{pane_id}'`).
- Dir = `$XDG_RUNTIME_DIR/lairz/agents/<chat-id>/<n>-<slug>/` (fallback `~/.local/share/lairz/agents/...`), removed when the chat closes.
- `pub fn plan_parts(text: &str) -> Result<Vec<(String, String)>, String>` (2–5 `{name, task}`, uses `parse::repair_json`); `pub const MULTI_NOTE: &str`.
- Flow: `agent` tool call → one helper; `/multiagent <task>` → planner request → `plan_parts` → helpers queued, started ONE AFTER ANOTHER (next starts when previous status is set) → reports joined as one user-role note `reports:` → main writes combined answer. Main chat shows `watch: tmux attach -t lairz-agents` when Where::Session.

- [ ] **Step 1: Failing tests** (tmux calls behind a `trait Mux` with a fake in tests): `place_window_when_tmux_env`, `place_session_without_tmux_env`, `place_inprocess_without_tmux_bin`; `helpers_run_one_after_another` (fake Mux: 2nd `start` only after 1st status `done`); `report_becomes_tool_result` (status done + report → convo tool msg `report from <name>:`); `helper_request_has_no_agent_tool`; `plan_parts_rejects_1_or_6`; `escesc_kills_pane_and_clears_queue`; `missing_status_after_pane_gone_is_failed` (pane gone, no status → Failed("helper exited without report")).
- [ ] **Step 2–4:** `cargo test agents::` FAIL → implement → PASS.

### Task 14: Agents panel in main chat

**Files:** Modify `src/ui.rs` (`draw_agents_panel`), `src/main.rs` (keys: `Ctrl-A` focus panel, ↑↓, ⏎ = `tmux select-pane` to that helper, or open transcript when InProcess; esc back)
- Panel only when helpers non-empty: `◇ name  queued|running…|✓ done|✗ failed`, theme accent, max 5 lines.
- [ ] Test `panel_lines`: Queued/Running/Done → buffer has `queued`, `running`, `✓ done`. FAIL → implement → PASS. Screen-dump: no helpers → chat identical to v1.20.

### Task 15: E2E multiagent in tmux
- [ ] With `lairz fake-server`: planner answer with 3 parts, each helper does one `shell` call then answers. In `tmux -L ztest`: window `agents` appears, panes run one after another, ask-mode popup shows in the helper pane, esc esc in main kills the pane and the queue, final answer has 3 reports. Outside tmux run: session `lairz-agents` created.
- [ ] Haiku review → fixes → ask user → **commit v1.21.0.0** `helpers in tmux + /multiagent`; MAP.md rows for `src/convo.rs`, `src/agents.rs`, `src/tools/`; README features.
