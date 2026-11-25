<h1 align="center">Zoko57</h1>

<pre align="center">
███████  ██████  ██  ██  ██████  ███████ ███████
    ██   ██    ██ ██ ██  ██    ██ ██          ██
   ██    ██    ██ ████   ██    ██ ███████    ██
  ██     ██    ██ ██ ██  ██    ██      ██   ██
███████  ██████  ██  ██  ██████  ███████   ██
▀▀▀▀▀▀▀  ▀▀▀▀▀▀  ▀▀  ▀▀  ▀▀▀▀▀▀  ▀▀▀▀▀▀▀   ▀▀
</pre>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/version-0.6.0.0-ee2c2c">
  <img alt="rust" src="https://img.shields.io/badge/rust-1.100-ee2c2c?logo=rust&logoColor=white">
  <img alt="tui" src="https://img.shields.io/badge/TUI-ratatui-8c1818">
  <img alt="platform" src="https://img.shields.io/badge/platform-Linux-111111?logo=linux&logoColor=white">
  <img alt="license" src="https://img.shields.io/badge/private-%E2%97%8F-111111">
</p>

Personal local-AI model manager. Fast Rust TUI (ratatui). 3D red logo, no background. Private.

Launch with `z0k0` (or `zoko`): a full-screen menu to chat with local models, tune settings, and watch live stats.

## Features

- **Menu** — live `●`/`○` per model (server up/down) with port + real on-disk size; `⏎` to chat. Arrow keys / `j`/`k`.
- **Server control** — `x` start/stop the selected model's server, `R` restart (systemd `--user` units). Status refreshes on a timer.
- **VRAM-safe chat** — if a model's server is running when you open its chat, Zoko57 stops it first (8 GB GPU can't hold the model twice), then restarts it on return.
- **Settings** — effort (low/medium/high), context, threads, temperature, reasoning, color, wheel scroll speed. `◂`/`▸` to change; saved to `~/.config/zoko57/config.toml`.
- **Stats** — live GPU + VRAM/util/temp (nvidia-smi), running llama.cpp servers, model presence + size.
- **Fast** — sizes read from fs metadata once at start (no `du`); only GPU/server probes run live.
- **Two backends**:
  - `llama.cpp` — Qwen3.6 35B-A3B, Qwen3.5 4B. Auto-fit to 8 GB VRAM.
  - `transformers` — Inkling-2-Mini (base). Custom `inkling2_loop` arch; see note below.

## Build & install

```sh
cd ~/tools/zoko57
cargo build --release
install -m 755 target/release/zoko ~/.local/bin/zoko
```

A `z0k0` shell function (in `~/.config/zsh/aliases.zsh`) ensures the llama.cpp servers are up, then launches the TUI.

## Chat

Selecting a llama.cpp model opens a **full-screen in-TUI chat** (no drop to a plain terminal). It streams from the model's running server over the OpenAI API. Slash commands:

| command | action |
|---------|--------|
| `/help`, `/command` | list commands |
| `/keys` | keys popup (also `F1` anywhere, `?` in the menu) |
| `/clear` | clear the conversation |
| `/effort <low\|medium\|high>` | set reasoning effort |
| `/model <n\|name>` | switch model |
| `/skills` | (stub) |
| `/exit`, `esc` | back to menu |

### Scrolling

The transcript follows new tokens automatically. Scroll up and it stays put while the model keeps writing; a `↓ N more lines · End to jump` hint appears on the input box.

| key | action |
|-----|--------|
| mouse wheel | scroll 3 lines |
| `PgUp` / `PgDn` | scroll a page |
| `Shift-↑` / `Shift-↓` | scroll a line |
| `Home` / `End` | top / back to bottom (follow) |

Input: `↑`/`↓` recall previous messages, `Ctrl-U` clears the line. Pasting multi-line text inserts it as one line (it never sends early).

Mouse capture is on, so hold `Shift` while dragging to select text in kitty and most terminals.

`Ctrl-C` quits. The launch screen shows the logo (`src/logo.txt`) with the model name under it.

## Customize models

Models are loaded from `~/.config/zoko57/models.toml` (written with the built-in defaults on first run). Add or edit entries — no recompile:

```toml
[[model]]
name    = "my-model"
label   = "My Model"
size    = "Q4_K_M"
backend = "llamacpp"        # or "transformers"
path    = "/home/you/models/my-model.gguf"
mmproj  = "/path/to/mmproj.gguf"   # optional
port    = 8082
threads = 8
unit    = "my-model.service"        # optional systemd --user unit for start/stop
note    = ""                        # optional warning line
```

Number keys `1`–`9` launch a model directly. The last model you launched is preselected next time (`last_model` in `config.toml`).

### Update popup

On start Zoko57 quietly runs `git fetch` on its source checkout (background, no prompts, 5 s SSH timeout) and compares `origin/main:VERSION` with the running version. If newer, a popup offers:

- `u` / `⏎` — update now (pull, build, reinstall, restart)
- `n` — skip this version
- `esc` — later (`U` in the menu reopens it; the subtitle shows `↑ vX available`)

Turn it off with **update check → off** in settings. It uses your own git/SSH access, so it works with the private repo.

## Versioning

Four levels: `MAJOR.FEATURE.CHANGE.FIX` (stored in `VERSION`; `Cargo.toml` keeps the first three for semver).

- `FIX` (0.0.0.1) — tiny fix or polish
- `CHANGE` (0.0.1.0) — normal change
- `FEATURE` (0.1.0.0) — new feature
- `MAJOR` (1.0.0.0) — big redesign

Bump with `scripts/bump.sh 0.5.8.1` (updates `VERSION`, `Cargo.toml`, `Cargo.lock`, README badge).

## Update

```sh
zoko update      # git pull + cargo build --release + reinstall, prints new version
zoko version     # show installed version
```

The installed version advances with each update; the running version shows in the TUI subtitle.

## Models

| model | backend | runs? |
|-------|---------|-------|
| Qwen3.6 35B-A3B abliterated | llama.cpp | yes (auto-fit) |
| Qwen3.5 4B uncensored | llama.cpp | yes |
| Inkling-2-Mini (base) | transformers | **maybe not** |

**Inkling note:** the base uses a custom Thinking Machines architecture (`inkling2_loop`) and a custom quant (`inkling2`). llama.cpp cannot convert or load it, and stock transformers has no modeling code for it (none ships in the model folder). The manager will *attempt* a transformers load and report clearly if it cannot — running it needs the vendor's own inference package.

## Layout

```
src/
  main.rs      terminal setup, event loop, backend suspend/resume
  app.rs       state + screens
  ui.rs        ratatui rendering (logo, menu, settings, stats)
  config.rs    ~/.config/zoko57/config.toml
  model.rs     model registry
  stats.rs     nvidia-smi / server / size probes
  backend.rs   build the chat command per backend
scripts/
  inkling_chat.py   transformers chat backend
```
