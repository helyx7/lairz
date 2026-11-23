# Zoko57

```
███████  ██████  ██  ██  ██████  ███████ ███████
    ██   ██    ██ ██ ██  ██    ██ ██          ██
   ██    ██    ██ ████   ██    ██ ███████    ██
  ██     ██    ██ ██ ██  ██    ██      ██   ██
███████  ██████  ██  ██  ██████  ███████   ██
```

Personal local-AI model manager. Fast Rust TUI (ratatui). Private.

Launch with `z0k0` (or `zoko`): a full-screen menu to chat with local models, tune settings, and watch live stats. Red/black theme.

## Features

- **Menu** — live `●`/`○` per model (server up/down) with port + real on-disk size; `⏎` to chat. Arrow keys / `j`/`k`.
- **Server control** — `x` start/stop the selected model's server, `R` restart (systemd `--user` units). Status refreshes on a timer.
- **VRAM-safe chat** — if a model's server is running when you open its chat, Zoko57 stops it first (8 GB GPU can't hold the model twice), then restarts it on return.
- **Settings** — effort (low/medium/high), context, threads, temperature, reasoning, color. `◂`/`▸` to change; saved to `~/.config/zoko57/config.toml`.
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
