#!/usr/bin/env zsh
# Tests for the hooks in shell/putback.zsh and shell/putback.bash.
#
# Run from anywhere:   zsh tests/shell/run.zsh               # the zsh hook
#                      HOOK_SHELL=bash zsh tests/shell/run.zsh  # the bash hook
#   (HOOK_BASH=/bin/bash picks which bash; on macOS that one is bash 3.2.)
#
# The tests themselves are written in zsh either way. Each one gets a fresh
# empty folder and a fresh shell with no user config (`zsh -f`, or
# `bash --norc --noprofile`) that loads the hook. A fake engine stands in for the real one, so these
# tests work before the engine exists. Exit code is 0 only if every test passes.

emulate -L zsh

ROOT=${0:A:h:h:h}
HOOK_SHELL=${HOOK_SHELL:-zsh}
case $HOOK_SHELL in
  zsh) RCNAME='~/.zshrc' ;;
  bash) RCNAME='~/.bashrc' ;;
  *) print -u2 "HOOK_SHELL must be zsh or bash"; exit 2 ;;
esac
HOOK=$ROOT/shell/putback.$HOOK_SHELL
FAKE=$ROOT/tests/shell/fake-engine
[[ -x $FAKE ]] || chmod +x $FAKE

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

under_test_command() { [[ $HOOK_SHELL == bash ]] && print "${HOOK_BASH:-bash} --norc --noprofile" || print 'zsh -f' }

# under_test <script>: run a script in the shell under test, with no user config.
under_test() {
  if [[ $HOOK_SHELL == bash ]]; then ${HOOK_BASH:-bash} --norc --noprofile $1; else zsh -f $1; fi
}

# run <code>: run the code in a fresh shell that has loaded the hook.
# The code must mean the same in zsh and bash.
# Settings: MODE (fake engine behaviour), ENGINE (engine path),
# STDIN (file fed to the shell), BEFORE (code that runs before the hook loads).
run() {
  {
    # Scripts don't expand aliases in bash unless asked; a terminal always does.
    [[ $HOOK_SHELL == bash ]] && print -r -- 'shopt -s expand_aliases'
    print -r -- "$BEFORE"
    print -r -- "source ${(q)HOOK}"
    print -r -- "$1"
  } >$T/script.zsh
  (
    cd $T/work &&
      FAKE_MODE=$MODE FAKE_LOG=$T/log PUTBACK_BIN=$ENGINE \
        under_test $T/script.zsh >$T/out 2>$T/err <$STDIN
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
  local n=$(grep -c '^putback:' $T/err)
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
# zsh doesn't split $f at the space; in bash, users write "$f" to get the same.
if [[ $HOOK_SHELL == bash ]]; then run 'f="my notes.txt"; rm "$f"'; else run 'f="my notes.txt"; rm $f'; fi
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
ENGINE=/nonexistent/putback
run 'rm a.txt; rm b.txt'
expect_exit 0
expect_gone a.txt
expect_gone b.txt
expect_warnings 1
expect_stderr 'not found'
expect_stderr "Reinstall Putback, or remove its line from $RCNAME"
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

begin "set -e and set -u in the user's shell: a failing engine never closes it"
touch $T/work/a.txt
MODE=fail
run 'set -eu
rm a.txt
rm || echo "bare rm=$?"
echo still-open'
expect_gone a.txt
grep -qx 'still-open' $T/out || fail "the shell should still be open after the engine failed"
grep -q '^bare rm=' $T/out || fail "rm with no arguments should fail normally"
! grep -qi 'unbound\|parameter not set' $T/err || fail "set -u should not trip inside the hook: $(<$T/err)"
finish_test

# ---------- mv and cp ----------

begin "mv renames the file, and the engine is called before and after"
print -r -- old >$T/work/a.txt
run 'mv a.txt b.txt'
expect_exit 0
expect_gone a.txt
expect_exists b.txt
expect_logged 'arg=[mv]'
expect_logged 'arg=[--]'
expect_logged 'arg=[a.txt]'
expect_logged 'arg=[b.txt]'
expect_logged 'finish 20261219-143205-7f3a 0'
expect_quiet
finish_test

begin "cp copies the file, and the engine is called before and after"
print -r -- data >$T/work/a.txt
run 'cp a.txt b.txt'
expect_exit 0
expect_exists a.txt
expect_exists b.txt
expect_logged 'arg=[cp]'
expect_logged 'arg=[a.txt]'
expect_logged 'arg=[b.txt]'
expect_logged 'finish 20261219-143205-7f3a 0'
expect_quiet
finish_test

begin "mv and cp pass awkward names exactly as typed"
touch "$T/work/two  spaces" "$T/work/-dash"
mkdir $T/work/into
run 'mv -- "two  spaces" -dash into/; cp -- "into/two  spaces" "copy of it"'
expect_exit 0
expect_exists "into/two  spaces"
expect_exists into/-dash
expect_exists "copy of it"
expect_logged 'arg=[two  spaces]'
expect_logged 'arg=[-dash]'
expect_logged 'arg=[into/]'
expect_logged 'arg=[into/two  spaces]'
expect_logged 'arg=[copy of it]'
finish_test

begin "mv -i answered 'no' keeps the old file, and the engine never reads the answer"
print -r -- mine >$T/work/a.txt
print -r -- theirs >$T/work/b.txt
print n >$T/answer
STDIN=$T/answer
run 'mv -i a.txt b.txt'
expect_exists a.txt
[[ $(<$T/work/b.txt) == theirs ]] || fail "b.txt should not have been replaced"
expect_not_logged 'stdin-had-data'
finish_test

begin "cp -i answered 'no' keeps the old file, and the engine never reads the answer"
print -r -- mine >$T/work/a.txt
print -r -- theirs >$T/work/b.txt
print n >$T/answer
STDIN=$T/answer
run 'cp -i a.txt b.txt'
[[ $(<$T/work/b.txt) == theirs ]] || fail "b.txt should not have been replaced"
expect_not_logged 'stdin-had-data'
finish_test

begin "mv and cp keep their own exit codes (missing file gives 1)"
run 'mv missing.txt x; echo "mv=$?"; cp missing.txt y; echo "cp=$?"'
grep -qx 'mv=1' $T/out || fail "mv should return 1, got: $(<$T/out)"
grep -qx 'cp=1' $T/out || fail "cp should return 1, got: $(<$T/out)"
expect_logged 'finish 20261219-143205-7f3a 1'
finish_test

begin "mv and cp aliases defined before the hook loads still work"
print -r -- one >$T/work/a.txt
BEFORE="alias mv='mv -v'; alias cp='cp -v'"
run 'cp a.txt b.txt; mv b.txt c.txt'
expect_exit 0
expect_exists c.txt
expect_logged 'arg=[-v]'
grep -q 'c.txt' $T/out || fail "the -v from the aliases should print what moved"
finish_test

begin "engine missing: rm, mv and cp all still work, with one warning in total"
touch $T/work/{a,b,c}
ENGINE=/nonexistent/putback
run 'mv a a2; cp b b2; rm c'
expect_exit 0
expect_exists a2
expect_exists b2
expect_gone c
expect_warnings 1
finish_test

begin "engine fails: mv and cp still run, with warnings, and finish is skipped"
touch $T/work/{a,b}
MODE=fail
run 'mv a a2; cp b b2'
expect_exit 0
expect_exists a2
expect_exists b2
expect_warnings 2
expect_not_logged 'finish'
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
  print -r -- "PATH=${(q)T}/bin:\$PATH"
  print -r -- 'rm a.txt'
} >$T/script.zsh
(
  cd $T/work
  # Give the test shell its own process group, as a terminal does, and undo the
  # "ignore Ctrl+C" that background jobs get. perl does both on Linux and macOS.
  FAKE_LOG=$T/log PUTBACK_BIN=$FAKE perl -e '$SIG{INT}="DEFAULT"; setpgrp(0,0); exec @ARGV' \
    $(under_test_command) $T/script.zsh >$T/out 2>$T/err &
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
