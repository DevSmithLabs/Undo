#!/bin/sh
# Installs Putback for the current user. No root needed.
#
#   curl -fsSL https://raw.githubusercontent.com/DevSmithLabs/putback/main/install.sh | sh
#
# What it changes, and nothing else:
#   ~/.local/bin/putback                     the engine
#   ~/.local/share/putback/shell/            the zsh and bash hooks
#   ~/.local/share/putback/uninstall.sh      so you can remove Putback later
#   one line at the end of ~/.zshrc, and of ~/.bashrc if you use bash
#   (~/.bash_profile on macOS): shown to you first, and added only if you say yes
#
# (~/.local/share is $XDG_DATA_HOME if you set it, and ~/.zshrc is
# $ZDOTDIR/.zshrc if you set that.)
#
# Options:
#   --yes            add the lines to your shell's startup files without asking
#   --no-modify-rc   never touch those files; print the lines for you to add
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
  --yes            add the lines to your shell's startup files without asking
  --no-modify-rc   never touch those files; print the lines for you to add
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

# The same for bash. `.` instead of `source`, as bash prefers neither.
bash_init=$shell_dir/init.bash
case $bash_init in
  "$HOME"/*) bash_init_ref="\"\$HOME${bash_init#"$HOME"}\"" ;;
  *) bash_init_ref=$(sq "$bash_init") ;;
esac
bash_line="[ -f $bash_init_ref ] && . $bash_init_ref $MARK"

# ---------- checks ----------

if [ "$(id -u)" = 0 ]; then
  warn "you are running as root. Putback installs for one user and does not need sudo."
fi

if [ -e "$bin" ] && [ ! -f "$receipt" ]; then
  die "$bin already exists and was not installed by this installer. Move it away, then run this again."
fi

tmp=$(mktemp -d 2>/dev/null || mktemp -d -t putback-install)
trap 'rm -rf "$tmp"' EXIT INT TERM

# ---------- get the engine and the hooks ----------

# A download that can't connect, or gets no data for this many seconds, is
# tried again, up to 3 times in all. A slow download that keeps moving is
# never cut off. Tests set PUTBACK_DOWNLOAD_TIMEOUT to keep this short.
timeout=${PUTBACK_DOWNLOAD_TIMEOUT:-20}
case $timeout in '' | *[!0-9]* | 0) die "PUTBACK_DOWNLOAD_TIMEOUT must be a whole number of seconds." ;; esac

download() {
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --connect-timeout "$timeout" --speed-limit 1 --speed-time "$timeout" \
      --retry 2 --retry-delay 1 "$1" -o "$2"
  elif command -v wget >/dev/null 2>&1; then
    # BusyBox wget (Alpine) has -T but can't retry, so the loop does that.
    for try in 1 2 3; do
      wget -q -T "$timeout" -O "$2" "$1" && return 0
      [ "$try" = 3 ] || sleep 1
    done
    return 1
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
  cp "$src/target/release/putback" "$src/shell/putback.zsh" "$src/shell/putback.bash" "$src/uninstall.sh" "$tmp/files/"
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
    die "the download failed or stalled, even after 3 tries. Check your internet connection and run the installer again. Nothing was installed."
  download "$DOWNLOAD_URL/$asset.sha256" "$tmp/$asset.sha256" ||
    die "the checksum download failed or stalled, even after 3 tries. Check your internet connection and run the installer again. Nothing was installed."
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

# ---------- which shells to set up ----------

# zsh: if it's installed, or already set up.
zsh_on=0
if command -v zsh >/dev/null 2>&1 || [ -e "$rc" ]; then zsh_on=1; fi

# bash: if its startup file already exists, or bash is your shell. Releases
# before 0.2.0 have no bash hook, so then we set up zsh only.
# A Linux terminal reads ~/.bashrc. A macOS terminal starts a login shell,
# which reads ~/.bash_profile instead.
bash_on=0
bash_note=''
case $(uname -s) in
  Darwin) bash_rc=$HOME/.bash_profile ;;
  *) bash_rc=$HOME/.bashrc ;;
esac
if [ -f "$tmp/files/putback.bash" ]; then
  case ${SHELL:-} in */bash) bash_is_shell=1 ;; *) bash_is_shell=0 ;; esac
  if [ -e "$bash_rc" ] || [ "$bash_is_shell" = 1 ]; then bash_on=1; fi
  # A new ~/.bash_profile would stop bash reading ~/.bash_login or ~/.profile.
  if [ "$bash_on" = 1 ] && [ ! -e "$bash_rc" ] && { [ -e "$HOME/.bash_login" ] || [ -e "$HOME/.profile" ]; }; then
    bash_on=0
    bash_note="To use Putback in bash, add this line to the file your bash reads when it starts (~/.bash_login or ~/.profile):"
  fi
fi

if [ "$zsh_on" = 0 ] && [ "$bash_on" = 0 ] && [ -z "$bash_note" ]; then
  warn "Putback works in zsh and bash, and found neither set up here. It will do nothing until you use one of them."
fi

# ---------- install the files ----------

mkdir -p "$bin_dir" "$shell_dir"
chmod 700 "$data"

# Copy next to the target, then rename, so a running `putback` never sees half a file.
cp "$tmp/files/putback" "$bin.new" && chmod 755 "$bin.new" && mv -f "$bin.new" "$bin"
cp "$tmp/files/putback.zsh" "$shell_dir/putback.zsh"
if [ -f "$tmp/files/putback.bash" ]; then
  cp "$tmp/files/putback.bash" "$shell_dir/putback.bash"
  {
    say "# Written by the Putback installer. $(tilde "$bash_rc") loads this file."
    say "# To remove Putback: sh $(tilde "$data/uninstall.sh")"
    say "# Only terminals you type in: scripts keep the plain rm, mv and cp."
    say 'case $- in *i*) ;; *) return 0 ;; esac'
    say "PUTBACK_BIN=$(sq "$bin")"
    say "case \":\$PATH:\" in *:$(sq "$bin_dir"):*) ;; *) PATH=\$PATH:$(sq "$bin_dir") ;; esac"
    say ". $(sq "$shell_dir/putback.bash")"
  } >"$bash_init"
fi

{
  say "# Written by the Putback installer. ~/.zshrc loads this file."
  say "# To remove Putback: sh $(tilde "$data/uninstall.sh")"
  say "PUTBACK_BIN=$(sq "$bin")"
  say "[[ \":\$PATH:\" == *:$(sq "$bin_dir"):* ]] || path+=($(sq "$bin_dir"))"
  say "source $(sq "$shell_dir/putback.zsh")"
} >"$init"

cp "$tmp/files/uninstall.sh" "$data/uninstall.sh"

# What the uninstaller needs to undo. rc and line are always written, so
# uninstallers from before 0.2.0 can still read this.
{
  say "bin=$bin"
  say "rc=$rc"
  say "line=$line"
  [ "$zsh_on" = 1 ] || say "zsh=off"
  if [ "$bash_on" = 1 ]; then
    say "bash_rc=$bash_rc"
    say "bash_line=$bash_line"
  fi
} >"$receipt"

say "Installed the engine to $(tilde "$bin")"
if [ -f "$shell_dir/putback.bash" ]; then
  say "Installed the zsh and bash hooks to $(tilde "$shell_dir")"
else
  say "Installed the zsh hooks to $(tilde "$shell_dir")"
fi

# ---------- one line in each shell's startup file ----------

# The shells to set up, and each one's file and line.
targets=''
[ "$zsh_on" = 1 ] && targets="$targets zsh"
[ "$bash_on" = 1 ] && targets="$targets bash"
file_of() { if [ "$1" = zsh ]; then say "$rc"; else say "$bash_rc"; fi; }
line_of() { if [ "$1" = zsh ]; then say "$line"; else say "$bash_line"; fi; }

line_present() { [ -f "$1" ] && grep -qxF -- "$2" "$1"; }

add_line() {
  # Start on a new line if the file doesn't end with one. `>>` keeps
  # the file's permissions and writes through a symlink, as dotfile tools expect.
  if [ -s "$1" ] && [ "$(tail -c 1 "$1" | od -An -c | tr -d ' ')" != '\n' ]; then
    printf '\n' >>"$1"
  fi
  printf '%s\n' "$2" >>"$1"
}

print_manual() {
  say ""
  say "To turn Putback on, add this line to $1 yourself:"
  say ""
  say "  $2"
}

# Which files still need their line.
pending=''
for t in $targets; do
  if line_present "$(file_of "$t")" "$(line_of "$t")"; then
    say "Your $(file_of "$t") already loads Putback. Nothing to change there."
  else
    pending="$pending $t"
  fi
done
set -- $pending

if [ $# = 0 ]; then
  :
elif [ "$modify_rc" = never ]; then
  for t in $pending; do print_manual "$(file_of "$t")" "$(line_of "$t")"; done
else
  say ""
  if [ $# = 1 ]; then
    say "To turn Putback on, this line will be added to the end of $(file_of "$1"):"
    say ""
    say "  $(line_of "$1")"
    it=it
  else
    say "To turn Putback on, these lines will be added:"
    for t in $pending; do
      say ""
      say "  to the end of $(file_of "$t"):"
      say "  $(line_of "$t")"
    done
    it=them
  fi
  say ""
  if [ "$answer_yes" = 1 ]; then
    for t in $pending; do add_line "$(file_of "$t")" "$(line_of "$t")"; done
    say "Added $it."
  else
    # Under `curl | sh`, stdin is the script itself, so ask on the terminal.
    # Tests set PUTBACK_INSTALL_TTY to a file holding the answer.
    tty=${PUTBACK_INSTALL_TTY:-/dev/tty}
    # Try opening it in a subshell first: in dash, a failed redirect on
    # `exec` would end the whole script.
    if (: <"$tty") 2>/dev/null; then
      printf 'Add %s? [Y/n] ' "$it"
      reply=''
      IFS= read -r reply <"$tty" || reply=n
      case $reply in
        '' | [Yy] | [Yy][Ee][Ss])
          for t in $pending; do add_line "$(file_of "$t")" "$(line_of "$t")"; done
          say "Added $it."
          ;;
        *)
          for t in $pending; do
            say "Left $(file_of "$t") alone."
            print_manual "$(file_of "$t")" "$(line_of "$t")"
          done
          ;;
      esac
    else
      for t in $pending; do
        say "No terminal to ask on, so $(file_of "$t") was left alone. Run again with --yes to add it."
        print_manual "$(file_of "$t")" "$(line_of "$t")"
      done
    fi
  fi
fi

if [ -n "$bash_note" ]; then
  say ""
  say "$bash_note"
  say ""
  say "  $bash_line"
fi

# Done if at least one shell now loads Putback.
loaded=0
for t in $targets; do line_present "$(file_of "$t")" "$(line_of "$t")" && loaded=1; done

if [ "$loaded" = 1 ]; then
  say ""
  say "Done. Open a new terminal, then try it:"
  say ""
  say "  mkdir putback-test && rm -r putback-test && putback"
  say ""
  say "To remove Putback later: sh $(tilde "$data/uninstall.sh")"
fi
