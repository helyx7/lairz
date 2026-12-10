<h1 align="center">LairZ</h1>

<pre align="center">
█      ██   ███  ███   ████
█     █  █   █   █  █    ██
█     ████   █   ███    ██
████  █  █  ███  █  █  ████
▀▀▀▀  ▀  ▀  ▀▀▀  ▀  ▀  ▀▀▀▀
</pre>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/version-1.23.0.0-ee2c2c">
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
  <a href="#which-install-should-i-pick">Which install?</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#install">Install</a> ·
  <a href="#first-run">First run</a> ·
  <a href="#run-a-model">Run a model</a> ·
  <a href="#updating">Update</a> ·
  <a href="#uninstall">Uninstall</a> ·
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
  LAIRZ  ·  local AI model manager  ·  v1.23.0.0

   ▌ 1 ○ Example 8B (edit me)        missing   :8080 llama.cpp

     ✦ settings
     ◈ profiles
     ▣ stats
     ⏻ quit
```

---

## Which install should I pick?

The repo is **private**. Every install below needs a GitHub account with access to `helyx7/lairz`, and an SSH key added to that account (or the `gh` tool, see [Getting the source](#getting-the-source)).

| your system | pick | update with | tested in CI |
|-------------|------|-------------|--------------|
| **CachyOS** · Arch · Manjaro · EndeavourOS · Garuda | [`install.sh`](#arch--cachyos) | `lairz update` | yes (Arch) |
| **Debian** · Ubuntu · Mint · Pop!_OS · elementary · Zorin · Kali | [`install.sh`](#debian--ubuntu) | `lairz update` | yes (Debian, Ubuntu) |
| **Fedora** · RHEL · CentOS · Rocky · Alma · Nobara | [`install.sh`](#fedora) | `lairz update` | yes (Fedora) |
| **openSUSE** (Tumbleweed, Leap) · SLES | [`install.sh`](#opensuse) | `lairz update` | yes (Tumbleweed) |
| Void · Alpine · Gentoo | [`install.sh`](#other-linux) | `lairz update` | no |
| any other Linux | [`install.sh`](#other-linux) (you bring git + a C compiler) | `lairz update` | no |
| **NixOS**, or Nix on Linux | [the flake](#nixos--nix) | `nix profile upgrade lairz` | yes (Nix build) |
| **macOS** (Apple Silicon or Intel) | [`install.sh`](#macos) | `lairz update` | build + tests only — **new, not yet tested on a real Mac** |

Not sure? Use `install.sh`. It finds your system by itself and tells you if you should use something else (on NixOS it prints the flake commands and stops).

## Quick start

Five steps from nothing to chatting:

1. **Install LairZ** — clone the repo and run `./install.sh` ([details](#install)).
2. **Get a model + llama.cpp** — any `.gguf` model and `llama-server` ([how](#run-a-model)).
3. **Start the model's server** — `llama-server -m ~/models/your-model.gguf --port 8080 --jinja`
4. **Start LairZ** — `lairz`. The first start asks for your name, colors, art and launch command.
5. **Point it at your model** — press `p` (profiles) → `m` (edit models), set `path` and `port`, save. Then `1` opens the chat.

That's it. Everything else is optional.

## Features

- **Chat** — full-screen, streaming, with a live preview of the model's thinking, permission modes (plan / ask / auto / full), tool calls, `/` command popup, copy by selecting with the mouse, scrolling, history.
- **Server control** — `x` starts/stops a model's server, `R` restarts it (systemd `--user` units).
- **Make it yours** — your name as a block logo, 13 gradient themes (or your own two colors), 21 art pieces or your own image/text art.
- **Profiles** — up to 3 of your own plus a built-in *default* one, each with its own look, model list and settings.
- **Stats** — live CPU + GPU curves, VRAM, running servers; token usage as a calendar, per day, per model, per month, per year.
- **Runs everywhere** — CachyOS, Arch, Fedora, Debian/Ubuntu, openSUSE, NixOS (tested on every push). macOS is new: it builds and passes the tests in CI, but has not been tried on a real Mac yet.

## Install

`install.sh` builds LairZ from source and puts it in `~/.local/bin/lairz`. You need `git`. The installer gets Rust and a C compiler if they are missing (it uses `sudo` or `doas` only for system packages). Run it as your normal user, not as root.

### Getting the source

The repo is private, so cloning needs GitHub access. Two ways:

- **SSH key** (what the commands below use): add your SSH key to your GitHub account, then test it with `ssh -T git@github.com`.
- **gh tool**: `gh auth login`, then `gh auth setup-git`, then `gh repo clone helyx7/lairz ~/tools/lairz`. After that, run `~/tools/lairz/install.sh`.

Keep the checkout in **`~/tools/lairz`**. `lairz update` looks for it there. It also finds the folder you built from, as long as you don't move or delete it. Anywhere else: set `LAIRZ_SRC=/path/to/checkout`.

If clone fails with `Permission denied (publickey)` or `Repository not found`, your account has no access or your SSH key is not set up.

### Arch / CachyOS

Also Manjaro, EndeavourOS, Garuda. Prerequisites: `git` (`sudo pacman -S git`).

```sh
git clone git@github.com:helyx7/lairz.git ~/tools/lairz && ~/tools/lairz/install.sh
```

It runs `pacman -S --needed rust git base-devel` if something is missing.

### Debian / Ubuntu

Also Mint, Pop!_OS, elementary, Zorin, Kali. Prerequisites: `git` (`sudo apt install git`).

```sh
git clone git@github.com:helyx7/lairz.git ~/tools/lairz && ~/tools/lairz/install.sh
```

It installs `git build-essential curl ca-certificates`, then Rust for your user with **rustup** (the distro Rust is too old). Rust goes into `~/.cargo`. Open a new terminal afterwards, so `cargo` is in your PATH for `lairz update`.

### Fedora

Also RHEL, CentOS, Rocky, Alma, Nobara. Prerequisites: `git` (`sudo dnf install git`).

```sh
git clone git@github.com:helyx7/lairz.git ~/tools/lairz && ~/tools/lairz/install.sh
```

It runs `dnf install rust cargo git gcc`. If that Rust is older than 1.88, it adds rustup on top.

### openSUSE

Tumbleweed, Leap, SLES. Prerequisites: `git` (`sudo zypper install git`).

```sh
git clone git@github.com:helyx7/lairz.git ~/tools/lairz && ~/tools/lairz/install.sh
```

It runs `zypper install rust cargo git gcc`. If that Rust is older than 1.88 (likely on Leap), it adds rustup on top.

### Other Linux

**Void, Alpine, Gentoo** work the same way (same command as above). The installer uses `xbps-install`, `apk` or `emerge`. These are not tested in CI.

**Any other distro**: install `git`, `curl` and a C compiler (`gcc` or `clang`) yourself, then run the same command. The installer gets Rust with rustup. If you already have everything, add `--no-deps`.

### What `install.sh` does on each system

| distro | what `install.sh` installs |
|--------|----------------------------|
| **CachyOS** · Arch · Manjaro · EndeavourOS | `pacman -S --needed rust git base-devel` |
| **Fedora** · RHEL · Rocky · Alma · Nobara | `dnf install rust cargo git gcc` |
| Debian · Ubuntu · Mint · Pop!_OS | `git build-essential curl`, then Rust via **rustup** (the distro Rust is too old) |
| openSUSE | `zypper install rust cargo git gcc` |
| Void · Alpine · Gentoo | the same with their package manager |
| **NixOS** | use the flake (below) |
| **macOS** (Apple Silicon, Intel) | needs the Xcode Command Line Tools; Rust via **rustup**, `brew install llama.cpp` if Homebrew is there |
| anything else | Rust via rustup; you provide git + a C compiler |

Useful options: `--dry-run` (show what it would do), `--no-deps`, `--prefix DIR`. See `./install.sh --help`.

If the installer says `~/.local/bin is not in PATH`, add it (it prints the exact line for bash/zsh and fish).

### macOS

> **New, not yet tested on a real Mac.** It builds and passes the tests in CI on Apple Silicon and Intel. Starting and stopping servers with launchd and the Mac stats have not been tried on real hardware yet. Please report what breaks.

Prerequisites:

1. **Xcode Command Line Tools** (gives `git` and a C compiler): `xcode-select --install`. Wait until it finishes.
2. **Homebrew** (optional, but the easy way to get llama.cpp): see <https://brew.sh>.
3. Access to the private repo (see [Getting the source](#getting-the-source)).

```sh
git clone git@github.com:helyx7/lairz.git ~/tools/lairz && ~/tools/lairz/install.sh
```

It installs Rust with rustup if needed, and runs `brew install llama.cpp` if Homebrew is there and `llama-server` is not. `~/.local/bin` is usually not in your PATH on a Mac. The installer then prints a line like this; run it once and open a new terminal:

```sh
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zprofile
```

Next: [start a model server with launchd](#on-macos-a-launchd-agent).

Same `./install.sh`, same folders (`~/.config/lairz`, `~/.local/share/lairz`, binary in `~/.local/bin`; add it to `~/.zprofile` if the installer says it is not in PATH). Differences from Linux:

- Model servers are **launchd user agents** instead of systemd units: copy [`examples/com.lairz.llama-server.plist`](examples/com.lairz.llama-server.plist) to `~/Library/LaunchAgents/`, fix its paths, and set `unit = "com.lairz.llama-server"` (the plist's Label). `x`/`R` run `launchctl bootstrap/bootout/kickstart`. `ctx`/`threads` are written into the plist's `ProgramArguments`; the original is kept in `~/.local/share/lairz/launchd/` and put back when you clear them.
- Stats: CPU per core, RAM, swap and the Apple GPU's load. Apple Silicon memory is unified, so the GPU shows the RAM as its memory and the memory check counts it once. No CPU temperature or clock (macOS doesn't give them to normal programs).
- Copy uses `pbcopy` as well as OSC 52.

### NixOS / Nix

For NixOS, or Nix on another Linux (x86_64 or aarch64). The flake is Linux only; on a Mac use `install.sh`. Prerequisites: flakes turned on (`experimental-features = nix-command flakes`) and an SSH key with access to the private repo, because the URL is `git+ssh`.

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

## First run

1. **Check it works**: `lairz version` prints the version. `lairz: command not found`? See [Troubleshooting](#troubleshooting).
2. **Setup wizard**: type `lairz`. The first start asks for your name, theme, art and launch command ([details](#profiles--looks)). Run it again any time with `lairz setup`.
3. **Your models**: in the menu press `p` (profiles), then `m`. This opens the profile's `models.toml` in your editor (`$VISUAL` / `$EDITOR`, else nano or vi). The file lives in `~/.config/lairz/profiles/<profile>/models.toml`. Set `path` to your `.gguf` file and `port` to the server's port ([all keys](#run-a-model)).
4. **Start the model's server**: by hand (`llama-server -m ~/models/your-model.gguf --port 8080 --jinja`), or let LairZ do it:
   - Linux: a **systemd user unit** ([how](#on-linux-a-systemd-user-unit)).
   - macOS: a **launchd agent** ([how](#on-macos-a-launchd-agent)).
5. **Chat**: press `1` (or `⏎`) on the model.

## Run a model

LairZ talks to **llama.cpp's `llama-server`** (one server per model, each on its own port). It does not download or run models by itself.

**1. Get llama.cpp**

| system | how |
|--------|-----|
| Arch / CachyOS | AUR: `llama.cpp`, or `llama.cpp-cuda` / `llama.cpp-vulkan` for GPU |
| Fedora | `sudo dnf install llama-cpp` |
| NixOS | `nix-shell -p llama-cpp` (or add `llama-cpp` to your packages) |
| macOS | `brew install llama.cpp` (uses the Apple GPU through Metal; `install.sh` runs this for you if Homebrew is there) |
| anywhere | build it: <https://github.com/ggml-org/llama.cpp> (CUDA / Vulkan / ROCm / CPU) |

**2. Get a model** — a `.gguf` file, for example from Hugging Face. A 4-8B model at `Q4_K_M` fits most GPUs with 8 GB. Put it in `~/models/`.

**3. Start its server**

```sh
llama-server -m ~/models/your-model.gguf --port 8080 --jinja -ngl 99
```

`-ngl 99` puts all layers on the GPU (lower it if you run out of VRAM). `--jinja` uses the model's own chat template, which also gives LairZ the model's thinking.

**4. Optional: let LairZ start/stop it** — run the server as a systemd user service ([`examples/llama-server.service`](examples/llama-server.service) has the steps), then set `unit = "llama-server.service"` for that model. `x` and `R` in the menu then control it, and opening a chat starts it if it's down.

#### On Linux: a systemd user unit

From your checkout (`~/tools/lairz`):

```sh
mkdir -p ~/.config/systemd/user
cp ~/tools/lairz/examples/llama-server.service ~/.config/systemd/user/
nano ~/.config/systemd/user/llama-server.service   # fix ExecStart: llama-server path, model, port
systemctl --user daemon-reload
systemctl --user enable --now llama-server.service
```

`%h` in the unit means your home folder. Then add `unit = "llama-server.service"` to that model in `models.toml`. One unit per model, each on its own port (copy the file under a new name for a second model).

#### On macOS: a launchd agent

*New, not yet tested on a real Mac.* From your checkout (`~/tools/lairz`):

```sh
mkdir -p ~/Library/LaunchAgents
cp ~/tools/lairz/examples/com.lairz.llama-server.plist ~/Library/LaunchAgents/
nano ~/Library/LaunchAgents/com.lairz.llama-server.plist   # fix the paths
```

In the plist, fix:

- the `llama-server` path: `/opt/homebrew/bin/llama-server` on Apple Silicon, `/usr/local/bin/llama-server` on Intel (check with `which llama-server`),
- the model path: replace `/Users/YOU/models/model.gguf` with your real file. launchd does **not** understand `~` or `$HOME`, so write the full path,
- the port, if it is not `8080`.

Then add `unit = "com.lairz.llama-server"` (the plist's `Label`) to that model in `models.toml`. You don't need to load it yourself: `x` and `R` run `launchctl bootstrap/bootout/kickstart`. It does not start at login (`RunAtLoad` is false). Server errors go to `/tmp/com.lairz.llama-server.log`. For a second model, copy the plist under a new name and change its `Label` to match the file name.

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
- **Permission modes** — `Shift-Tab` cycles them (or `/mode plan|ask|auto|full`). See [Tools & permission modes](#tools--permission-modes).
- **Commands** — type `/` for the command popup (`↑↓` pick, `Tab` complete, `⏎` run). Commands that take an argument also open a picker when used without one.
- **Copy** — drag over text with the mouse: it's copied when you let go (`✓ copied` appears). `/copy` copies the last answer.
- **Scroll** — mouse wheel, `PgUp`/`PgDn`, `Shift-↑↓`; `End` jumps back to the bottom.
- **Loading** — opening a model whose server is off starts it and shows a bar on the input line (`◐ loading … 62 %  9 s`, `retry` if it had to restart). Type and press ⏎ meanwhile: the message goes out by itself when the model is ready.
- **Speed & context** — after each answer the line under the input shows how fast it was (`12.3 t/s`) and how full the model's context is (`ctx 3.2k/16k`, highlighted past 80 %). On a narrow screen the least important parts drop out instead of overlapping the hints. **Stats → usage** shows each model's average t/s and the largest context used this month.
- **Skills** — ready-made instructions the model can follow. See [Skills](#skills).
- **Memory** — off by default. Each profile has its own *memory* setting (settings → *memory*):
  - `off` — nothing is sent to the model or saved from its answers; its `<remember>` / `<forget>` tags are hidden and ignored.
  - `ask` — when the model wants to save a fact, a **REMEMBER?** popup asks first: `y` or `⏎` saves, `esc` / `n` skips.
  - `auto` — the model's facts are saved at once (`✓ remembered` toast).

  When it is on, LairZ keeps a **global** memory (all profiles and models) and one **per profile**; both go to the model at the start of every chat. Near-copies are skipped; passwords and keys are never stored. A fact the model thinks is outdated opens a **FORGET?** popup, in any mode but `off`.
  The manual commands work whatever the setting: `/remember <fact>` (profile) or `/remember global <fact>`, `/forget <words>` (asks first), and `/memory` (lists everything; with memory off it says the list is not sent to the model). In profiles `r` edits the profile memory, `g` the global one.
- **Pictures** — `/image <file>` attaches a png/jpg/webp/gif/bmp to your next message (`📎 picture` shows under the input). Needs a model with an `mmproj` vision file.

| command | what it does |
|---------|--------------|
| `/help` | list commands |
| `/clear` (`/new`) | new conversation |
| `/menu` (`/home`) | back to the menu |
| `/model [n\|name]` | switch model (no arg: picker) |
| `/mode [plan\|ask\|auto\|full]` | switch permission mode (no arg: picker) |
| `/cd <dir>` | set the folder the tools work in |
| `/copy` | copy the last answer |
| `/retry` | ask the last question again |
| `/undo` | remove the last question + answer |
| `/export [file]` | save the chat as Markdown (no arg: popup with a default path) |
| `/skills [name\|off\|import]` | use a skill in this chat (no arg: the Skills page) |
| `/mcp [restart <name>]` | MCP servers: status; restart one |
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

### Skills

A skill is a folder with a `SKILL.md` (the Claude Code / OpenCode format) in `~/.config/lairz/skills/`. LairZ ships with none. Open the **Skills** page from the menu or with `/skills`:

| key | action |
|-----|--------|
| `↑` `↓` | move |
| `space` | mark / unmark **auto** |
| `⏎` | use it in the current chat |
| `a` | add from a git URL (https or ssh) |
| `u` | update the git skills |
| `i` | import from `~/.claude/skills` and `~/.config/opencode/skills` |
| `d` | delete (asks first; a folder goes to `~/.local/share/lairz/skills-trash/`, a link is only unlinked) |
| `esc` | back |

A skill is used in one of two ways:

- **You pick it** — `⏎` on the page or `/skills <name>`. It applies to the whole chat and `✦ name` shows under the input; `/skills off` stops.
- **It is marked auto** — the model sees its name and description, and loads it with the `skill` tool when a task needs it. Mark only skills you trust.

The model can also ask you a multiple-choice question (`ask_user`). Press the option's number, or `↑↓` and `⏎`; the last option, *other…*, lets you type your own answer. When several answers are allowed, the numbers or `space` tick them and `⏎` sends. `esc` skips the question.

### Tools & permission modes

The model can call tools in the chat: `shell`, `read`, `write`, `edit`, `ls`, `glob`, `grep`, `web_fetch`, `todo`, `ask_user` and `skill` (see [Skills](#skills); the last two never need permission). It runs them in a loop (call, read result, answer) until it has its answer. Each call shows as a `⚙ tool  arg` line; `Ctrl-O` expands the output.

The **permission mode** decides what runs without asking:

| mode | what happens |
|------|--------------|
| `plan` | read-only: the model can look, not change anything (default) |
| `ask` | every change asks first |
| `auto` | file edits run; shell commands ask |
| `full` | nothing asks, except the **always-ask** list (`sudo`, `rm -r`, `git push --force`, `git reset --hard`, package installs, writes outside `$HOME`, secret files) |

When a tool asks, a popup shows the command: `1` allows this one, `2` allows it for this task, `3` for this chat, `4` says no (then type what to do instead). `esc` also means no. Full mode is saved as `auto`, so a restart never starts in full.

**Loop check.** If the model repeats the same calls (the same tool with the same arguments) in a cycle of 1, 2 or 3 calls, three times in a row, LairZ holds the third one and shows a `LOOP?` popup: `1` keep going (clears the count and runs the call), `2` stop the task, `3` tell it what to do instead (your note goes back as the call's result). `esc` stops. This works in every mode, including full. A call that was refused or denied counts too, since a model that keeps retrying a refused call is stuck. `/clear` resets the count.

Settings in `~/.config/lairz/config.toml`:

- `mode = "plan"` — the mode LairZ starts with.
- `shell = "..."` — the shell for the `shell` tool (empty = your `$SHELL`).
- `always_ask = ["..."]` — tool names that always ask, even in full mode.
- `max_steps = 30` — tool rounds per task; when reached, the model gets one last request with tools off to sum up what it did and what is left (`0` = no limit).

Per model, `tools = false` in `models.toml` turns tools off for that model (use it for models that handle tool calls badly).

- **Secrets are hidden on screen.** Tokens (GitHub, OpenAI-style `sk-`, Slack, AWS keys), JWTs, private key blocks and `password` / `token` / `secret` / `api_key` values show as `•••masked•••` in the chat. The local model still gets the real text.
- **`web_fetch` refuses** a URL that contains a secret seen in this chat.
- **Approval popup shows a diff.** For `edit` and `write`, the popup shows a red/green unified diff of the change before you allow it.

### MCP servers

LairZ can use [MCP](https://modelcontextprotocol.io) servers (stdio) as extra tools. Nothing runs unless `mcp.toml` exists in `~/.config/lairz/`. Example, with placeholder names and paths:

```toml
[servers.notes]
command = "npx"
args = ["-y", "example-notes-mcp@1.0.0", "/path/to/vault"]
read_tools = ["read_note", "search_notes"]
write_tools = ["write_note", "patch_note"]
always_ask_tools = ["delete_note", "move_note"]
path_args = ["path"]
free_write = ["AI"]
hub = "AI/_index.md"
```

- **Names.** A server's tools show as `mcp__<server>__<tool>` (here `mcp__notes__read_note`). Server names use `a-z`, `0-9`, `_` and `-`, and no double `__`.
- **`read_tools`** never ask, and run in `plan` mode too.
- **`write_tools`**: not available in plan; ask in ask mode; in auto they run without asking only when every path is inside `free_write`, else ask; full runs them.
- **`always_ask_tools`** always ask, even in full mode.
- **Unlisted tools** count as writes with no path: they ask, and run only in full mode.
- **`path_args`** names the arguments that hold a vault-relative path. A write runs without asking only if every path-like argument (the `path_args` names, or names such as `path`, `file`, `dir`, `target`) is inside `free_write`. `free_write` lists folder prefixes, matched by whole path component (`AI` does not match `AIX`). A path with `..` or a leading `/` is outside.
- **Rule for `write_tools`:** List a tool in write_tools only if every path it writes is in an argument named in path_args (or an obvious path name); other tools always ask.
- **`allowed_tools`** (optional) limits which of the server's tools reach the model. Use it for servers with huge tool lists.
- **`enabled`** (default `true`), **`timeout_s`** (per request, default 30).
- **`hub`** (optional) is the entry note of your shared notes. When the server is ready, the model is told to read that note first, with the server's read tool, before it reads anything else. This line is sent even with `memory = "off"`.
- **`/mcp`** lists the servers and their state; `/mcp restart <name>` starts one again (not while a tool is running). Changes to `mcp.toml` take effect when LairZ starts.
- A server that fails to start or times out does not block the chat: its tools are left out and `/mcp` shows why. MCP servers are stopped when LairZ quits, including when its terminal closes (SIGHUP/SIGTERM). After a hard kill (SIGKILL) a server stops when its input closes, if it follows the MCP spec.

## Keys

| where | key | action |
|-------|-----|--------|
| menu | `↑↓` `j k` · `⏎` `1`-`9` | move · open chat |
| | `x` · `R` | start/stop · restart server |
| | `s` · `p` · `t` · `?` · `q` | settings · profiles · stats · keys · quit |
| chat | `⏎` · `/` | send · command popup |
| | `Shift-Tab` · `Ctrl-O` | next permission mode · show thinking + tool output |
| | `1` `2` `3` `4` · `esc` | approval popup: allow once · for this task · for this chat · no (esc = no) |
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
| `lairz: command not found` | add `~/.local/bin` to your PATH. bash/zsh on Linux: `echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.profile`; macOS (zsh): the same into `~/.zprofile`; fish: `fish_add_path ~/.local/bin`. Then open a new terminal |
| `llama-server: command not found` | llama.cpp is not installed or not in PATH: see [Get llama.cpp](#run-a-model). In a systemd unit or launchd plist, write the **full path** to `llama-server` (`which llama-server` shows it) |
| `x` does nothing / server won't start (Linux) | `systemctl --user status llama-server.service` and `journalctl --user -u llama-server.service` show why. Check the `unit` name in `models.toml` |
| server won't start (macOS) | read `/tmp/com.lairz.llama-server.log`. Check the plist paths are full paths (no `~`) and the file name matches its `Label` |
| no GPU numbers in stats (AMD / Intel GPU on Linux) | GPU stats on Linux come from `nvidia-smi`, so only NVIDIA cards show them. CPU, RAM and chat work the same |
| GPU numbers missing on a Mac | Apple GPU load comes from `ioreg`; some Macs don't report it. On Apple Silicon there is no separate VRAM (memory is shared with RAM). No CPU temperature on macOS. Mac support is new and not yet tested on real hardware |
| `lairz update`: `source checkout not found` | the checkout is not in `~/tools/lairz`: set `LAIRZ_SRC=/path/to/checkout` (Nix: use `nix profile upgrade lairz`) |
| `lairz update`: `git merge failed` | you changed files in the checkout: `git -C ~/tools/lairz status`, keep or undo your changes, then try again |
| `lairz update`: `cargo build --release failed` or `cargo` not found | open a new terminal (rustup adds `~/.cargo/bin` to PATH), or run `. ~/.cargo/env` first |
| clone fails: `Permission denied (publickey)` | the repo is private: add your SSH key to a GitHub account with access ([Getting the source](#getting-the-source)) |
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
| `~/.local/share/lairz/skill-repos/` | git skill repos added from the Skills page |
| `~/.local/share/lairz/skills-trash/` | deleted skills |
| `~/.config/lairz/memory.md` | global memory (one `- fact` per line) |
| `~/.config/lairz/profiles/<name>/memory.md` | that profile's memory |
| `~/.local/share/lairz/exports/` | `/export` files |
| `~/.local/bin/lairz` | the program (`$LAIRZ_BIN` to change) |
| `~/.local/bin/<command>` | your launch command from setup (a link to `lairz`) |
| `~/.config/systemd/user/<unit>.d/lairz.conf` | Linux: a model's *context* / *threads* for its server |
| `~/Library/LaunchAgents/<label>.plist` | macOS: your server agent (LairZ edits its `ProgramArguments`) |
| `~/.local/share/lairz/launchd/` | macOS: the plist's original arguments, put back when you clear *context* / *threads* |

Environment: `LAIRZ_SRC` (source checkout for `lairz update`), `LAIRZ_BIN` (where it installs).

## Updating

`lairz update` pulls, rebuilds and reinstalls. On start LairZ quietly checks the repo (with your own git/SSH access, so it works with the private repo) and offers an update popup when a newer version exists: `u` update now, `n` skip that version, `esc` later (`U` in the menu reopens it). Turn it off in settings → *update check*. Nix: `nix profile upgrade lairz`.

| installed with | update command |
|----------------|----------------|
| `install.sh` (every Linux distro, macOS) | `lairz update` |
| Nix profile | `nix profile upgrade lairz` |
| NixOS / home-manager flake input | `nix flake update lairz`, then rebuild your system / home |
| by hand | `git -C ~/tools/lairz pull`, then the two [By hand](#by-hand) commands again |

What `lairz update` does: `git fetch` + fast-forward to `origin/main` in your checkout, `cargo build --release --locked`, then copies the new binary to `~/.local/bin/lairz` (or `$LAIRZ_BIN`). If `Cargo.lock` is out of date, it retries once without `--locked` and prints `⚠ Cargo.lock was out of date: built without --locked`; that retry can change `Cargo.lock` in your checkout. If both builds fail, it says the source is at one version but the installed binary is still the old one. Your settings, profiles, models and history are not touched. It needs the same GitHub access as the first clone, and `cargo` in your PATH.

Running `./install.sh` again also works: it rebuilds from the checkout it sits in.

## Uninstall

LairZ only puts files in the places below. It never creates systemd units or launchd plists; you copied those yourself, so remove them only if you want them gone.

**1. The program** (all systems that used `install.sh`):

```sh
rm ~/.local/bin/lairz
```

**2. The launch command** from setup (a link in `~/.local/bin` to `lairz`). It is `lairz` itself unless you picked another name. List the links that point to LairZ, then remove the one you made:

```sh
find ~/.local/bin -maxdepth 1 -type l -lname '*lairz'   # shows e.g. ~/.local/bin/lair
rm ~/.local/bin/lair                                     # your name here
```

If you upgraded from Zoko57, there is also `~/.local/bin/zoko` (a link kept so the old command still works): `rm ~/.local/bin/zoko`.

**3. Your settings and data** (profiles, `models.toml`, memory, skills, token history, exports). This deletes them for good:

```sh
rm -r ~/.config/lairz ~/.local/share/lairz
```

Upgraded from Zoko57? The old folders `~/.config/zoko57` and `~/.local/share/zoko57` were kept; remove them too if you like.

**4. Server settings LairZ wrote**

- **Linux:** for each model with a `unit` and a *context* / *threads* setting, LairZ wrote `~/.config/systemd/user/<unit>.d/lairz.conf`. Remove it and reload:

  ```sh
  rm ~/.config/systemd/user/llama-server.service.d/lairz.conf   # your unit name here
  systemctl --user daemon-reload
  ```

  To remove the unit you copied as well: `systemctl --user disable --now llama-server.service`, then `rm ~/.config/systemd/user/llama-server.service`.

- **macOS:** LairZ writes *context* / *threads* straight into the plist's `ProgramArguments`. Before you uninstall, clear both settings for that model in LairZ: it puts the original arguments back (they are saved in `~/.local/share/lairz/launchd/`). To remove the agent completely:

  ```sh
  launchctl bootout gui/$(id -u)/com.lairz.llama-server
  rm ~/Library/LaunchAgents/com.lairz.llama-server.plist
  ```

**5. The source and build** (optional): `rm -r ~/tools/lairz`. Rust from rustup stays in `~/.cargo` and `~/.rustup`; remove it with `rustup self uninstall` only if nothing else needs it.

**Nix:** `nix profile remove lairz`, or take it out of your flake config and rebuild. Steps 3 and 4 still apply.

## For developers

- Versions have four levels, `MAJOR.FEATURE.CHANGE.FIX`, kept in `VERSION`; `scripts/bump.sh 1.8.0.1` updates every place. One clear commit per version, with a *Potential issues* note.
- `cargo test` runs the unit tests (they use a throw-away config folder, never yours).
- CI (`.github/workflows/ci.yml`) runs `install.sh` on Arch, Fedora, Debian, Ubuntu and openSUSE, a Nix build, the tests, and build + tests + install on macOS (Apple Silicon and Intel).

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
  launchd.rs   macOS: launchd agents (start/stop, ctx/threads in the plist)
  macos.rs     macOS: CPU/RAM/GPU/process probes (Mach, vm_stat, ps, ioreg)
  config.rs    global settings        paths.rs   folders
  update.rs    update check           backend.rs / chat.rs  transformers path
examples/      models.toml, llama-server.service, com.lairz.llama-server.plist
install.sh     installer              flake.nix  Nix package
```

## Credits

Inspired by [Hermes Agent](https://github.com/NousResearch/hermes-agent) (Nous Research, MIT): forgiving edits, argument repair, the step budget and the skill rule follow its ideas, written anew for LairZ. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
