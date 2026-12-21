#!/bin/sh
# Removes Putback. Run:  sh ~/.local/share/putback/uninstall.sh
#
# Removes exactly what the installer added:
#   the one line it added to ~/.zshrc, and to ~/.bashrc or ~/.bash_profile
#   (and no other line)
#   ~/.local/bin/putback, and the hooks in ~/.local/share/putback/shell/
#
# Your saved copies (files Putback can still bring back) are kept unless you
# say yes, or pass --purge.
#
# Options:
#   --yes     don't ask; keep the saved copies
#   --purge   also delete every saved copy, without asking
#   --help    show this help

set -eu

say() { printf '%s\n' "$*"; }
warn() { printf 'putback uninstaller: %s\n' "$*" >&2; }
die() {
  warn "$*"
  exit 1
}

answer_yes=0
purge=ask
for arg in "$@"; do
  case $arg in
    --yes | -y) answer_yes=1 ;;
    --purge) purge=yes ;;
    --help | -h)
      sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *) die "unknown option '$arg'. Run with --help to see the options." ;;
  esac
done

[ -n "${HOME:-}" ] || die "HOME is not set."
case ${XDG_DATA_HOME:-} in
  /*) data=$XDG_DATA_HOME/putback ;;
  *) data=$HOME/.local/share/putback ;;
esac
receipt=$data/install-receipt

# The receipt says exactly what the installer did. Without it, we can't be
# sure which files are ours, so we stop rather than guess.
[ -f "$receipt" ] || die "Putback doesn't seem to be installed here (no $receipt)."
bin=$(sed -n 's/^bin=//p' "$receipt")
rc=$(sed -n 's/^rc=//p' "$receipt")
line=$(sed -n 's/^line=//p' "$receipt")
zsh=$(sed -n 's/^zsh=//p' "$receipt")
bash_rc=$(sed -n 's/^bash_rc=//p' "$receipt")
bash_line=$(sed -n 's/^bash_line=//p' "$receipt")
[ -n "$bin" ] && [ -n "$rc" ] && [ -n "$line" ] || die "$receipt is damaged. Nothing was removed."

ask() {
  if [ "$answer_yes" = 1 ]; then
    return 1
  fi
  # Tests set PUTBACK_INSTALL_TTY to a file holding the answer.
  tty=${PUTBACK_INSTALL_TTY:-/dev/tty}
  (: <"$tty") 2>/dev/null || return 1
  printf '%s [y/N] ' "$1"
  reply=''
  IFS= read -r reply <"$tty" || reply=n
  case $reply in [Yy] | [Yy][Ee][Ss]) return 0 ;; *) return 1 ;; esac
}

# ---------- 1. saved copies: kept unless the user says otherwise ----------

# Each saved action is a folder; `last-cleanup` is just a timestamp file.
saved_actions() { find "$data/actions" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | head -n 1; }

if [ -n "$(saved_actions)" ]; then
  if [ "$purge" = ask ]; then
    say "Putback still has saved copies in $data/actions."
    say "They're the only way to get back files you removed with rm, mv or cp."
    if ask "Delete them too?"; then purge=yes; else purge=no; fi
  fi
  if [ "$purge" = yes ]; then
    if [ -x "$bin" ] && "$bin" purge --yes; then
      :
    else
      warn "could not delete the saved copies. They are still in $data/actions"
    fi
  else
    say "Kept the saved copies in $data/actions. Delete that folder when you no longer need them."
  fi
fi

# ---------- 2. our line in each startup file, and only that line ----------

# remove_line <file> <line>
remove_line() {
  if [ -f "$1" ] && grep -qxF -- "$2" "$1"; then
    cp -p "$1" "$1.putback-backup"
    tmp=$(mktemp "${TMPDIR:-/tmp}/putback-rc.XXXXXX")
    grep -vxF -- "$2" "$1" >"$tmp" || true
    # Write the contents back in place: this keeps the file's permissions,
    # and writes through a symlink rather than replacing it.
    cat "$tmp" >"$1"
    rm -f "$tmp"
    rm -f "$1.putback-backup"
    say "Removed the Putback line from $1"
  else
    say "Didn't find the Putback line in $1, so it was left alone."
    say "If you changed that line, remove it yourself. It looked like this:"
    say "  $2"
  fi
}

# zsh=off means the installer didn't set up zsh; receipts from before 0.2.0
# don't say, and always set it up.
[ "$zsh" = off ] || remove_line "$rc" "$line"
if [ -n "$bash_rc" ] && [ -n "$bash_line" ]; then remove_line "$bash_rc" "$bash_line"; fi

# ---------- 3. the files the installer added ----------

rm -f "$bin"
rm -rf "$data/shell"
rm -f "$receipt"
say "Removed $bin and the shell hooks."

rm -f "$data/uninstall.sh"
# Remove the folder only if nothing is left in it.
if [ -d "$data/actions" ] && [ -z "$(saved_actions)" ]; then
  rm -f "$data/actions/last-cleanup"
  rmdir "$data/actions" 2>/dev/null || true
fi
rmdir "$data" 2>/dev/null || true

say ""
say "Putback is uninstalled. Open a new terminal so rm, mv and cp are plain again."
