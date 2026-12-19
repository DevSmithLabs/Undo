#!/usr/bin/env zsh
# Tests for the zsh hooks in shell/undo.zsh.
#
# Run from anywhere:   zsh tests/shell/run.zsh
#
# Each test gets a fresh empty folder and a fresh `zsh -f` (no user config)
# that loads the hook. A fake engine stands in for the real one, so these
# tests work before the engine exists. Exit code is 0 only if every test passes.

emulate -L zsh

ROOT=${0:A:h:h:h}
HOOK=$ROOT/shell/undo.zsh
FAKE=$ROOT/tests/shell/fake-engine
chmod +x $FAKE

integer passed=0 failed=0
typeset -a failures
typeset T current
integer exit_code

# ---------- helpers ----------

# begin <name>: start a test in a new empty folder, $T/work
begin() {
  current=$1
  T=$(mktemp -d)
  mkdir $T/work
  failures=()
  MODE=ok ENGINE=$FAKE STDIN=/dev/null BEFORE=''
}

# run <zsh code>: run the code in a fresh zsh that has loaded the hook.
# Settings: MODE (fake engine behaviour), ENGINE (engine path),
# STDIN (file fed to the shell), BEFORE (code that runs before the hook loads).
run() {
  {
    print -r -- "$BEFORE"
    print -r -- "source ${(q)HOOK}"
    print -r -- "$1"
  } >$T/script.zsh
  (
    cd $T/work &&
      FAKE_MODE=$MODE FAKE_LOG=$T/log UNDO_BIN=$ENGINE \
        zsh -f $T/script.zsh >$T/out 2>$T/err <$STDIN
  )
  exit_code=$?
  touch $T/log
}

fail() { failures+=("$1") }

expect_exit()    { (( exit_code == $1 )) || fail "exit code: wanted $1, got $exit_code" }
expect_exists()  { [[ -e $T/work/$1 ]] || fail "'$1' should still exist" }
expect_gone()    { [[ ! -e $T/work/$1 ]] || fail "'$1' should have been removed" }
expect_logged()  { grep -qxF -- "$1" $T/log || fail "engine log should contain: $1" }
expect_not_logged() { ! grep -qF -- "$1" $T/log || fail "engine log should not contain: $1" }
expect_stderr()  { grep -qF -- "$1" $T/err || fail "stderr should contain: $1" }
expect_quiet()   { [[ ! -s $T/err ]] || fail "stderr should be empty, got: $(<$T/err)" }
expect_warnings() {
  local n=$(grep -c '^undo:' $T/err)
  (( n == $1 )) || fail "wanted $1 warning(s) from the hook, got $n"
}

finish_test() {
  if (( $#failures )); then
    failed+=1
    print -r -- "FAIL  $current"
    local f
    for f in $failures; do print -r -- "        - $f"; done
    [[ -s $T/err ]] && print -r -- "        stderr: $(<$T/err)"
  else
    passed+=1
    print -r -- "ok    $current"
  fi
  rm -rf $T
}

# ---------- normal use ----------

begin "rm deletes the file and the engine is called before and after"
touch $T/work/a.txt
run 'rm a.txt'
expect_exit 0
expect_gone a.txt
expect_logged 'arg=[rm]'
expect_logged 'arg=[--]'
expect_logged 'arg=[a.txt]'
expect_logged 'finish 20261219-143205-7f3a 0'
expect_quiet
finish_test

begin "rm *.txt: the engine gets the real file names, not '*.txt'"
touch $T/work/{a.txt,b.txt,keep.md}
run 'rm *.txt'
expect_gone a.txt
expect_gone b.txt
expect_exists keep.md
expect_logged 'arg=[a.txt]'
expect_logged 'arg=[b.txt]'
expect_not_logged '*.txt'
finish_test

begin "rm \$VAR: the engine gets the value of the variable"
touch "$T/work/my notes.txt"
run 'f="my notes.txt"; rm $f'
expect_gone "my notes.txt"
expect_logged 'arg=[my notes.txt]'
expect_not_logged '$f'
finish_test

begin "cd folder && rm file: the engine runs inside that folder"
mkdir $T/work/folder && touch $T/work/folder/file
run 'cd folder && rm file'
expect_gone folder/file
grep -q '^snap cwd=.*/folder$' $T/log || fail "engine should run inside folder/"
finish_test

begin "names with spaces or a leading dash arrive exactly as typed"
touch "$T/work/-dash" "$T/work/two  spaces"
run 'rm -- -dash "two  spaces"'
expect_exit 0
expect_gone -dash
expect_gone "two  spaces"
expect_logged 'arg=[-dash]'
expect_logged 'arg=[two  spaces]'
finish_test

begin "rm -i answered 'no' keeps the file, and the engine never reads the answer"
touch $T/work/keep.txt
print n >$T/answer
STDIN=$T/answer
run 'rm -i keep.txt'
expect_exists keep.txt
expect_not_logged 'stdin-had-data'
expect_logged 'arg=[-i]'
finish_test

begin "rm's own exit code is passed on (missing file gives 1)"
run 'rm missing.txt'
expect_exit 1
expect_stderr 'missing.txt'
expect_logged 'finish 20261219-143205-7f3a 1'
finish_test

# ---------- existing aliases ----------

begin "an rm alias defined before the hook loads still works"
touch $T/work/a.txt
print y >$T/answer
STDIN=$T/answer
BEFORE="alias rm='rm -i'"
run 'rm a.txt'
expect_exit 0
expect_gone a.txt
expect_logged 'arg=[-i]'
finish_test

begin "an rm alias defined after the hook loads still works"
touch $T/work/a.txt
run "alias rm='rm -v'
rm a.txt"
expect_gone a.txt
expect_logged 'arg=[-v]'
grep -q 'a.txt' $T/out || fail "rm -v should print what it removed"
finish_test

# ---------- when our tool fails, rm still works ----------

begin "engine missing: rm still works, with one warning per shell"
touch $T/work/{a.txt,b.txt}
ENGINE=/nonexistent/undo
run 'rm a.txt; rm b.txt'
expect_exit 0
expect_gone a.txt
expect_gone b.txt
expect_warnings 1
expect_stderr 'not found'
finish_test

begin "engine fails: rm still runs, with a warning, and finish is skipped"
touch $T/work/a.txt
MODE=fail
run 'rm a.txt'
expect_exit 0
expect_gone a.txt
expect_stderr 'could not save'
expect_stderr 'fake engine: something broke'
expect_not_logged 'finish'
finish_test

begin "engine crashes: rm still runs, with a warning, and finish is skipped"
touch $T/work/a.txt
MODE=crash
run 'rm a.txt'
expect_exit 0
expect_gone a.txt
expect_stderr 'could not save'
expect_not_logged 'finish'
finish_test

begin "engine prints a bad action ID: rm still runs and the ID is not used"
touch $T/work/a.txt
MODE=garbage
run 'rm a.txt'
expect_exit 0
expect_gone a.txt
expect_stderr 'invalid action ID'
expect_not_logged 'finish'
finish_test

begin "engine saves nothing: rm runs quietly and finish is skipped"
touch $T/work/a.txt
MODE=empty
run 'rm a.txt'
expect_exit 0
expect_gone a.txt
expect_quiet
expect_not_logged 'finish'
finish_test

begin "finish fails: the user still gets rm's exit code, with a warning"
touch $T/work/a.txt
MODE=finishfail
run 'rm a.txt'
expect_exit 0
expect_gone a.txt
expect_stderr 'can still be undone'
finish_test

# ---------- Ctrl+C ----------

begin "Ctrl+C during rm: the hook doesn't hang or record a fake success"
# A slow stand-in for rm, so there is time to press Ctrl+C.
mkdir $T/bin
print -r -- $'#!/bin/sh\nsleep 10' >$T/bin/rm
chmod +x $T/bin/rm
touch $T/work/a.txt
{
  print -r -- "source ${(q)HOOK}"
  print -r -- "path=(${(q)T}/bin \$path)"
  print -r -- 'rm a.txt'
} >$T/script.zsh
(
  cd $T/work
  # Give the test shell its own process group, as a terminal does, and undo the
  # "ignore Ctrl+C" that background jobs get. perl does both on Linux and macOS.
  FAKE_LOG=$T/log UNDO_BIN=$FAKE perl -e '$SIG{INT}="DEFAULT"; setpgrp(0,0); exec @ARGV' \
    zsh -f $T/script.zsh >$T/out 2>$T/err &
  integer pid=$!
  for _ in {1..50}; do grep -q '^snap' $T/log 2>/dev/null && break; sleep 0.1; done
  sleep 0.3
  kill -INT -- -$pid  # what Ctrl+C does: interrupt the whole foreground group
  for _ in {1..30}; do kill -0 $pid 2>/dev/null || exit 0; sleep 0.1; done
  kill -KILL -- -$pid 2>/dev/null
  exit 1
)
(( $? == 0 )) || fail "the shell should stop within 3 seconds of Ctrl+C"
touch $T/log
expect_logged 'arg=[a.txt]'
expect_not_logged 'finish 20261219-143205-7f3a 0'
finish_test

# ---------- summary ----------

print
print "$passed passed, $failed failed"
(( failed == 0 ))
