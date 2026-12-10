# MAP — LairZ
Updated: 2026-12-11 (v1.25.0.0: clean tool rows for MCP and todo)

## What it is
Rust + ratatui TUI to chat with local llama.cpp models, start/stop their systemd user servers, and show GPU/usage stats. Binary `lairz` (was Zoko57).

## Run / build / test
- run: `cargo run --release` (installed: `lairz`, `z0k0`)
- build + install: `./install.sh` (or `lairz update`) → `~/.local/bin/lairz`
- test: `cargo test` (unit tests live inside each `src/*.rs`)
- version bump: `scripts/bump.sh MAJOR.FEATURE.CHANGE.FIX` (updates `VERSION`, `Cargo.toml`, `README.md`)
- CI: `.github/workflows/ci.yml` (5 distros + nix, smoke test `lairz --version`; macOS arm64 + Intel build/test/install)

## Layout
- `src/main.rs` — entry, CLI (`update|setup|version`), event loop `run`, key handling `handle_key` / `handle_chat_key`, `run_backend`; `lairz update` → `build_release` (`--locked`, one retry without it)
- `src/app.rs` — `App` state, `Screen` enum, slash `Command` list (~l.437), `send()` builds the chat request + system notes (~l.694), `PLAN_NOTE`, memory popup `plan_stops`; memory mode gate (`memory` off|ask|auto, REMEMBER?/FORGET? popups); toast queue `App.toast_queue` (`queue_toast` / `expire_toast`, one toast at a time)
- `src/tool_view.rs` — chat look of a tool call (pure, display only): `display_name` (`mcp__srv__tool` → `srv · tool`), `arg` (head-line argument), `collapsed` / `expanded` result rows (JSON → one summary row, MCP content list unwrapped, `todo` checklist); `field_lines` (popup text: path, `replace:`/`with:`, `content:`), `popup_text` (capped + masked, built once in `Approval::new`, convo.rs), `expanded_text` / `pretty` (Ctrl-O JSON)
- `src/markdown.rs` — Markdown → styled lines for assistant answers (headings, lists, quotes, code fences, tables, inline bold/italic/code/strike/links); `Palette` from `md_palette` in ui.rs
- `src/ui.rs` — all drawing (`draw`, menu, settings, stats, usage calendar, chat view; tool rows `tool_lines` + `result_row`, the head/result come from `tool_view`); chat line cache `ChatCache` (keyed by `message_key`; `draw_chat_with(cached=false)` is the uncached reference path, used by the cell-for-cell tests)
- `src/setup.rs` — setup wizard (FirstRun/New modes), profile manager, alias install
- `src/stream.rs` — background SSE worker, `Ev` events (tokens, reasoning, usage, speed); `spawn` (600 s) → `spawn_with_timeout(url, body, read_timeout)`; EOF without `[DONE]` is an error
- `src/chat.rs` — older plain-terminal HTTP chat loop + themed header
- `src/convo.rs` — agent loop state: message queue, grants (1/2/3 scopes), bad-call counter, step budget (`steps`, `wrap_up`, `WRAP_UP`; `tool_choice: "none"` in `build_request`), pending approval, running tool, loop check (`call_key`, `loop_period` / `is_loop`, `LoopAsk`, `LOOP_OPTIONS`); `ask_user` question (`UserAsk`, `answer_user`; keys `handle_user_ask_key` in main.rs, look `draw_user_ask` in ui.rs); `skill` and `ask_user` are answered in `dispatch`, before the permission check; the popups' shared pieces are `draw_choice_popup` (ui.rs) and `note_key` (main.rs), used by the approval, LOOP? and ask_user popups
- `src/tools/mod.rs` — tool registry: names, JSON schemas, dispatch to runners; `diff_lines` (unified diff for the approval popup)
- `src/tools/exec.rs` — `shell` (uses config `shell`), `read`, `write`, `edit`, `todo`
- `src/tools/search.rs` — `ls`, `glob`, `grep`
- `src/tools/web.rs` — `web_fetch`
- `src/tools/guard.rs` — permission check per mode + always-ask list (`always_ask` in config); `read_only_shell` (look-only commands like ls/cat/git status run in ask + auto); `check_mcp` + `mcp_grant_key` for MCP tools (read / write / always_ask classes, free_write path rule)
- `src/mcp/mod.rs` — `mcp.toml` parsing (`ServerCfg`, `load`), tool names `mcp__<server>__<tool>`, `classify` / `Rule`, path rule (`free_write`, `path_args`), `Manager` (per-server Starting|Ready|Error|Disabled; `start_all`, `restart`, `rows` for `/mcp`, `brain_note` for the system message, `shutdown`; process groups killed on exit)
- `src/mcp/client.rs` — one stdio MCP server process: JSON-RPC lines, initialize + tools/list (paged), `call` with timeout and cancel; skips non-JSON lines; process group per server
- `src/mcp/fake.rs` — fake MCP server (test knobs in its header); `lairz fake-mcp <script>` debug subcommand
- `src/tools/secrets.rs` — secret masking for the chat view (`mask`, display only) + refusal of `web_fetch` URLs containing a seen secret
- `src/tools/parse.rs` — streamed tool-call parsing and repair of broken JSON arguments
- `src/tools/fake.rs` — fake llama-server (SSE) for tests + `lairz fake-server` debug subcommand; test knobs `close_early` (drop the connection mid-answer), `stall_ms` (silent server)
- `src/backend.rs` — builds the command to launch a model (llama.cpp / python / vllm)
- `src/model.rs` — `Model`, `Backend`, reads `models.toml`
- `src/profile.rs` — profiles (max 3): `profiles/<slug>/{profile.toml,models.toml}`; `read()` returns parse errors, `ensure()` never overwrites an existing profile.toml
- `src/config.rs` — global `config.toml` (parse error → `load_err` set, defaults for this run, `save()` refuses)
- `src/sampler.rs` — stats screen background sampler (1 s; CPU/GPU/RAM, per-server RAM/VRAM/CPU, live t/s from `/slots`)
- `src/loader.rs` — watches a starting server (RSS+VRAM vs file size, `/health`), chat loading bar + held message
- `src/sysinfo.rs` — PC spec sheet sent to models (`pc_info` setting), cached `spec_note()`
- `src/server.rs` — per-model ctx/threads → systemd drop-in `~/.config/systemd/user/<unit>.d/lairz.conf` (macOS: `sync` calls `launchd.rs`)
- `src/launchd.rs` — macOS server control: launchd agents `~/Library/LaunchAgents/<label>.plist`, `launchctl` start/stop, ctx/threads rewritten into `ProgramArguments` (original saved in `~/.local/share/lairz/launchd/`)
- `src/macos.rs` — macOS probes + parsers (Mach CPU ticks, `vm_stat`, `sysctl`, `ps`, `system_profiler`, `ioreg`, `sw_vers`); `run()` = command with timeout
- `src/paths.rs` — config/data dirs, old zoko57 migration (temp dir + rename), test root, `write_atomic` (temp + rename, follows symlinks) used by every save
- `src/memory.rs` — global + per-profile `memory.md`, `<remember>`/`<forget>` tags; `accept` + `add` split, `would_save` checks without writing. The mode itself is `Settings.memory` (`profile.rs`, default `off`; `config.rs` for the global default)
- `src/signals.rs` — SIGHUP/SIGTERM/SIGINT handlers: set a flag only; the loop in `run` treats it as `q` (clean exit, MCP groups killed)
- `src/skills.rs` — `SKILL.md` skills from `~/.config/lairz/skills`: `entries` (broken links too), `auto` (the `skills_auto` config list), `load` (the `skill` tool's result; its schema is `tools::skill_schema`), `remove` (link unlinked, folder to `~/.local/share/lairz/skills-trash`), git `add` / `update` (`skill-repos/`, https/ssh only). Page: `SkillsPage` + `skills_*` methods in app.rs, `draw_skills` in ui.rs, `handle_skills_key` in main.rs
- `src/stats.rs` — GPU (nvidia-smi), RAM/VRAM, per-unit memory, running servers
- `src/usage.rs` — token history `~/.local/share/lairz/usage/YYYY-MM.jsonl`
- `src/theme.rs` — 13 gradient themes (`blood` = original exact colors)
- `src/font.rs` — block font for logo words
- `src/art.rs`, `src/art.txt`, `src/art_compact.txt`, `src/logo.txt` — art library + import
- `src/clipboard.rs` — OSC52 + wl-copy/xclip
- `src/update.rs` — background update check vs origin `VERSION`
- `examples/` — sample `models.toml` + systemd units + macOS launchd plist for new users
- `scripts/` — `bump.sh`, Inkling python chat helpers
- `flake.nix` — Nix build

## Where to change things
- new slash command → `Command` list in `src/app.rs`, handler in `src/main.rs` `handle_chat_key`
- new tool → schema in `src/tools/mod.rs`, runner in `exec.rs` / `search.rs` / `web.rs`
- permission rule (what asks in which mode) → `src/tools/guard.rs`
- agent loop behaviour (queueing, retries, bad calls, when a turn ends) → `src/convo.rs`
- approval popup (look) → `src/ui.rs`; its keys (1-4, esc) → `src/main.rs`
- what is sent to the model (system notes, memory, skill, image) → `App::send` / `build_request` in `src/app.rs` (`AGENT_NOTE` when tools are on; `trim_old_results` shrinks old tool results to fit `ctx_size`)
- how answers look (Markdown) → `src/markdown.rs`
- keys on menu/settings/stats → `handle_key` in `src/main.rs`
- a screen's look → `src/ui.rs` (detail panel beside the list on wide windows, under it on tall narrow ones: `panel_layout` + `draw_side` / `draw_below`; menus: `draw_menu` / `menu_detail`, `draw_settings` + `setting_help`; profiles: `profile_detail` in `src/setup.rs`; long lines: `fit_line`, keys: `keys_lines`)
- new setting → `src/config.rs` (or `Settings` in `src/profile.rs`) + `setting_rows` in `src/ui.rs` + `settings_adjust` in `src/app.rs` (same order)
- reasoning/effort request fields → `add_reasoning` in `src/app.rs`
- new model backend → `src/model.rs` `Backend` + `src/backend.rs`
- colors → `src/theme.rs`

## Gotchas
- OS split: Linux code is `#[cfg(not(target_os = "macos"))]`, the macOS twin of each function sits next to it with `#[cfg(target_os = "macos")]` (stats.rs, sampler.rs, loader.rs, sysinfo.rs, paths.rs, server.rs). Parsers in macos.rs/launchd.rs build everywhere, so Linux `cargo test` covers them.
- macOS keeps `~/.config/lairz` + `~/.local/share/lairz` (not ~/Library). Unified memory: VRAM = 0 per process, `vram_free()` = 0.
- Source folder is still `~/tools/zoko57`; repo is `helyx7/lairz` (private), push via `git@github-helyx7:...`.
- Qwen template errors (500) on 2+ system messages: always send ONE joined system message.
- Tests: use a scratch `XDG_CONFIG_HOME` + `XDG_DATA_HOME`, or real memory/usage gets test data.
- tmux tests: `tmux -L ztest`; sleep 1 after `kill-server`. Unset `VISUAL` for editor tests.
- Opening a chat can start the model's systemd unit.
- Don't change the existing look or AI/model logic without asking.
- Each version: one commit with a "Potential issues" section, then push.
- Servers started together race for VRAM (`--fit`): start them one by one (ai-run does).
- Broken config/profile files are never overwritten: keep that rule when touching load/save.
- macOS has not run on a real Mac yet; CI `macos` job is the only real test.

## History & next
- Session history + decisions: kept in the owner's notes, outside the repo.
- Open work: `gh issue list -R helyx7/lairz` (label `next-session`).
