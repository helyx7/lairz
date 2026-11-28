#!/usr/bin/env bash
# LairZ installer — builds from source and installs `lairz` for the current user.
#
# Works on Arch / CachyOS / Manjaro / EndeavourOS, Fedora / RHEL-likes,
# Debian / Ubuntu / Mint / Pop, openSUSE, Void, Alpine, Gentoo.
# On NixOS, use the flake instead (this script tells you how).
# macOS (Apple Silicon or Intel): Xcode Command Line Tools + Homebrew;
# llama.cpp comes from `brew install llama.cpp`.
#
# usage:  ./install.sh [--no-deps] [--dry-run] [--prefix DIR] [--src DIR]
#   --no-deps   do not install system packages (you have rust + git + a C compiler)
#   --dry-run   print what would run, change nothing
#   --prefix    install dir for the binary (default: ~/.local/bin)
#   --src       where to clone the source if not run from a checkout (default: ~/tools/lairz)
# env: LAIRZ_REPO  git URL to clone (default: git@github.com:helyx7/lairz.git)
#      LAIRZ_ALLOW_ROOT=1  allow running as root (CI containers only)
set -euo pipefail

MIN_RUST="1.88"   # highest MSRV among dependencies (Cargo.lock)
PREFIX="${HOME}/.local/bin"
SRC_DEFAULT="${HOME}/tools/lairz"
REPO="${LAIRZ_REPO:-git@github.com:helyx7/lairz.git}"
DEPS=1
DRY=0
SRC=""

red()  { printf '\033[1;31m%s\033[0m\n' "$*"; }
dim()  { printf '\033[2m%s\033[0m\n' "$*"; }
ok()   { printf '\033[1;32m✓ %s\033[0m\n' "$*"; }
warn() { printf '\033[1;33m! %s\033[0m\n' "$*" >&2; }
die()  { printf '\033[1;31m✗ %s\033[0m\n' "$*" >&2; exit 1; }
run()  { dim "▶ $*"; [ "$DRY" = 1 ] || "$@"; }
have() { command -v "$1" >/dev/null 2>&1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --no-deps) DEPS=0 ;;
    --dry-run) DRY=1 ;;
    --prefix)  PREFIX="${2:?--prefix needs a dir}"; shift ;;
    --src)     SRC="${2:?--src needs a dir}"; shift ;;
    -h|--help) sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option: $1 (see --help)" ;;
  esac
  shift
done

if [ "$(id -u)" = 0 ] && [ "${LAIRZ_ALLOW_ROOT:-0}" != 1 ]; then
  die "run as your normal user (sudo is used only for packages)"
fi
red "LairZ installer"

# ---- distro detection ------------------------------------------------------
ID="unknown"; ID_LIKE=""
OS_RELEASE="${LAIRZ_OS_RELEASE:-/etc/os-release}"   # override only for testing
UNAME="${LAIRZ_UNAME:-$(uname -s)}"                   # override only for testing
if [ "$UNAME" = Darwin ]; then
  ID="macos"; PRETTY_NAME="macOS $(sw_vers -productVersion 2>/dev/null || true) ($(uname -m))"
elif [ -r "$OS_RELEASE" ]; then
  # shellcheck disable=SC1090
  . "$OS_RELEASE"
fi
family="unknown"
for id in ${ID:-} ${ID_LIKE:-}; do
  case "$id" in
    macos)                                   family=macos ;;
    nixos)                                  family=nix ;;
    arch|cachyos|manjaro|endeavouros|garuda) family=arch ;;
    fedora|rhel|centos|rocky|almalinux|nobara) family=fedora ;;
    debian|ubuntu|linuxmint|pop|elementary|zorin|kali) family=debian ;;
    opensuse*|suse|sles)                     family=suse ;;
    void)                                    family=void ;;
    alpine)                                  family=alpine ;;
    gentoo)                                  family=gentoo ;;
  esac
  [ "$family" != unknown ] && break
done
dim "distro: ${PRETTY_NAME:-$ID} → ${family}"

if [ "$family" = nix ] || { [ -z "${LAIRZ_OS_RELEASE:-}" ] && [ -e /etc/NIXOS ]; }; then
  cat <<'EOF'
NixOS detected — install with the flake instead:

  nix profile install git+ssh://git@github.com/helyx7/lairz      # install
  nix run git+ssh://git@github.com/helyx7/lairz                  # just run it

or from a checkout:  nix profile install .   /   nix develop  (dev shell)
or in configuration.nix / home-manager: add the flake input and use
  inputs.lairz.packages.${pkgs.system}.default
EOF
  exit 0
fi

# ---- system packages -------------------------------------------------------
SUDO=""; CAN_PKG=1
if [ "$(id -u)" != 0 ]; then
  if have sudo; then SUDO="sudo"; elif have doas; then SUDO="doas"; else CAN_PKG=0; fi
fi

install_pkgs() {
  case "$family" in
    arch)   run $SUDO pacman -S --needed --noconfirm rust git base-devel ;;
    fedora) run $SUDO dnf install -y rust cargo git gcc ;;
    debian) run $SUDO apt-get update
            # distro rustc is usually older than MIN_RUST, so rust comes from rustup below
            run $SUDO apt-get install -y git build-essential curl ca-certificates ;;
    suse)   run $SUDO zypper --non-interactive install rust cargo git gcc ;;
    void)   run $SUDO xbps-install -Sy rust cargo git gcc ;;
    alpine) run $SUDO apk add rust cargo git build-base curl ;;
    gentoo) run $SUDO emerge --noreplace dev-lang/rust-bin dev-vcs/git ;;
    macos)  : ;;  # git + clang: Xcode Command Line Tools (checked above); rust: rustup below
    *)      warn "unknown distro: install git and a C compiler yourself; rust comes from rustup" ;;
  esac
}

ver_ge() {
  if [ "$family" != macos ]; then
    [ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n1)" = "$2" ]
  else
    # older macOS sort has no -V: compare MAJOR.MINOR numerically
    local a="${1%%-*}" b="${2%%-*}" a1 a2 b1 b2
    a1="${a%%.*}"; a2="${a#*.}"; a2="${a2%%.*}"
    b1="${b%%.*}"; b2="${b#*.}"; b2="${b2%%.*}"
    [ "$a1" -gt "$b1" ] || { [ "$a1" -eq "$b1" ] && [ "$a2" -ge "$b2" ]; }
  fi
}
rust_ok() {
  have cargo && have rustc || return 1
  local v; v="$(rustc --version | cut -d' ' -f2)"
  ver_ge "$v" "$MIN_RUST"
}

# macOS: /usr/bin/git and cc exist even without the Command Line Tools (they
# only open the installer), so ask xcode-select whether they are really there
if [ "$family" = macos ] && ! xcode-select -p >/dev/null 2>&1; then
  if [ "$DEPS" = 1 ]; then run xcode-select --install || true; fi
  [ "$DRY" = 1 ] || die "install the Xcode Command Line Tools (xcode-select --install), then run this again"
fi

if [ "$DEPS" = 1 ]; then
  if rust_ok && have git && { have cc || have gcc || have clang; }; then
    ok "rust $(rustc --version | cut -d' ' -f2), git and a C compiler already present"
  else
    if [ "$CAN_PKG" = 1 ]; then install_pkgs; else warn "no sudo/doas: skipping system packages"; fi
  fi
fi

# rustup fallback: no cargo, or distro rust older than MIN_RUST
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
if ! rust_ok; then
  if have rustup; then
    run rustup toolchain install stable --profile minimal
    run rustup default stable
  else
    warn "rust >= $MIN_RUST not found; installing it for your user with rustup"
    have curl || die "need curl to fetch rustup (or install rust >= $MIN_RUST yourself)"
    if [ "$DRY" = 1 ]; then
      dim "▶ curl https://sh.rustup.rs | sh -s -- -y --profile minimal"
    else
      curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
    fi
  fi
  [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
  [ "$DRY" = 1 ] || rust_ok || die "rust >= $MIN_RUST still missing"
fi
have git || [ "$DRY" = 1 ] || die "git is missing"

# macOS: the model server comes from Homebrew (Metal build)
if [ "$family" = macos ] && [ "$DEPS" = 1 ]; then
  if have llama-server; then
    ok "llama.cpp already present ($(command -v llama-server))"
  elif have brew; then
    run brew install llama.cpp
  else
    warn "Homebrew not found: install it from https://brew.sh, then: brew install llama.cpp"
  fi
fi

# ---- source ----------------------------------------------------------------
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ -z "$SRC" ] && [ -f "$here/Cargo.toml" ] && grep -q '^name = "lairz"' "$here/Cargo.toml"; then
  SRC="$here"
  dim "source: $SRC (this checkout)"
else
  SRC="${SRC:-$SRC_DEFAULT}"
  if [ -d "$SRC/.git" ]; then
    run git -C "$SRC" pull --ff-only
  else
    run mkdir -p "$(dirname "$SRC")"
    run git clone "$REPO" "$SRC" || die "clone failed — private repo: check your SSH key / access (LAIRZ_REPO=...)"
  fi
fi

# ---- build + install -------------------------------------------------------
run cargo build --release --locked --manifest-path "$SRC/Cargo.toml"
run mkdir -p "$PREFIX"
run install -m 755 "$SRC/target/release/lairz" "$PREFIX/lairz"

if [ "$DRY" = 0 ]; then
  ok "installed $("$PREFIX/lairz" --version) → $PREFIX/lairz"
else
  ok "dry run finished (nothing changed)"
fi

case ":$PATH:" in
  *":$PREFIX:"*) ;;
  *) warn "$PREFIX is not in PATH. Add it:"
     if [ "$family" = macos ]; then
       echo "   zsh:       echo 'export PATH=\"$PREFIX:\$PATH\"' >> ~/.zprofile"
     else
       echo "   bash/zsh:  echo 'export PATH=\"$PREFIX:\$PATH\"' >> ~/.profile"
     fi
     echo "   fish:      fish_add_path $PREFIX" ;;
esac

# non-default locations: tell `lairz update` where things are
[ "$SRC" != "$SRC_DEFAULT" ] && [ "$SRC" != "$here" ] && dim "tip: export LAIRZ_SRC=$SRC  (for lairz update)"
[ "$PREFIX" != "$HOME/.local/bin" ] && dim "tip: export LAIRZ_BIN=$PREFIX/lairz  (for lairz update)"

cat <<'EOF'

Next:
  lairz                launch (first start opens the setup: name, theme, art, command)
  lairz setup          run the setup again
  lairz update         pull + rebuild + reinstall
Models: ~/.config/lairz/profiles/<profile>/models.toml (edit with m in the profile manager).
EOF
if [ "$family" = macos ]; then
  cat <<'EOF'
Chat needs a llama.cpp server (llama-server) per model, run as a launchd agent:
  ~/Library/LaunchAgents/<label>.plist (example: examples/com.lairz.llama-server.plist),
  then set unit = "<label>" for that model in models.toml.
EOF
else
  echo "Chat needs a llama.cpp server (llama-server) per model; GPU stats need nvidia-smi (optional)."
fi
