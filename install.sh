#!/bin/sh
# Installs Putback for the current user. No root needed.
#
#   curl -fsSL https://raw.githubusercontent.com/DevSmithLabs/putback/main/install.sh | sh
#
# What it changes, and nothing else:
#   ~/.local/bin/putback                     the engine
#   ~/.local/share/putback/shell/            the zsh hooks
#   ~/.local/share/putback/uninstall.sh      so you can remove Putback later
#   one line at the end of ~/.zshrc       shown to you first, and added only if you say yes
#
# (~/.local/share is $XDG_DATA_HOME if you set it, and ~/.zshrc is
# $ZDOTDIR/.zshrc if you set that.)
#
# Options:
#   --yes            add the line to ~/.zshrc without asking
#   --no-modify-rc   never touch ~/.zshrc; print the line for you to add
#   --from-source    build with cargo, from a clone of the repo:
#                      git clone https://github.com/DevSmithLabs/putback && sh putback/install.sh --from-source
#   --help           show this help
#
# To remove Putback:  sh ~/.local/share/putback/uninstall.sh

set -eu

REPO_URL=https://github.com/DevSmithLabs/putback
# Tests point this at a folder of fake releases.
DOWNLOAD_URL=${PUTBACK_DOWNLOAD_URL:-$REPO_URL/releases/latest/download}
MARK='# added by the Putback installer'

say() { printf '%s\n' "$*"; }
# Show a path with ~ instead of the home folder, so it's short and easy to copy.
tilde() { case $1 in "$HOME"/*) printf '~%s' "${1#"$HOME"}" ;; *) sq "$1" ;; esac; }
warn() { printf 'putback installer: %s\n' "$*" >&2; }
die() {
  warn "$*"
  exit 1
}

# Quote a value for zsh/sh using single quotes.
sq() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

usage() {
  cat <<'HELP'
Installs Putback for the current user. No root needed.

  curl -fsSL https://raw.githubusercontent.com/DevSmithLabs/putback/main/install.sh | sh

Options:
  --yes            add the line to ~/.zshrc without asking
  --no-modify-rc   never touch ~/.zshrc; print the line for you to add
  --from-source    build with cargo, from a clone of the repo
  --help           show this help

To remove Putback:  sh ~/.local/share/putback/uninstall.sh
HELP
}

# ---------- options ----------

answer_yes=0
modify_rc=ask
from_source=0
for arg in "$@"; do
  case $arg in
    --yes | -y) answer_yes=1 ;;
    --no-modify-rc) modify_rc=never ;;
    --from-source) from_source=1 ;;
    --help | -h)
      usage
      exit 0
      ;;
    *) die "unknown option '$arg'. Run with --help to see the options." ;;
  esac
done

# ---------- where things go ----------

[ -n "${HOME:-}" ] || die "HOME is not set."
case ${XDG_DATA_HOME:-} in
  /*) data=$XDG_DATA_HOME/putback ;;
  *) data=$HOME/.local/share/putback ;;
esac
bin_dir=$HOME/.local/bin
bin=$bin_dir/putback
shell_dir=$data/shell
receipt=$data/install-receipt
rc=${ZDOTDIR:-$HOME}/.zshrc

# The line for ~/.zshrc. It checks the file exists, so a half-removed Putback
# never breaks the shell.
init=$shell_dir/init.zsh
case $init in
  "$HOME"/*) init_ref="\"\$HOME${init#"$HOME"}\"" ;;
  *) init_ref=$(sq "$init") ;;
esac
line="[ -f $init_ref ] && source $init_ref $MARK"

# ---------- checks ----------

if [ "$(id -u)" = 0 ]; then
  warn "you are running as root. Putback installs for one user and does not need sudo."
fi

if [ -e "$bin" ] && [ ! -f "$receipt" ]; then
  die "$bin already exists and was not installed by this installer. Move it away, then run this again."
fi

command -v zsh >/dev/null 2>&1 ||
  warn "zsh is not installed. Putback only works in zsh for now, so it will do nothing until you use zsh."

tmp=$(mktemp -d 2>/dev/null || mktemp -d -t putback-install)
trap 'rm -rf "$tmp"' EXIT INT TERM

# ---------- get the engine and the hooks ----------

download() {
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$1" -o "$2"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$2" "$1"
  else
    die "please install curl or wget first."
  fi
}

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d' ' -f1
  else
    die "can't check the download: neither sha256sum nor shasum is installed."
  fi
}

if [ "$from_source" = 1 ]; then
  src=$(cd "$(dirname "$0")" && pwd)
  [ -f "$src/Cargo.toml" ] && [ -f "$src/shell/putback.zsh" ] ||
    die "--from-source needs to run from a clone of $REPO_URL."
  command -v cargo >/dev/null 2>&1 || die "--from-source needs Rust. Get it from https://rustup.rs"
  say "Building Putback with cargo..."
  cargo build --release --locked --quiet --manifest-path "$src/Cargo.toml" ||
    die "the build failed. Nothing was installed."
  mkdir "$tmp/files"
  cp "$src/target/release/putback" "$src/shell/putback.zsh" "$src/uninstall.sh" "$tmp/files/"
else
  os=$(uname -s)
  arch=$(uname -m)
  case $os in
    Linux) os=unknown-linux-musl ;;
    Darwin) os=apple-darwin ;;
    *) die "Putback runs on Linux and macOS, not $os." ;;
  esac
  case $arch in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) die "there is no download for $arch yet. Try --from-source." ;;
  esac
  asset=putback-$arch-$os.tar.gz

  say "Downloading $asset..."
  download "$DOWNLOAD_URL/$asset" "$tmp/$asset" ||
    die "the download failed. Nothing was installed."
  download "$DOWNLOAD_URL/$asset.sha256" "$tmp/$asset.sha256" ||
    die "the checksum download failed. Nothing was installed."
  want=$(cut -d' ' -f1 <"$tmp/$asset.sha256")
  got=$(sha256 "$tmp/$asset")
  [ -n "$want" ] && [ "$want" = "$got" ] ||
    die "the download is damaged or was changed (checksum mismatch). Nothing was installed."

  mkdir "$tmp/files"
  tar -xzf "$tmp/$asset" -C "$tmp/files" || die "could not unpack $asset. Nothing was installed."
fi

[ -f "$tmp/files/putback" ] && [ -f "$tmp/files/putback.zsh" ] && [ -f "$tmp/files/uninstall.sh" ] ||
  die "the download is missing files. Nothing was installed."
chmod 755 "$tmp/files/putback"
"$tmp/files/putback" --version >/dev/null 2>&1 ||
  die "the downloaded engine doesn't run on this computer. Nothing was installed."

# ---------- install the files ----------

mkdir -p "$bin_dir" "$shell_dir"
chmod 700 "$data"

# Copy next to the target, then rename, so a running `putback` never sees half a file.
cp "$tmp/files/putback" "$bin.new" && chmod 755 "$bin.new" && mv -f "$bin.new" "$bin"
cp "$tmp/files/putback.zsh" "$shell_dir/putback.zsh"

{
  say "# Written by the Putback installer. ~/.zshrc loads this file."
  say "# To remove Putback: sh $(tilde "$data/uninstall.sh")"
  say "PUTBACK_BIN=$(sq "$bin")"
  say "[[ \":\$PATH:\" == *:$(sq "$bin_dir"):* ]] || path+=($(sq "$bin_dir"))"
  say "source $(sq "$shell_dir/putback.zsh")"
} >"$init"

cp "$tmp/files/uninstall.sh" "$data/uninstall.sh"

{
  say "bin=$bin"
  say "rc=$rc"
  say "line=$line"
} >"$receipt"

say "Installed the engine to $(tilde "$bin")"
say "Installed the zsh hooks to $(tilde "$shell_dir")"

# ---------- the one line in ~/.zshrc ----------

line_present() { [ -f "$rc" ] && grep -qxF -- "$line" "$rc"; }

add_line() {
  # Start on a new line if the file doesn't end with one. `>>` keeps
  # the file's permissions and writes through a symlink, as dotfile tools expect.
  if [ -s "$rc" ] && [ "$(tail -c 1 "$rc" | od -An -c | tr -d ' ')" != '\n' ]; then
    printf '\n' >>"$rc"
  fi
  printf '%s\n' "$line" >>"$rc"
}

print_manual() {
  say ""
  say "To turn Putback on, add this line to $rc yourself:"
  say ""
  say "  $line"
}

if line_present; then
  say "Your $rc already loads Putback. Nothing to change there."
elif [ "$modify_rc" = never ]; then
  print_manual
else
  say ""
  say "To turn Putback on, this line will be added to the end of $rc:"
  say ""
  say "  $line"
  say ""
  if [ "$answer_yes" = 1 ]; then
    add_line
    say "Added it."
  else
    # Under `curl | sh`, stdin is the script itself, so ask on the terminal.
    # Tests set PUTBACK_INSTALL_TTY to a file holding the answer.
    tty=${PUTBACK_INSTALL_TTY:-/dev/tty}
    # Try opening it in a subshell first: in dash, a failed redirect on
    # `exec` would end the whole script.
    if (: <"$tty") 2>/dev/null; then
      printf 'Add it? [Y/n] '
      reply=''
      IFS= read -r reply <"$tty" || reply=n
      case $reply in
        '' | [Yy] | [Yy][Ee][Ss])
          add_line
          say "Added it."
          ;;
        *)
          say "Left $rc alone."
          print_manual
          ;;
      esac
    else
      say "No terminal to ask on, so $rc was left alone. Run again with --yes to add it."
      print_manual
    fi
  fi
fi

if line_present; then
  say ""
  say "Done. Open a new terminal, then try it:"
  say ""
  say "  mkdir putback-test && rm -r putback-test && putback"
  say ""
  say "To remove Putback later: sh $(tilde "$data/uninstall.sh")"
fi
