# putback.zsh: the zsh hooks for Putback. They wrap rm, mv and cp.
#
# Load it from ~/.zshrc with:   source /path/to/putback.zsh
# (The installer will add that line for you, after asking.)
#
# How a hook works, following the shared agreement in mannietech.md:
#   1. Before: ask the engine to save the files the command is about to change.
#              The engine prints an action ID, or nothing if it saved nothing.
#   2. Run:    run the real command with exactly the arguments the user typed.
#   3. After:  tell the engine the command's exit code.
#
# Rule number one: the user's command always runs, unchanged, and the user
# always gets its exit code. If the engine is missing, fails or crashes,
# we print a warning and carry on.

# Which engine to call. Tests point this at a fake engine.
: ${PUTBACK_BIN:=putback}

# Set to 1 after we warn that the engine is missing, so we only warn once per shell.
typeset -gi _putback_missing_warned=0

_putback_warn() {
  print -u2 -r -- "putback: $*"
}

# _putback_run <command> <arguments...>
# Shared by every hook: rm, mv and cp.
_putback_run() {
  # Use default zsh options inside this function only, whatever the user's
  # own settings are. By now zsh has already expanded *.txt and $VAR,
  # so this doesn't change which files we receive.
  emulate -L zsh

  local cmd=$1
  shift
  local id='' code

  if whence -p -- "$PUTBACK_BIN" >/dev/null 2>&1; then
    # Step 1. stdin is /dev/null so the engine can never swallow input meant
    # for the command, e.g. the "y" or "n" a user types for `rm -i`.
    # The engine's warnings go to stderr, which we let through.
    id=$(command "$PUTBACK_BIN" snap "$cmd" -- "$@" </dev/null)
    code=$?
    if (( code != 0 )); then
      _putback_warn "could not save files before '$cmd' (engine exit code $code). Running '$cmd' anyway; this one can't be undone."
      id=''
    elif [[ -n $id && ! $id =~ '^[A-Za-z0-9._-]+$' ]]; then
      _putback_warn "the engine returned an invalid action ID. Running '$cmd' anyway; this one may not be undoable."
      id=''
    fi
  elif (( ! _putback_missing_warned )); then
    _putback_missing_warned=1
    _putback_warn "engine '$PUTBACK_BIN' not found, so '$cmd' is not protected in this shell. Reinstall Putback, or remove its line from ~/.zshrc to turn it off."
  fi

  # Step 2. `command` skips our function and any alias, so this runs the real rm, mv or cp.
  command "$cmd" "$@"
  code=$?

  # Step 3. Skipped if nothing was saved. If this never runs (Ctrl+C),
  # the engine can still undo the action.
  if [[ -n $id ]]; then
    command "$PUTBACK_BIN" finish "$id" "$code" </dev/null >/dev/null ||
      _putback_warn "could not record how '$cmd' ended (action $id). It can still be undone."
  fi

  return $code
}

# The hooks. The `function name { }` form matters: if the user already has an
# alias such as rm='rm -i', the `rm() { }` form would be broken by that alias.
function rm { _putback_run rm "$@" }
function mv { _putback_run mv "$@" }
function cp { _putback_run cp "$@" }
