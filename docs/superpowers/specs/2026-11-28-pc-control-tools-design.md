# LairZ PC control: tools + permission modes — design

Date: 2026-11-28 · Status: approved 2026-11-28 · Revised 2026-12-09 (see "Revision 2026-12-09" at the end; it wins where it differs)

## Intent / why
The user wants the local AI inside LairZ to work like Claude Code: run commands,
read/write/edit files, change configs, write code, and fix its own model servers
when they misbehave. Permission modes (like Claude Code / Codex / OpenCode) decide
how much it may do without asking. Everything is built inside LairZ in Rust — no
external harness (OpenCode, Codex, MCP) underneath.

## Goals
- Agent loop in chat: model calls tools, LairZ runs them, results go back, repeat
  until the model answers without tool calls.
- Tool set at least equal to Claude Code's core: `shell`, `read`, `write`, `edit`,
  `glob`, `grep`, `ls`, `web_fetch`, `todo`.
- LairZ-specific server tools: `server_status`, `server_restart`, `server_logs`
  (journalctl of the model's systemd user unit). `server_restart` MAY restart the
  model the chat is running on (user's choice): the loop pauses, the loading bar
  (`loader.rs`) waits for `/health`, then the loop resumes with the tool result
  "restarted, back up". Restarting/starting another model's unit always asks
  (RAM/VRAM risk) and shows the existing memory popup. The model may also edit start
  scripts / `models.toml` through normal `edit`, under the same permission rules.
- Permission modes, cycled with Shift+Tab (replaces today's Build/Plan pair):
  New chats start in **plan**; the chosen mode is remembered per profile
  (`profile.toml`, `mode = "..."`) — builder call: `full` is not remembered (falls
  back to `auto-edit`) so a new chat never starts with no prompts. `/plan` and
  `/build` become `/mode plan|ask|auto|full`.
  1. **plan** — read-only tools only (`read`, `glob`, `grep`, `ls`, `web_fetch`,
     `server_status`, `server_logs`); keeps today's PLAN_NOTE.
  2. **ask** — every non-read-only tool call opens an approval popup.
  3. **auto-edit** — file `write`/`edit` run without asking; `shell`,
     `server_restart` still ask.
  4. **full** — nothing asks, except the always-ask list below.
- Approval popup shows the full command or a diff, then (user's choice):
  1. allow this one (once)
  2. allow for this task (until the model's final answer of this turn)
  3. allow for this chat (rest of the chat session)
  4. no, tell it what to do instead (deny + type a note sent to the model)
  esc = plain deny (model told "denied by user"). "Allow" matches the same tool +
  same command/path. Always-ask items only offer 1 and 4.
- Always-ask list (even in full): `sudo`, `su`, `rm -r`/`rm -rf`, `dd`, `mkfs`,
  `wipefs`, `git push --force`/`-f`, `git reset --hard`, `chmod -R`, `chown -R`,
  writing outside `$HOME`, and anything touching `~/.ssh`, `~/.gnupg`, keyrings,
  password/token files. Hard-coded list in `src/tools/guard.rs` + optional
  user additions in `config.toml` (`always_ask = [...]`).
- Guard is STRICT (user's choice): shell commands are split into simple commands
  (`;`, `&&`, `||`, `|`, newlines); anything it cannot parse cleanly, or that uses
  `bash -c`/`sh -c`/`zsh -c`/`fish -c`, `eval`, `$(...)`/backticks, `xargs` with a risky command,
  `find -delete`/`-exec rm`, `git clean`, redirect `>` over an existing file
  outside the cwd, or runs a script written/edited by the AI in this chat →
  always-ask. "Outside `$HOME`" applies to shell paths too.
- Broken-call safety net ("tools solution" for weak models like the 4B):
  - Parse native `tool_calls` from the stream (OpenAI deltas, arguments arrive in
    pieces).
  - Fallback: if no native call but the text contains a call written as text
    (`<tool_call>{json}</tool_call>`, a ```json block with name/arguments),
    parse that.
  - Repair JSON (trailing commas, single quotes, unclosed braces) before giving up.
  - Unknown tool / bad args → send the model a short exact error + schema and
    let it retry; after 3 failed retries in a row stop the loop and show it.
- Per-model `tools = true|false` in `models.toml` (default true). Off = plain chat
  as today.
- Chat view shows each tool call as a compact line (`⚙ shell  ls ~/.config`) with
  result collapsed (first lines, Ctrl-O expands, same as thinking).

## Non-goals
- No MCP client, no hooks system (maybe later).
- No sandbox/container. Safety = modes + always-ask list.
- No change to model servers' launch flags, themes, menus, art, or the existing
  look outside the new chat elements.

## Anti-goals (failure even if it works)
- The AI does something destructive without the user seeing it first
  (force-push incident of 2026-11-25 must not be possible silently).
- Tokens/passwords/keys printed into chat or sent anywhere.
- Real memory/usage files polluted by tests.
- Chat UI becomes noisy or slow; streaming stops being responsive.

## Constraints
- Rust + ratatui, existing structure (MAP.md). New code in `src/tools/`
  (`mod.rs` registry + schemas, `exec.rs` runners, `guard.rs` permission check,
  `parse.rs` tool-call parsing/repair).
- llama-server already runs with `--jinja` on all 3 models → native tool calls
  available. Qwen template: still ONE system message (tool instructions joined in).
- `shell` (user's choice: not bash-only): runs in the user's own shell —
  `shell` in `config.toml` if set, else `$SHELL`, else `bash`, else `sh` — as
  `<shell> -c` (zsh/bash/sh/fish all accept `-c`), so it works on every distro.
  On this PC that is zsh. The tool description tells the model which shell it
  is (fish syntax differs). Guard splitting also handles fish `; and`/`; or`.
  Also: cwd = directory LairZ was started in (shown in info
  line, `/cd` to change), stdin `/dev/null`, timeout 120 s default (model may ask
  up to 600 s), output capped (~30 KB; head+tail kept). Interactive programs
  (nvim, `yay` prompts) won't work — tool description tells the model to use
  non-interactive flags (`--noconfirm` still always-ask via guard for package
  installs? see open items).
- `sudo`: never store a password. Approved sudo commands run with `sudo -n`; if
  that fails, the result tells the model + user to run it themselves.
- `edit` = exact string replace (old must occur once), like Claude Code;
  `write` on an existing file requires that it was `read` in this chat.
- Esc esc interrupts the loop at any point (kills running shell child).
- Versioning: 4-level, one commit per version with "Potential issues", push.
  Planned: v1.17 tools + loop + modes, v1.18 popup/diff UI + always-ask,
  v1.19 parser fallback/repair + server tools, v1.20 subagents + /multiagent.

## Approaches
- **A. Built-in Rust tools (picked).** Full control, keeps LairZ look, most work.
- B. Run OpenCode/Codex against the local servers — less work, but foreign UI and
  rules; OpenCode caused the 2026-11-25 force-push incident. Rejected.
- C. MCP client — flexible but heavy, small models choke on big tool lists. Maybe
  later on top of A.
User picked A and wants everything self-built.

## Work split (3 Claude terminals in tmux)
- T1: `src/tools/` registry, runners, agent loop in `app.rs`/`stream.rs`, modes.
- T2: approval popup, diff view, tool lines in chat (`ui.rs`), guard list.
- T3: tests (`tmux -L ztest` with `default-shell` = zsh, so tests run like the user's terminal, fake HOME/XDG dirs, fake SSE server that emits
  tool calls incl. broken ones) + review. Only T1 commits.

## Left to the builder
- Exact JSON schemas and tool description wording.
- Output truncation details, diff rendering style (keep to existing theme colors).
- How the fake SSE server is scripted.

## Subagents + /multiagent (v1.20, user picked option A: take turns on one model)
- `agent` tool `{name, task}`: a helper runs its own tool loop with a fresh
  message list (system note + task), same model, same mode and guard, then its
  final answer (capped 4 KB) is the tool result. Helpers run one at a time on
  the chat's server (no `-np` change).
- `/multiagent <task>`: the model first answers with a plan of 2–5 parts
  (JSON list `{name, task}`), then helpers run them in order, then the main model
  writes one combined answer from the reports.
- Agents panel in chat (above input, one line per helper: `◇ name  running /
  ✓ done / ✗ failed`); ⏎ on a helper opens its full transcript, esc back.
- Builder calls: helpers cannot spawn helpers (depth 1); approval popups from a
  helper show its name; "allow for this chat" grants are shared, "for this task"
  grants end with that helper; esc esc stops the current helper and the queue;
  each helper's tokens count in usage history.
- Later (not now): option B, parallel helpers via more server slots.

## Secrets (builder call)
- Local model may read secret-holding files (it runs on this PC), but known token
  patterns (gh*_/sk-/API keys, `password=`, private key blocks) are masked in the
  chat view, and `web_fetch` refuses URLs containing any masked value.

## Open items
- Package installs (`yay -S`, `pacman -S`): always-ask (builder call).

## Revision 2026-12-09 (user decisions + clean-up review)
User asked: "make it clean and the best possible, all in Rust the max you can",
"/multiagent with tmux", helpers "one after another", use a Haiku teammate to
check/review/fix, and ask before every push.

### All Rust (replaces tool shell-outs where a crate does it)
- `grep` / `glob` / `ls`: Rust crates `ignore` (ripgrep's walker, respects
  .gitignore), `globset`, `regex`. No `rg`/`grep` binaries needed.
- Kill on timeout/cancel: `libc::killpg` (libc moves from macOS-only to all
  targets) instead of running `kill`.
- Diff view: `similar` crate (no hand-written LCS).
- Secret masking: `regex` crate.
- `web_fetch`: ureq (already used) + small Rust HTML-to-text.
- Test fake SSE server: Rust (test helper module `src/tools/fake.rs`,
  `#[cfg(test)]`, plus a `lairz fake-server <script>` hidden subcommand only in
  debug builds for tmux end-to-end tests). No Python.
- `shell` tool still runs the user's shell (that is the point of the tool).

### Code shape
- Agent loop lives in `src/convo.rs` from day one: `Convo { msgs, grants_task,
  bad_calls, queue }` with the step logic (guard → run/ask → results → re-send).
  The main chat holds one `Convo`; helpers reuse it. `app.rs` (2.8k lines) only
  wires it.
- Tools in `src/tools/{mod,exec,search,web,guard,parse,secrets}.rs`.

### /multiagent and the `agent` tool with tmux (user's choice)
- Helpers run ONE AFTER ANOTHER on the chat's model (no `-np` change).
- Each helper is a real LairZ process: `lairz agent --task-file <f>
  --report <f> --model <name> --mode <m>`, shown in its own tmux pane so the
  user watches it and answers its approval popups in that pane.
- Inside tmux (`$TMUX` set): LairZ opens a window `agents` (once per chat) and
  starts each helper as a pane there, the next only after the previous exits.
  Outside tmux: LairZ creates a detached session `lairz-agents` and shows
  "watch: tmux attach -t lairz-agents" in the chat. No tmux installed →
  falls back to in-process helpers with the agents panel (old plan).
- Helper handoff via files in `$XDG_RUNTIME_DIR/lairz/agents/<chat-id>/`
  (task in, report + status out); main LairZ polls them (no sockets).
- Chat keeps the agents panel (`◇ name queued/running/✓ done/✗ failed`) in
  both cases.
- esc esc in main chat: kills the running helper pane and clears the queue.
- "allow for this chat" grants are passed to helpers at start (file); grants
  a helper makes stay in that helper.

### Teamwork (how it gets built)
- Claude builds; a Haiku subagent reviews each version (check → review list);
  Claude fixes, runs `cargo test` + tmux e2e, then ASKS the user before each
  commit+push. No push without a yes.
- Versions: v1.18.0.0 tools + loop + modes + popup, v1.19.0.0 diff + secrets,
  v1.20.0.0 server tools + broken-call repair, v1.21.0.0 helpers + tmux
  /multiagent.

### Context + models (machine setup, done 2026-12-09, not LairZ code)
- 4B, Qwen3.6 35B, Inkling set to ctx 262144; one model at a time via systemd
  `Conflicts=`; Qwen4 untouched (32768, running) until the user says.
- Tests never start/stop real model units; only fake servers on free ports.
  No real-model test run without the user's OK (Qwen4 is in use).
