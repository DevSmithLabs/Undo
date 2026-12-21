# putback.bash: the bash hooks for Putback. They wrap rm, mv and cp.
#
# Load it from ~/.bashrc (or ~/.bash_profile on macOS) with:
#   source /path/to/putback.bash
# (The installer will add that line for you, after asking.)
#
# It does exactly what putback.zsh does, following the shared agreement in
# mannietech.md:
#   1. Before: ask the engine to save the files the command is about to change.
#              The engine prints an action ID, or nothing if it saved nothing.
#   2. Run:    run the real command with exactly the arguments the user typed.
#   3. After:  tell the engine the command's exit code.
#
# Rule number one: the user's command always runs, unchanged, and the user
# always gets its exit code. If the engine is missing, fails or crashes,
# we print a warning and carry on.
#
# Works in bash 3.2, the version macOS ships, and every version since.
# It must also survive the user's own settings, such as `set -e` and `set -u`:
# every command that may fail is followed by `||`, so `set -e` never closes
# the user's terminal because of us. And we run programs by their path, never
# with `command`: in bash 3.2, a failing `command rm` closes a `set -e` shell
# even when `||` follows it.

# Which engine to call. Tests point this at a fake engine.
: "${PUTBACK_BIN:=putback}"

# Set to 1 after we warn that the engine is missing, so we only warn once per shell.
_putback_missing_warned=0

_putback_warn() {
  printf 'putback: %s\n' "$1" >&2
}

# _putback_run <command> <arguments...>
# Shared by every hook: rm, mv and cp.
_putback_run() {
  local cmd=$1
  shift
  local id='' code=0 valid='^[A-Za-z0-9._-]+$' engine real

  # Where the engine and the real command are. `type -P` looks only at PATH,
  # never at our functions or aliases.
  engine=$(type -P "$PUTBACK_BIN") || engine=''
  real=$(type -P "$cmd") || real=''

  if [ -n "$engine" ]; then
    # Step 1. stdin is /dev/null so the engine can never swallow input meant
    # for the command, e.g. the "y" or "n" a user types for `rm -i`.
    # The engine's warnings go to stderr, which we let through.
    # ${1+"$@"} is "$@", written so `set -u` in bash 3.2 can't stop it.
    id=$("$engine" snap "$cmd" -- ${1+"$@"} </dev/null) || code=$?
    if [ "$code" -ne 0 ]; then
      _putback_warn "could not save files before '$cmd' (engine exit code $code). Running '$cmd' anyway; this one can't be undone."
      id=''
    elif [ -n "$id" ] && ! [[ $id =~ $valid ]]; then
      _putback_warn "the engine returned an invalid action ID. Running '$cmd' anyway; this one may not be undoable."
      id=''
    fi
  elif [ "$_putback_missing_warned" = 0 ]; then
    _putback_missing_warned=1
    _putback_warn "engine '$PUTBACK_BIN' not found, so '$cmd' is not protected in this shell. Reinstall Putback, or remove its line from ~/.bashrc (or ~/.bash_profile) to turn it off."
  fi

  # Step 2. Run the real rm, mv or cp, by its path.
  code=0
  if [ -n "$real" ]; then
    "$real" ${1+"$@"} || code=$?
  else
    printf 'bash: %s: command not found\n' "$cmd" >&2
    code=127
  fi

  # Step 3. Skipped if nothing was saved. If this never runs (Ctrl+C),
  # the engine can still undo the action.
  if [ -n "$id" ]; then
    "$engine" finish "$id" "$code" </dev/null >/dev/null ||
      _putback_warn "could not record how '$cmd' ended (action $id). It can still be undone."
  fi

  return "$code"
}

# The hooks. The `function name { }` form matters: if the user already has an
# alias such as rm='rm -i', bash would expand it inside `rm() { }` and fail
# to load this file.
function rm { _putback_run rm ${1+"$@"}; }
function mv { _putback_run mv ${1+"$@"}; }
function cp { _putback_run cp ${1+"$@"}; }
