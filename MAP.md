# MAP — LairZ
Updated: 2026-11-28 (v1.16)

## What it is
Rust + ratatui TUI to chat with local llama.cpp models, start/stop their systemd user servers, and show GPU/usage stats. Binary `lairz` (was Zoko57).

## Run / build / test
- run: `cargo run --release` (installed: `lairz`, `z0k0`)
- build + install: `./install.sh` (or `lairz update`) → `~/.local/bin/lairz`
- test: `cargo test` (unit tests live inside each `src/*.rs`)
- version bump: `scripts/bump.sh MAJOR.FEATURE.CHANGE.FIX` (updates `VERSION`, `Cargo.toml`, `README.md`)
- CI: `.github/workflows/ci.yml` (5 distros + nix, smoke test `lairz --version`)

## Layout
- `src/main.rs` — entry, CLI (`update|setup|version`), event loop `run`, key handling `handle_key` / `handle_chat_key`, `run_backend`
- `src/app.rs` — `App` state, `Screen` enum, slash `Command` list (~l.437), `send()` builds the chat request + system notes (~l.694), `PLAN_NOTE`, memory popup `plan_stops`
- `src/ui.rs` — all drawing (`draw`, menu, settings, stats, usage calendar, chat view)
- `src/setup.rs` — setup wizard (FirstRun/New modes), profile manager, alias install
- `src/stream.rs` — background SSE worker, `Ev` events (tokens, reasoning, usage, speed)
- `src/chat.rs` — older plain-terminal HTTP chat loop + themed header
- `src/backend.rs` — builds the command to launch a model (llama.cpp / python / vllm)
- `src/model.rs` — `Model`, `Backend`, reads `models.toml`
- `src/profile.rs` — profiles (max 3): `profiles/<slug>/{profile.toml,models.toml}`
- `src/config.rs` — global `config.toml`
- `src/sampler.rs` — stats screen background sampler (1 s; CPU/GPU/RAM, per-server RAM/VRAM/CPU, live t/s from `/slots`)
- `src/loader.rs` — watches a starting server (RSS+VRAM vs file size, `/health`), chat loading bar + held message
- `src/sysinfo.rs` — PC spec sheet sent to models (`pc_info` setting), cached `spec_note()`
- `src/server.rs` — per-model ctx/threads → systemd drop-in `~/.config/systemd/user/<unit>.d/lairz.conf`
- `src/paths.rs` — config/data dirs, old zoko57 migration, test root
- `src/memory.rs` — global + per-profile `memory.md`, `<remember>`/`<forget>` tags
- `src/skills.rs` — `SKILL.md` skills from `~/.config/lairz/skills`
- `src/stats.rs` — GPU (nvidia-smi), RAM/VRAM, per-unit memory, running servers
- `src/usage.rs` — token history `~/.local/share/lairz/usage/YYYY-MM.jsonl`
- `src/theme.rs` — 13 gradient themes (`blood` = original exact colors)
- `src/font.rs` — block font for logo words
- `src/art.rs`, `src/art.txt`, `src/art_compact.txt`, `src/logo.txt` — art library + import
- `src/clipboard.rs` — OSC52 + wl-copy/xclip
- `src/update.rs` — background update check vs origin `VERSION`
- `examples/` — sample `models.toml` + systemd units for new users
- `scripts/` — `bump.sh`, Inkling python chat helpers
- `flake.nix` — Nix build

## Where to change things
- new slash command → `Command` list in `src/app.rs`, handler in `src/main.rs` `handle_chat_key`
- what is sent to the model (system notes, memory, skill, image) → `App::send` in `src/app.rs`
- keys on menu/settings/stats → `handle_key` in `src/main.rs`
- a screen's look → `src/ui.rs` (detail panel beside the list on wide windows, under it on tall narrow ones: `panel_layout` + `draw_side` / `draw_below`; menus: `draw_menu` / `menu_detail`, `draw_settings` + `setting_help`; profiles: `profile_detail` in `src/setup.rs`; long lines: `fit_line`, keys: `keys_lines`)
- new setting → `src/config.rs` (or `Settings` in `src/profile.rs`) + `setting_rows` in `src/ui.rs` + `settings_adjust` in `src/app.rs` (same order)
- reasoning/effort request fields → `add_reasoning` in `src/app.rs`
- new model backend → `src/model.rs` `Backend` + `src/backend.rs`
- colors → `src/theme.rs`

## Gotchas
- Source folder is still `~/tools/zoko57`; repo is `helyx7/lairz` (private), push via `git@github-helyx7:...`.
- Qwen template errors (500) on 2+ system messages: always send ONE joined system message.
- Tests: use a scratch `XDG_CONFIG_HOME` + `XDG_DATA_HOME`, or real memory/usage gets test data.
- tmux tests: `tmux -L ztest`; sleep 1 after `kill-server`. Unset `VISUAL` for editor tests.
- Opening a chat can start the model's systemd unit.
- Don't change the existing look or AI/model logic without asking.
- Each version: one commit with a "Potential issues" section, then push.
- Servers started together race for VRAM (`--fit`): start them one by one (ai-run does).
