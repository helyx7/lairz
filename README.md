<h1 align="center">LairZ</h1>

<pre align="center">
█      ██   ███  ███   ████
█     █  █   █   █  █    ██
█     ████   █   ███    ██
████  █  █  ███  █  █  ████
▀▀▀▀  ▀  ▀  ▀▀▀  ▀  ▀  ▀▀▀▀
</pre>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/version-1.8.0.0-ee2c2c">
  <img alt="rust" src="https://img.shields.io/badge/rust-%E2%89%A51.88-ee2c2c?logo=rust&logoColor=white">
  <img alt="tui" src="https://img.shields.io/badge/TUI-ratatui-8c1818">
  <img alt="platform" src="https://img.shields.io/badge/linux-CachyOS%20%C2%B7%20Arch%20%C2%B7%20Fedora%20%C2%B7%20Debian%20%C2%B7%20NixOS-111111?logo=linux&logoColor=white">
  <img alt="private" src="https://img.shields.io/badge/private-%E2%97%8F-111111">
</p>

<p align="center"><b>Your own local-AI lair.</b><br>
Fast Rust TUI to chat with local models, control their servers and watch the GPU —<br>
with <b>your</b> name as a block logo, your gradient theme and your art. Up to 3 profiles.</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#setup--profiles">Setup &amp; profiles</a> ·
  <a href="#usage">Usage</a> ·
  <a href="#chat">Chat</a> ·
  <a href="#keys">Keys</a> ·
  <a href="#configuration">Config</a> ·
  <a href="#updating">Updating</a> ·
  <a href="#versioning">Versioning</a>
</p>

The author's own profile (ZOKO57, Blood theme, skull):

```text
  ████  ████  █ █  ████     ████  ████
    ██  █  █  ██   █  █     ██      ██
   ██   █  █  █ █  █  █       ██   ██
  ████  ████  █ █  ████     ███    ██
  ▀▀▀▀  ▀▀▀▀  ▀ ▀  ▀▀▀▀     ▀▀▀    ▀▀
  Z0K057  ·  local AI model manager  ·  v0.6.1.0

   ▌ 1 ● Qwen3.6 35B-A3B abliterated 20.2 GB   :8081 llama.cpp
     2 ● Qwen3.5 4B uncensored       2.5 GB    :8080 llama.cpp
     3 ○ Inkling-2-Mini (base)       18.8 GB   :8090 transformers
         ⚠ custom arch inkling2_loop; needs vendor code, may not load

     ✦ settings
     ▣ stats
     ⏻ quit
```

---

## Features

- **Menu** — live `●`/`○` per model (server up/down), port, real on-disk size. `⏎` or `1`–`9` to chat.
- **Full-screen chat** — streams from the model's llama.cpp server (OpenAI API). Scrollable transcript with auto-follow, input history, safe multi-line paste, slash commands with a popup (`/copy`, `/retry`, `/undo`, `/export`, `/status`, `/menu`…).
- **Server control** — `x` start/stop, `R` restart (systemd `--user` units).
- **Settings** — effort, context, threads, temperature, reasoning, color, wheel scroll speed, update check, think preview, art size. Screen + in-chat popup.
- **Stats** — *system*: live chart with two curves (CPU % and GPU %, last 2 minutes), GPU VRAM/util/temp (nvidia-smi), running servers, model presence + size; *usage*: token history as a calendar of colored dots, big month total, per-day and per-model details, year total.
- **Profiles + setup** — up to 3 profiles, each with its own generated logo, gradient theme, art (20 built-in or your own text/image) and model list; first-run setup wizard.
- **Popups** — keys (`F1`), settings (`/settings`), update available (on start), copy toast.
- **Select = copy** — drag in the chat to select, release to copy (no `Shift`).
- **Fast** — sizes read once from fs metadata; only GPU/server probes run live.
- **Two backends** — `llama.cpp` (GGUF) and `transformers` (see [Models](#models)).

## Install

Needs `git`, a C compiler and Rust ≥ 1.88. The installer handles all of it.

```sh
git clone git@github.com:helyx7/lairz.git ~/tools/lairz   # private repo: needs access (SSH key)
cd ~/tools/lairz
./install.sh            # installs deps, builds, puts `lairz` in ~/.local/bin
```

| distro | what `install.sh` does |
|--------|------------------------|
| **CachyOS** · Arch · Manjaro · EndeavourOS | `pacman -S --needed rust git base-devel` |
| **Fedora** · RHEL · Rocky · Alma · Nobara | `dnf install rust cargo git gcc` |
| Debian · Ubuntu · Mint · Pop!_OS | `apt-get install git build-essential curl`, Rust via **rustup** (distro Rust is too old) |
| openSUSE | `zypper install rust cargo git gcc` |
| Void · Alpine · Gentoo | native package manager |
| **NixOS** | use the flake (below) |
| anything else | Rust via rustup, you provide git + a C compiler |

Options: `--dry-run` (show, change nothing) · `--no-deps` · `--prefix DIR` · `--src DIR`. Run `./install.sh --help`.

### NixOS / Nix

```sh
nix run git+ssh://git@github.com/helyx7/lairz              # try it
nix profile install git+ssh://git@github.com/helyx7/lairz  # install
nix develop                                                 # dev shell (cargo, rustc, clippy, rust-analyzer)
```

As a flake input (NixOS config or home-manager):

```nix
inputs.lairz.url = "git+ssh://git@github.com/helyx7/lairz";
# ...
environment.systemPackages = [ inputs.lairz.packages.${pkgs.system}.default ];
```

### Manual

```sh
cargo build --release --locked
install -m 755 target/release/lairz ~/.local/bin/lairz
```

CI runs `install.sh` on Arch, Fedora, Debian, Ubuntu and openSUSE containers, plus a Nix build, on every push.

## Usage

```sh
lairz           # launch the TUI (first start: setup wizard)
lairz setup     # run the setup again
lairz update    # git pull + cargo build --release + reinstall
lairz version   # installed version
```

Setup also creates your own launch command (e.g. `lair`), so you can start it with whatever name you like.

### Upgrading from Zoko57

Run `./install.sh` once in the new checkout. Your setup is kept exactly:

- `~/.config/zoko57` is copied to `~/.config/lairz` on first start (the old folder stays), and becomes the **zoko57** profile (ZOKO57 logo, Blood, skull, your models and settings) — no wizard.
- The old `~/.local/bin/zoko` binary becomes a link to `lairz`, so `zoko` and shell functions that call it (like `z0k0`) keep working.
- `ZOKO_SRC` / `ZOKO_BIN` still work (new names: `LAIRZ_SRC` / `LAIRZ_BIN`).

## Chat

Selecting a llama.cpp model opens a **full-screen in-TUI chat**. It streams from the model's running server over the OpenAI API. The welcome screen shows the logo (`src/logo.txt`) with the model name under it.

Type `/` and a **command popup** opens above the input (like opencode / Claude Code): it filters as you type, `↑↓` picks, `Tab` completes, `⏎` runs, `esc` clears.

| command | action |
|---------|--------|
| `/help` (`/command`) | list commands |
| `/clear` (`/new`) | clear the conversation (logo comes back) |
| `/menu` (`/home`, `/back`) | back to the main menu |
| `/model [n\|name]` | switch model (no arg: picker popup) |
| `/plan` · `/build` | plan mode · build mode (also `Shift-Tab`) |
| `/copy` | copy the last answer |
| `/retry` | ask the last question again |
| `/undo` | remove the last exchange |
| `/export [file]` (`/save`) | save the chat as Markdown (no arg: popup with the default `~/.local/share/lairz/exports/chat-<UTC time>.md`) |
| `/status` | model, port, server up/down, settings, version |
| `/settings` (`/set`, `/config`) | settings popup |
| `/effort [low\|medium\|high]` | reasoning effort (no arg: picker popup) |
| `/profile [n\|name]` | switch profile (no arg: picker popup with "manage profiles…") |
| `/keys` (`/shortcuts`) | keys popup |
| `/skills` | (stub) |
| `/exit` (`/quit`), `esc` | leave chat (back to menu) |

The input cursor blinks (solid while you type); deleted text leaves a small gap that closes smoothly, so the rest glides back into the cursor. A clean line under the input shows the full model name, backend and effort.

While the model reasons, a rotating, bouncing **✕** spins next to the answer with a live preview of its thinking (`mini` = 2 lines, `medium` = 5, or `off`: **think preview** in settings). When the answer starts, the thinking collapses to one line — `✕ thought for 12s` — and `Ctrl-O` expands/collapses the full thinking of every answer. While writing, the ✕ keeps spinning under the text. `esc` always takes two presses within 3 s: while the model answers it interrupts, otherwise it goes back to the menu (a single stray Esc never throws you out); the hint bottom-right says what the next Esc will do. Errors are explained: server not running (`x` in the menu starts it), still loading, or timed out.

Commands that take an argument still accept it (`/model 2`, `/effort high`); used without one they open a **picker popup** in the middle of the screen with the chat faded behind it (`↑↓` or number keys, `⏎`, `esc`).

**Plan / Build modes** — `Shift-Tab` (or `/plan`, `/build`) switches mode; the badge sits bottom-left. In **plan** mode each request carries a short system note asking the model for a numbered step-by-step plan (goal, steps, choices, risks) instead of the final code/answer; your prompt is marked `⏸`. **Build** is the normal mode.

**Scrolling** works like opencode / Claude Code: the transcript follows new tokens; scroll up and it stays put while the model keeps writing. A `↓ N more lines · End to jump` hint sits on the input box and a thin scrollbar on the right.

**Select = copy:** click and drag over the transcript (no `Shift` needed). Releasing the mouse copies the text and a small `✓ copied N chars` toast pops up. Dragging past the top or bottom edge scrolls. A plain click or any key clears the highlight. Copy goes through the terminal (OSC 52: kitty, foot, wezterm, alacritty, ghostty) and also `wl-copy` / `xclip` / `xsel` when installed.

The logo and model name always open the transcript: scroll up (or `Home`) to see them again; `/clear` brings them back.

## Keys

| where | key | action |
|-------|-----|--------|
| menu | `↑↓` / `j k` | move |
| | `⏎` / `1`–`9` | open chat |
| | `x` / `R` | start-stop / restart server |
| | `s` / `p` / `t` | settings / profiles / stats |
| | `?` | keys popup |
| | `U` | update popup (when an update exists) |
| | `q` | quit |
| chat | `⏎` | send |
| | `/` | command popup (`↑↓` `Tab` `⏎`) |
| | `Shift-Tab` | plan / build mode |
| | `↑` / `↓` | previous / next sent message |
| | `←` `→` · `Ctrl-A` `Ctrl-E` | move cursor · line start / end |
| | `Del` · `Ctrl-W` · `Ctrl-U` | delete forward · delete word · clear input |
| | `esc` `esc` (while answering, within 3 s) | interrupt the answer |
| | `Ctrl-O` | expand / collapse thinking |
| | mouse drag | select + copy |
| | mouse wheel | scroll (lines per tick in settings) |
| | `PgUp` / `PgDn` | scroll a page |
| | `Shift-↑` / `Shift-↓` | scroll a line |
| | `Home` / `End` | top / back to bottom (follow) |
| | `esc` `esc` (idle, within 3 s) | back to menu |
| anywhere | `F1` | keys popup |
| | `Ctrl-C` | quit |

## Token usage

Every answer is logged with the server's exact token counts (`usage` from llama-server; estimated at ~4 chars/token and marked `≈` if a server sends none) to one file per month: `~/.local/share/lairz/usage/YYYY-MM.jsonl` (UTC). Nothing is ever deleted, so it is your full history.

Open **Stats** (`t`) and press `Tab` (or `u`) for the **usage** view:

- the month's total tokens in **big** block digits, answers count
- a calendar of **dots**, one per day, colored from your theme: light = little use, dark = a lot (`·` = none)
- the selected day `[●]`: its tokens, answers, prompt / completion and models
- the month by model; `m` filters everything to one model
- the year's total in medium digits, bottom-right

| key | action |
|-----|--------|
| `←` `→` | previous / next day (walks into the next or previous month) |
| `↑` `↓` | a week back / forward |
| `[` `]` · `PgUp` `PgDn` | previous / next month |
| `Home` | today |
| `m` | all models / one model |

## Setup & profiles

**First start** opens a setup wizard (run it again any time with `lairz setup`):

1. **Name** — the word for your block logo (max 10: letters, digits, space `- _ . ! ? + &`), generated live in the same block style as ZOKO57.
2. **Theme** — 13 gradient palettes (Blood, Ember, Gold, Sunset, Sakura, Synthwave, Violet, Ocean, Ice, Aurora, Matrix, Toxic, Mono) or a custom `#top → #bottom` gradient. The whole UI is tinted from it.
3. **Art** — 20 built-in pieces (skull, ghost, cat, heart, star, moon, sun, rocket, sword, eye, crown, flame, diamond, bolt, mushroom, alien, robot, pine, key, coffee), none, or **import your own**: a text file or an image (`.png .jpg .gif .webp .bmp`), resized into the skull's box (9 rows) keeping its proportions.
4. **Launch command** — the name you type to start it (a link in `~/.local/bin`, max 65 chars, letters/digits/`- _ .`; names of existing commands are refused).

An install from before profiles keeps its look and becomes the **zoko57** profile automatically (no wizard).

**Profiles** (max 3) — each has its own look, its **own model list** and its own chat settings. Open the manager with `p` in the menu, the *profiles* row, or `/profile` in chat:

| key | action |
|-----|--------|
| `⏎` | switch to the profile |
| `n` | new profile — wizard asks: copy the current model list or start from the examples, copy the current chat settings or use defaults |
| `e` | edit its look (name, theme, art) |
| `m` | edit its `models.toml` in `$VISUAL` / `$EDITOR` |
| `c` | copy models and/or settings from another profile (change your mind later) |
| `d` | delete (asks first; the last profile can't be deleted) |

`/profile <n|name>` switches directly from chat.

## Configuration

Everything lives in `~/.config/lairz/` (`$XDG_CONFIG_HOME/lairz`).

**`config.toml`** — global settings: `profile` (active), `alias`, `scroll_lines`, `update_check`, `skip_version` (+ a copy of the active profile's chat settings).

**`profiles/<name>/profile.toml`** — look (`name`, `title`, `theme`, `art`…) and `[settings]` (`effort`, `ctx`, `threads`, `temp`, `reasoning`, `color`, `last_model`).

**`profiles/<name>/models.toml`** — that profile's models. Edit with `m` in the profile manager or by hand, no recompile. A file with a mistake is never overwritten:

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

The last model you launched is preselected next time.

**Environment**

| variable | default | used by |
|----------|---------|---------|
| `LAIRZ_SRC` (or `ZOKO_SRC`) | build dir, then `~/tools/lairz`, `~/tools/zoko57` | `lairz update`, update check |
| `LAIRZ_BIN` | `~/.local/bin/lairz` | `lairz update` install target |

## Updating

`lairz update` pulls, rebuilds and reinstalls, then prints the new version.

On start, LairZ also runs a quiet `git fetch` of its source checkout (background, no prompts, 5 s SSH timeout) and compares `origin/main:VERSION` with the running version. If newer, a popup offers:

- `u` / `⏎` — update now (pull, build, reinstall, restart)
- `n` — skip this version
- `esc` — later (`U` in the menu reopens it; the subtitle shows `↑ vX available`)

Turn it off with **update check → off** in settings. It uses your own git/SSH access, so it works with the private repo. Nix installs have no checkout and skip it (`nix profile upgrade` instead).

## Versioning

Four levels: `MAJOR.FEATURE.CHANGE.FIX`, stored in `VERSION` (`Cargo.toml` keeps the first three for semver).

| bump | when | example |
|------|------|---------|
| `FIX` | tiny fix or polish | `0.6.0.0 → 0.6.0.1` |
| `CHANGE` | normal change | `0.6.0.0 → 0.6.1.0` |
| `FEATURE` | new feature | `0.6.0.0 → 0.7.0.0` |
| `MAJOR` | big redesign | `0.6.0.0 → 1.0.0.0` |

`scripts/bump.sh 0.6.0.1` updates `VERSION`, `Cargo.toml`, `Cargo.lock` and the README badge. One clear commit per version, with a *Potential issues* note in the body.

## Models

| model | backend | runs? |
|-------|---------|-------|
| Qwen3.6 35B-A3B abliterated | llama.cpp | yes (auto-fit to 8 GB VRAM) |
| Qwen3.5 4B uncensored | llama.cpp | yes |
| Inkling-2-Mini (base) | transformers | **maybe not** |

**Inkling note:** the base uses a custom Thinking Machines architecture (`inkling2_loop`) and a custom quant (`inkling2`). llama.cpp cannot convert or load it, and stock transformers has no modeling code for it (none ships in the model folder). The manager will *attempt* a transformers load and report clearly if it cannot — running it needs the vendor's own inference package.

Runtime extras (optional): a `llama-server` per model for chat, `nvidia-smi` for GPU stats, systemd user units for start/stop.

## Layout

```
src/
  main.rs      terminal setup, event loop, keys, lairz update
  app.rs       state, screens, chat, scrolling, history
  ui.rs        ratatui rendering (logo, menu, settings, stats, chat, popups)
  update.rs    source checkout lookup + background update check
  setup.rs     setup wizard / look editor, profile manager, launch-command alias
  profile.rs   profiles: look, settings, models; migration from the old setup
  theme.rs     gradient palettes; all UI tints derived from them
  font.rs      4-row block font for generated logos
  art.rs       art library (art.txt + skull) and text/image import
  paths.rs     config/data folders
  usage.rs     token usage history (monthly JSONL) + aggregation
  clipboard.rs OSC 52 + wl-copy/xclip/xsel copy (no extra crates)
  stream.rs    streaming chat worker (OpenAI API)
  chat.rs      plain-terminal header (transformers path)
  config.rs    ~/.config/lairz/config.toml (global settings)
  model.rs     model registry (models.toml)
  stats.rs     nvidia-smi / server / size probes
  backend.rs   build the chat command per backend
  logo.txt     chat welcome art
scripts/
  inkling_chat.py   transformers chat backend
  bump.sh           4-level version bump
install.sh     multi-distro installer
flake.nix      Nix package, app and dev shell
VERSION        MAJOR.FEATURE.CHANGE.FIX
```
