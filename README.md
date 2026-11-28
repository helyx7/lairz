<h1 align="center">LairZ</h1>

<pre align="center">
█      ██   ███  ███   ████
█     █  █   █   █  █    ██
█     ████   █   ███    ██
████  █  █  ███  █  █  ████
▀▀▀▀  ▀  ▀  ▀▀▀  ▀  ▀  ▀▀▀▀
</pre>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/version-1.15.0.0-ee2c2c">
  <img alt="rust" src="https://img.shields.io/badge/rust-%E2%89%A51.88-ee2c2c?logo=rust&logoColor=white">
  <img alt="tui" src="https://img.shields.io/badge/TUI-ratatui-8c1818">
  <img alt="platform" src="https://img.shields.io/badge/linux-CachyOS%20%C2%B7%20Arch%20%C2%B7%20Fedora%20%C2%B7%20Debian%20%C2%B7%20NixOS-111111?logo=linux&logoColor=white">
  <img alt="private" src="https://img.shields.io/badge/private-%E2%97%8F-111111">
</p>

<p align="center"><b>Your own local-AI lair.</b><br>
A fast terminal app to chat with the AI models running on your own PC (llama.cpp),<br>
start and stop their servers, and watch your GPU and token usage —<br>
with <b>your</b> name as a block logo, your colors and your art.</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#install">Install</a> ·
  <a href="#run-a-model">Run a model</a> ·
  <a href="#using-lairz">Using LairZ</a> ·
  <a href="#keys">Keys</a> ·
  <a href="#profiles--looks">Profiles</a> ·
  <a href="#stats--usage">Stats</a> ·
  <a href="#troubleshooting">Troubleshooting</a>
</p>

What a fresh install looks like (default LAIRZ profile, Blood theme, skull; the example model file is not there yet, so it says `missing` until you edit `models.toml`):

```text
                                   ▄████████▄
  █      ██   ███  ███   ████     ████████████
  █     █  █   █   █  █    ██     ███  ██  ███
  █     ████   █   ███    ██      ███  ██  ███
  ████  █  █  ███  █  █  ████     ████▄▄▄▄████
  ▀▀▀▀  ▀  ▀  ▀▀▀  ▀  ▀  ▀▀▀▀     ████████████
                                   ▀▀ ▀▀ ▀▀ ▀▀
  LAIRZ  ·  local AI model manager  ·  v1.15.0.0

   ▌ 1 ○ Example 8B (edit me)        missing   :8080 llama.cpp

     ✦ settings
     ◈ profiles
     ▣ stats
     ⏻ quit
```

---

## Quick start

Five steps from nothing to chatting:

1. **Install LairZ** — `./install.sh` in a checkout ([details](#install)).
2. **Get a model + llama.cpp** — any `.gguf` model and `llama-server` ([how](#run-a-model)).
3. **Start the model's server** — `llama-server -m ~/models/your-model.gguf --port 8080 --jinja`
4. **Start LairZ** — `lairz`. The first start asks for your name, colors, art and launch command.
5. **Point it at your model** — press `p` (profiles) → `m` (edit models), set `path` and `port`, save. Then `1` opens the chat.

That's it. Everything else is optional.

## Features

- **Chat** — full-screen, streaming, with a live preview of the model's thinking, plan/build modes, `/` command popup, copy by selecting with the mouse, scrolling, history.
- **Server control** — `x` starts/stops a model's server, `R` restarts it (systemd `--user` units).
- **Make it yours** — your name as a block logo, 13 gradient themes (or your own two colors), 21 art pieces or your own image/text art.
- **Profiles** — up to 3 of your own plus a built-in *default* one, each with its own look, model list and settings.
- **Stats** — live CPU + GPU curves, VRAM, running servers; token usage as a calendar, per day, per model, per month, per year.
- **Runs everywhere** — CachyOS, Arch, Fedora, Debian/Ubuntu, openSUSE, NixOS (tested on every push).

## Install

You need `git`; the installer gets Rust and a C compiler if they are missing.

```sh
git clone git@github.com:helyx7/lairz.git ~/tools/lairz   # private repo: you need access (SSH key)
cd ~/tools/lairz
./install.sh            # builds and puts `lairz` in ~/.local/bin
```

| distro | what `install.sh` installs |
|--------|----------------------------|
| **CachyOS** · Arch · Manjaro · EndeavourOS | `pacman -S --needed rust git base-devel` |
| **Fedora** · RHEL · Rocky · Alma · Nobara | `dnf install rust cargo git gcc` |
| Debian · Ubuntu · Mint · Pop!_OS | `git build-essential curl`, then Rust via **rustup** (the distro Rust is too old) |
| openSUSE | `zypper install rust cargo git gcc` |
| Void · Alpine · Gentoo | the same with their package manager |
| **NixOS** | use the flake (below) |
| anything else | Rust via rustup; you provide git + a C compiler |

Useful options: `--dry-run` (show what it would do), `--no-deps`, `--prefix DIR`. See `./install.sh --help`.

If the installer says `~/.local/bin is not in PATH`, add it (it prints the exact line for bash/zsh and fish).

### NixOS / Nix

```sh
nix run git+ssh://git@github.com/helyx7/lairz              # try it
nix profile install git+ssh://git@github.com/helyx7/lairz  # install
nix develop                                                 # dev shell
```

As a flake input (NixOS or home-manager):

```nix
inputs.lairz.url = "git+ssh://git@github.com/helyx7/lairz";
environment.systemPackages = [ inputs.lairz.packages.${pkgs.system}.default ];
```

### By hand

```sh
cargo build --release --locked
install -m 755 target/release/lairz ~/.local/bin/lairz
```

## Run a model

LairZ talks to **llama.cpp's `llama-server`** (one server per model, each on its own port). It does not download or run models by itself.

**1. Get llama.cpp**

| system | how |
|--------|-----|
| Arch / CachyOS | AUR: `llama.cpp`, or `llama.cpp-cuda` / `llama.cpp-vulkan` for GPU |
| Fedora | `sudo dnf install llama-cpp` |
| NixOS | `nix-shell -p llama-cpp` (or add `llama-cpp` to your packages) |
| anywhere | build it: <https://github.com/ggml-org/llama.cpp> (CUDA / Vulkan / ROCm / CPU) |

**2. Get a model** — a `.gguf` file, for example from Hugging Face. A 4-8B model at `Q4_K_M` fits most GPUs with 8 GB. Put it in `~/models/`.

**3. Start its server**

```sh
llama-server -m ~/models/your-model.gguf --port 8080 --jinja -ngl 99
```

`-ngl 99` puts all layers on the GPU (lower it if you run out of VRAM). `--jinja` uses the model's own chat template, which also gives LairZ the model's thinking.

**4. Optional: let LairZ start/stop it** — run the server as a systemd user service ([`examples/llama-server.service`](examples/llama-server.service) has the steps), then set `unit = "llama-server.service"` for that model. `x` and `R` in the menu then control it, and opening a chat starts it if it's down.

**5. Tell LairZ about it** — `p` → `m` opens your profile's `models.toml`. A new profile starts with a commented example ([`examples/models.toml`](examples/models.toml)):

```toml
[[model]]
name    = "example-8b"                      # short id, used by /model
label   = "Example 8B (edit me)"            # shown in the menu
size    = "Q4_K_M"
backend = "llamacpp"
path    = "~/models/example-8b-Q4_K_M.gguf" # the file (size + "missing" check)
port    = 8080                              # where its llama-server listens
threads = 8                                 # optional: server CPU threads (-t)
# ctx   = 16384                             # optional: server context size (-c)
# unit  = "llama-server.service"            # optional: systemd --user unit
```

Add one `[[model]]` block per model (each with its own port). Keys `1`-`9` open them.

`ctx` and `threads` (also set in settings → *context* / *threads*, for the highlighted model) reach the server through a small systemd drop-in, `~/.config/systemd/user/<unit>.d/lairz.conf`, which adds `-c`/`-t` to the unit's own command. Restart the server (`R`) to use new values. Left out = the server's own values. A start script must pass its arguments on (`"$@"`).

**PC info** (settings → *pc info*, on by default): every message also tells the model about this PC — OS, kernel, CPU, GPU + VRAM, RAM, filesystem, desktop, shell and package managers — so advice and install commands fit it. Read-only facts, built once per run; no user name, host name, paths or addresses.

**Reasoning settings** go with every message: *reasoning* `on`/`off` switches the model's thinking (`auto` = the server's default), *effort* caps the thinking tokens (`low` 1k, `medium` 8k, `high` no limit; change the limits in settings or in `/effort`).

## Using LairZ

```sh
lairz           # start (first start: setup)
lairz setup     # run the setup again
lairz update    # pull, rebuild, reinstall
lairz version
```

Setup also makes your own launch command (for example `lair`).

### Menu

Each model shows `●` when its server is up (`○` down) and its size. On a wide window (94+ columns) a panel beside the list shows the highlighted row in detail: for a model its status, port, file and folder, vision, context, threads, unit, this month's speeds and the keys that work; for settings / profiles / stats a short summary. Settings and Profiles use the same list + detail layout (settings also say what each one does and when it takes effect). Narrow windows keep the single list. `⏎` or `1`-`9` opens the chat, `x` starts/stops its server, `R` restarts it, `s` settings, `p` profiles, `t` stats, `?` keys, `q` quits.

**Not enough memory?** Before a stopped server starts, LairZ compares the model's files with free RAM + GPU memory (it measures what the running servers really hold). If it won't fit, a popup names the server(s) to stop: `y` stops them and goes on, `s` starts anyway, `esc` cancels.

### Chat

- Type and press `⏎`. The answer streams in; a small 3D pyramid turning on three axes shows it is working; it stops when the answer is done.
- **Thinking** — while the model reasons you see a live preview of its thoughts (2 lines; `medium` = 5 or `off` in settings → *think preview*). Then it folds into `▲ thought for 12s`; `Ctrl-O` shows or hides the full thinking.
- **Interrupt / leave** — `esc` always needs **two presses within 3 s**: while the model answers it interrupts; otherwise it goes back to the menu. The hint bottom-right says what the next Esc does.
- **Plan / Build** — `Shift-Tab` switches. In *plan* mode the model is asked for a step-by-step plan instead of the final answer (your prompt shows `⏸`). *Build* is normal.
- **Commands** — type `/` for the command popup (`↑↓` pick, `Tab` complete, `⏎` run). Commands that take an argument also open a picker when used without one.
- **Copy** — drag over text with the mouse: it's copied when you let go (`✓ copied` appears). `/copy` copies the last answer.
- **Scroll** — mouse wheel, `PgUp`/`PgDn`, `Shift-↑↓`; `End` jumps back to the bottom.
- **Loading** — opening a model whose server is off starts it and shows a bar on the input line (`◐ loading … 62 %  9 s`, `retry` if it had to restart). Type and press ⏎ meanwhile: the message goes out by itself when the model is ready.
- **Speed & context** — after each answer the line under the input shows how fast it was (`12.3 t/s`) and how full the model's context is (`ctx 3.2k/16k`, highlighted past 80 %). On a narrow screen the least important parts drop out instead of overlapping the hints. **Stats → usage** shows each model's average t/s and the largest context used this month.
- **Skills** — `/skills` picks a skill for this chat (folders with a `SKILL.md`, the Claude Code / OpenCode format, in `~/.config/lairz/skills/`); its instructions go to the model and `✦ name` shows under the input. `/skills import` copies yours from `~/.claude/skills` and `~/.config/opencode/skills`; `/skills off` stops.
- **Memory** — LairZ remembers useful facts about you: a **global** memory (all profiles and models) and one **per profile**. Both go to the model at the start of every chat. Save with `/remember <fact>` (profile) or `/remember global <fact>`; the model also saves lasting facts itself (`✓ remembered` toast, near-copies skipped, passwords/keys never stored). When the model thinks a fact is outdated, a **FORGET?** popup asks you first; `/forget <words>` does the same. `/memory` lists everything; in profiles `r` edits the profile memory, `g` the global one.
- **Pictures** — `/image <file>` attaches a png/jpg/webp/gif/bmp to your next message (`📎 picture` shows under the input). Needs a model with an `mmproj` vision file.

| command | what it does |
|---------|--------------|
| `/help` | list commands |
| `/clear` (`/new`) | new conversation |
| `/menu` (`/home`) | back to the menu |
| `/model [n\|name]` | switch model (no arg: picker) |
| `/plan` · `/build` | switch mode |
| `/copy` | copy the last answer |
| `/retry` | ask the last question again |
| `/undo` | remove the last question + answer |
| `/export [file]` | save the chat as Markdown (no arg: popup with a default path) |
| `/skills [name\|off\|import]` | use a skill in this chat (no arg: picker) |
| `/remember [global] <fact>` | save a fact (profile memory, or global) |
| `/memory` (`/mem`) | show what is remembered |
| `/forget <words>` | forget matching facts (asks first) |
| `/image <file>` (`/img`) | attach a picture to the next message (vision models) |
| `/status` | model, server, settings |
| `/settings` | settings popup |
| `/effort [low\|medium\|high]` | thinking budget (no arg: reasoning panel — effort, thinking on/off, the low/medium limits, and stats of the last answer and the chat) |
| `/profile [n\|name]` | switch profile (no arg: picker) |
| `/keys` | all keys |
| `/exit` (`/quit`) | back to the menu |

## Keys

| where | key | action |
|-------|-----|--------|
| menu | `↑↓` `j k` · `⏎` `1`-`9` | move · open chat |
| | `x` · `R` | start/stop · restart server |
| | `s` · `p` · `t` · `?` · `q` | settings · profiles · stats · keys · quit |
| chat | `⏎` · `/` | send · command popup |
| | `Shift-Tab` · `Ctrl-O` | plan/build · show thinking |
| | `esc` `esc` | interrupt (while answering) · menu (idle) |
| | `↑` `↓` | previous / next sent message |
| | `←` `→` · `Ctrl-A` `Ctrl-E` · `Del` · `Ctrl-W` · `Ctrl-U` | edit the input line |
| | mouse drag · wheel · `PgUp` `PgDn` · `Home` `End` | copy · scroll |
| stats | `Tab` | system ↔ usage |
| usage | `←` `→` · `↑` `↓` · `[` `]` · `Home` · `m` | day · week · month · today · model |
| anywhere | `F1` · `Ctrl-C` | keys · quit |

## Profiles & looks

**Setup** (first start, or `lairz setup`):

1. **Name** — up to 10 characters, drawn as a block logo (live preview).
2. **Theme** — Blood, Ember, Gold, Sunset, Sakura, Synthwave, Violet, Ocean, Ice, Aurora, Matrix, Toxic, Mono, or your own two colors (`#top` → `#bottom`). Everything is tinted from it.
3. **Art** — 21 built-in pieces (skull, ghost, cat, heart, star, moon, sun, rocket, sword, eye, crown, flame, diamond, bolt, mushroom, alien, robot, pine, key, coffee, prism), none, or **your own**: a text file or an image (`.png .jpg .gif .webp .bmp`), resized to fit while keeping its shape. *Art size* in settings: `compact` (default, close to the logo height) or `large`.
4. **Launch command** — the word you type to start LairZ (letters, digits, `- _ .`, max 65; existing commands are refused).

The last step of the setup and of a new profile is a **review**: every choice in a list — pick one and ⏎ to change it (you come straight back), then *create* or *discard* (nothing is saved).

**Profiles** — up to 3, each with its own look, **its own models** and its own settings, plus the built-in **default** profile (grey name, ◭ mark, a shaded 3D *Prism* with its reflection). It is made once from the models and settings of the profile you were using, doesn't count toward the 3 and can't be deleted. `p` in the menu (or `/profile`):

| key | action |
|-----|--------|
| `⏎` | switch |
| `n` | new — asks whether to copy the current models and settings or start fresh |
| `e` | edit the look |
| `m` | edit its models (`$VISUAL` / `$EDITOR`, else nano or vi) |
| `c` | copy models and/or settings from another profile |
| `d` | delete (asks first; the default profile can't be deleted) |

## Stats & usage

`t` opens Stats. `Tab` switches between:

- **system** — live chart with two curves, **CPU %** and **GPU %** (last 2 minutes), GPU memory / temperature, running servers, model files.
- **usage** — every answer's tokens are saved (exact counts from llama-server; estimated and marked `≈` otherwise):
  - this month's total in big digits,
  - a calendar of **dots**, one per day: light = a little use, dark = a lot,
  - the selected day `[●]` with its tokens and models,
  - the month by model (`m` filters to one model),
  - the year's total bottom-right.

History is kept forever, one file per month: `~/.local/share/lairz/usage/YYYY-MM.jsonl` (days in UTC).

## Troubleshooting

| you see | do this |
|---------|---------|
| `error: no server on :8080` | start the model's server (`llama-server … --port 8080`, or `x` in the menu if it has a `unit`) |
| `the server is still loading the model` | wait a moment; big models take a while to load |
| the model row says `missing` | the `path` in `models.toml` doesn't exist (only used for the size; chat still works if the server runs) |
| `○` although the server runs | the `port` in `models.toml` doesn't match the server's `--port` |
| no thinking preview | start `llama-server` with `--jinja` and use a model that thinks (e.g. Qwen3) |
| copy does nothing | your terminal needs OSC 52 (kitty, foot, wezterm, alacritty, ghostty) or install `wl-copy` / `xclip`; in tmux: `set -g set-clipboard on` |
| `lairz: command not found` | add `~/.local/bin` to your PATH (the installer prints how) |
| `this model can't see pictures` | add the model's `mmproj = "…"` vision file to its `models.toml` entry |
| `models.toml error` in profiles | the file has a typo; `m` to fix it (LairZ never overwrites it) |

## Files

| path | what |
|------|------|
| `~/.config/lairz/config.toml` | global settings (active profile, launch command, scroll, update check…) |
| `~/.config/lairz/profiles/<name>/profile.toml` | a profile's look + chat settings |
| `~/.config/lairz/profiles/<name>/models.toml` | a profile's models |
| `~/.local/share/lairz/usage/` | token history |
| `~/.config/lairz/skills/<name>/SKILL.md` | your skills (`/skills`) |
| `~/.config/lairz/memory.md` | global memory (one `- fact` per line) |
| `~/.config/lairz/profiles/<name>/memory.md` | that profile's memory |
| `~/.local/share/lairz/exports/` | `/export` files |

Environment: `LAIRZ_SRC` (source checkout for `lairz update`), `LAIRZ_BIN` (where it installs).

## Updating

`lairz update` pulls, rebuilds and reinstalls. On start LairZ quietly checks the repo (with your own git/SSH access, so it works with the private repo) and offers an update popup when a newer version exists: `u` update now, `n` skip that version, `esc` later (`U` in the menu reopens it). Turn it off in settings → *update check*. Nix: `nix profile upgrade lairz`.

## For developers

- Versions have four levels, `MAJOR.FEATURE.CHANGE.FIX`, kept in `VERSION`; `scripts/bump.sh 1.8.0.1` updates every place. One clear commit per version, with a *Potential issues* note.
- `cargo test` runs the unit tests (they use a throw-away config folder, never yours).
- CI (`.github/workflows/ci.yml`) runs `install.sh` on Arch, Fedora, Debian, Ubuntu and openSUSE, a Nix build and the tests.

```
src/
  main.rs      event loop, keys, lairz update/setup
  app.rs       state: chat, commands, scrolling, usage, profiles glue
  ui.rs        drawing: menu, chat, popups, stats, usage calendar, charts
  setup.rs     setup wizard, look editor, profile manager, launch command
  profile.rs   profiles (look, settings, models), migration
  theme.rs     gradient themes        font.rs    block-letter logo font
  art.rs       art library + import   usage.rs   token history
  stream.rs    streaming worker       clipboard.rs  copy (OSC 52, wl-copy…)
  sampler.rs   stats: 1 s background sampler (CPU, GPU, RAM, servers, /slots)
  loader.rs    watches a starting server: progress + ready
  sysinfo.rs   short PC spec sheet for the models (pc info)
  model.rs     models.toml            stats.rs   CPU / GPU / servers
  server.rs    ctx/threads → systemd drop-in for the model's server
  config.rs    global settings        paths.rs   folders
  update.rs    update check           backend.rs / chat.rs  transformers path
examples/      models.toml, llama-server.service
install.sh     installer              flake.nix  Nix package
```
