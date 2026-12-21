#!/usr/bin/env zsh
# End-to-end tests: the real hook, the real engine and the real rm.
# Each test deletes files through the hook, runs `putback`, and checks that every
# file came back exactly: names, types, permissions, times and contents.
#
# Build the engine first, then run from anywhere:
#   cargo build
#   zsh tests/shell/e2e.zsh                 # uses target/debug/putback
#   zsh tests/shell/e2e.zsh path/to/putback    # or name another build
#   HOOK_SHELL=bash zsh tests/shell/e2e.zsh    # the bash hook instead
#   (HOOK_BASH=/bin/bash picks which bash; on macOS that one is bash 3.2.)
#
# Saved copies go to a temporary HOME, never to yours.
# Works on Linux and macOS. Exit code is 0 only if every test passes.

emulate -L zsh
setopt extended_glob
zmodload -F zsh/stat b:zstat

ROOT=${0:A:h:h:h}
HOOK_SHELL=${HOOK_SHELL:-zsh}
[[ $HOOK_SHELL == (zsh|bash) ]] || { print -u2 "HOOK_SHELL must be zsh or bash"; exit 2 }
HOOK=$ROOT/shell/putback.$HOOK_SHELL
ENGINE=${1:-$ROOT/target/debug/putback}
ENGINE=${ENGINE:A}
if [[ ! -x $ENGINE ]]; then
  print -u2 "engine not found at $ENGINE. Run 'cargo build' first."
  exit 2
fi

integer passed=0 failed=0
typeset -a failures
typeset T current
integer code

# ---------- helpers ----------

begin() {
  current=$1
  T=$(mktemp -d)
  T=${T:A}
  mkdir $T/home $T/work
  failures=()
}

# with_hook <code>: run the code in a fresh shell (the one under test) that
# has only the hook loaded, inside $T/work. `putback` runs the engine under test.
with_hook() {
  local setup="source ${(q)HOOK}; putback() { ${(q)ENGINE} \"\$@\"; }"
  (
    cd $T/work &&
      if [[ $HOOK_SHELL == bash ]]; then
        HOME=$T/home XDG_DATA_HOME= PUTBACK_BIN=$ENGINE ${HOOK_BASH:-bash} --norc --noprofile -c "$setup
$1"
      else
        HOME=$T/home XDG_DATA_HOME= PUTBACK_BIN=$ENGINE zsh -f -c "$setup
$1"
      fi
  )
}

# sh <code>: with_hook, with its output kept for the checks.
sh() {
  with_hook $1 >$T/out 2>$T/err
  code=$?
}

# Everything that should survive a delete and undo, one line per item.
describe() {
  local dir=$1 item
  local -A st
  for item in $dir/**/*(DNon); do
    zstat -L -H st -- $item || continue
    local line="${item#$dir/} mode=$st[mode]"
    # Not for folders: theirs changes whenever a file goes in or out, so a test
    # would fail whenever the clock reached the next second halfway through.
    [[ -L $item || ! -d $item ]] && line+=" mtime=$st[mtime]"
    if [[ -L $item ]]; then
      line+=" link=$st[link]"
    elif [[ -f $item ]]; then
      line+=" size=$st[size] sum=$(cksum <$item)"
    fi
    print -r -- $line
  done
}

fail() { failures+=("$1") }
expect() { eval "$2" || fail "$1" }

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
  chmod -R u+rwx $T 2>/dev/null
  rm -rf $T
}

# ---------- tests ----------

begin "rm a file, then undo brings it back"
print -r -- "first draft" >$T/work/notes.txt
before=$(describe $T/work)
sh 'rm notes.txt'
expect "notes.txt should be gone after rm" '[[ ! -e $T/work/notes.txt ]]'
sh 'putback'
expect "undo should succeed" '(( code == 0 ))'
expect "notes.txt should be back exactly as it was" '[[ $(describe $T/work) == $before ]]'
finish_test

begin "rm -rf a folder, then undo restores everything inside it"
mkdir -p $T/work/project/{src,docs,empty}
print -r -- "fn main() {}" >$T/work/project/src/main.rs
head -c 200000 /dev/urandom >$T/work/project/src/data.bin
print -r -- "read me" >$T/work/project/docs/README
ln -s src/main.rs $T/work/project/shortcut
print -r -- "#!/bin/sh" >$T/work/project/run.sh
chmod 755 $T/work/project/run.sh
chmod 444 $T/work/project/docs/README
chmod 750 $T/work/project/src
before=$(describe $T/work)
sh 'rm -rf project'
expect "project/ should be gone after rm" '[[ ! -e $T/work/project ]]'
sh 'putback'
expect "every file, folder and symlink should be back exactly" '[[ $(describe $T/work) == $before ]]'
finish_test

begin "rm *.txt with awkward names, then undo"
touch -- "$T/work/two words.txt" "$T/work/-starts-with-dash.txt" "$T/work/new"$'\n'"line.txt"
touch -- $T/work/keep.md
before=$(describe $T/work)
sh 'rm -- *.txt'
expect "only keep.md should be left" '[[ $(print -r -- $T/work/*(DN:t)) == keep.md ]]'
sh 'putback'
expect "all the .txt files should be back" '[[ $(describe $T/work) == $before ]]'
finish_test

begin "rm -i answered 'no': nothing is deleted and there is nothing to undo"
print -r -- "keep me" >$T/work/keep.txt
print n >$T/answer
with_hook 'rm -i keep.txt' <$T/answer >$T/out 2>$T/err
expect "keep.txt should still exist" '[[ -e $T/work/keep.txt ]]'
sh 'putback'
expect "undo should say there is nothing to undo" 'grep -q "Nothing to undo" $T/out'
expect "no saved action should be kept" '[[ -z $(print -r -- $T/home/.local/share/putback/actions/*(/N)) ]]'
finish_test

begin "a newer file in the way is kept, and the old one is put beside it"
print -r -- "old" >$T/work/report.txt
sh 'rm report.txt'
print -r -- "new" >$T/work/report.txt
sh 'putback'
expect "the newer report.txt should be untouched" '[[ $(<$T/work/report.txt) == new ]]'
expect "the old one should be beside it" '[[ $(cat $T/work/report.txt.restored-*(N)) == old ]]'
finish_test

begin "undo twice brings back the last two deletions, newest first"
print -r -- "one" >$T/work/a
print -r -- "two" >$T/work/b
sh 'rm a'
sh 'rm b'
sh 'putback'
expect "first undo should bring back b" '[[ -e $T/work/b && ! -e $T/work/a ]]'
sh 'putback'
expect "second undo should bring back a" '[[ $(<$T/work/a) == one ]]'
sh 'putback'
expect "third undo should find nothing" 'grep -q "Nothing to undo" $T/out'
finish_test

begin "rm -rf link/ (a symlink to a folder, with a slash), then undo restores the folder's contents"
# The trailing slash makes rm follow the link and delete what's inside the real folder.
mkdir -p $T/real/sub
print -r -- "precious" >$T/real/p.txt
print -r -- "deep" >$T/real/sub/q.txt
ln -s $T/real $T/work/lnk
before=$(describe $T/real)
sh 'rm -rf lnk/'
sh 'putback'
expect "everything inside real/ should be back exactly" '[[ $(describe $T/real) == $before ]]'
finish_test

# ---------- mv ----------

begin "mv over an existing file, then undo brings both files back"
print -r -- "draft 2" >$T/work/new.txt
print -r -- "draft 1, the one that matters" >$T/work/old.txt
before=$(describe $T/work)
sh 'mv new.txt old.txt'
expect "old.txt should now hold draft 2" '[[ $(<$T/work/old.txt) == "draft 2" ]]'
sh 'putback'
expect "undo should succeed" '(( code == 0 ))'
expect "both files should be back exactly as they were" '[[ $(describe $T/work) == $before ]]'
finish_test

begin "mv a file to a new name, then undo moves it back"
print -r -- "hello" >$T/work/a.txt
before=$(describe $T/work)
sh 'mv a.txt b.txt'
sh 'putback'
expect "a.txt should be back and b.txt gone" '[[ $(describe $T/work) == $before ]]'
finish_test

begin "mv *.txt into a folder that already has some of them, then undo"
mkdir $T/work/archive
print -r -- "new a" >$T/work/a.txt
print -r -- "new b" >$T/work/b.txt
print -r -- "old a" >$T/work/archive/a.txt
before=$(describe $T/work)
sh 'mv *.txt archive/'
expect "archive/a.txt should now be the new one" '[[ $(<$T/work/archive/a.txt) == "new a" ]]'
sh 'putback'
expect "everything should be back where it was" '[[ $(describe $T/work) == $before ]]'
finish_test

begin "mv a whole folder to a new name, then undo"
mkdir -p $T/work/site/css
print -r -- "body {}" >$T/work/site/css/main.css
print -r -- "<h1>hi</h1>" >$T/work/site/index.html
before=$(describe $T/work)
sh 'mv site site-old'
sh 'putback'
expect "site/ should be back exactly" '[[ $(describe $T/work) == $before ]]'
finish_test

# ---------- cp ----------

begin "cp over an existing file, then undo brings back the old contents"
print -r -- "template" >$T/work/template.txt
print -r -- "my real work" >$T/work/work.txt
before=$(describe $T/work)
sh 'cp template.txt work.txt'
expect "work.txt should now hold the template" '[[ $(<$T/work/work.txt) == template ]]'
sh 'putback'
expect "undo should succeed" '(( code == 0 ))'
expect "work.txt should hold my real work again" '[[ $(<$T/work/work.txt) == "my real work" ]]'
expect "the template should be untouched" '[[ $(<$T/work/template.txt) == template ]]'
expect "everything should be exactly as before" '[[ $(describe $T/work) == $before ]]'
finish_test

begin "cp -R a folder over an existing folder, then undo restores what it replaced"
mkdir -p $T/work/{backup,live/img}
print -r -- "v1 config" >$T/work/backup/config
print -r -- "v2 config, tuned" >$T/work/live/config
print -r -- "logo" >$T/work/live/img/logo.svg
before=$(describe $T/work)
sh 'cp -R backup/* live/'
expect "live/config should now be the old one" '[[ $(<$T/work/live/config) == "v1 config" ]]'
sh 'putback'
expect "live/config should be the tuned one again" '[[ $(<$T/work/live/config) == "v2 config, tuned" ]]'
expect "nothing else should have changed" '[[ $(describe $T/work) == $before ]]'
finish_test

begin "cp to a new name loses nothing, so there is nothing to undo"
print -r -- "data" >$T/work/a
sh 'cp a b'
sh 'putback'
expect "undo should say there is nothing to undo" 'grep -q "Nothing to undo" $T/out'
expect "the copy should be kept (undo never deletes)" '[[ $(<$T/work/b) == data ]]'
finish_test

begin "mv -i answered 'no': nothing changes and there is nothing to undo"
print -r -- "mine" >$T/work/a
print -r -- "theirs" >$T/work/b
print n >$T/answer
with_hook 'mv -i a b' <$T/answer >$T/out 2>$T/err
expect "b should be untouched" '[[ $(<$T/work/b) == theirs ]]'
sh 'putback'
expect "undo should say there is nothing to undo" 'grep -q "Nothing to undo" $T/out'
finish_test

# ---------- all three ----------

begin "rm, then mv, then cp, then undo three times puts everything back"
print -r -- "keep" >$T/work/keep.txt
print -r -- "notes" >$T/work/notes.txt
print -r -- "plan A" >$T/work/plan.txt
print -r -- "plan B" >$T/work/planB.txt
before=$(describe $T/work)
sh 'rm keep.txt'
sh 'mv notes.txt plan.txt'
sh 'cp planB.txt plan.txt'
sh 'putback'
expect "first undo should bring back the plan that cp replaced (notes)" '[[ $(<$T/work/plan.txt) == notes ]]'
sh 'putback'
expect "second undo should bring back plan A and notes.txt" '[[ $(<$T/work/plan.txt) == "plan A" && -e $T/work/notes.txt ]]'
sh 'putback'
expect "after the third undo everything should be exactly as before" '[[ $(describe $T/work) == $before ]]'
finish_test

# ---------- exit codes ----------

begin "rm still works and keeps its exit code with the real engine"
sh 'rm missing.txt'
expect "exit code should be rm's own (1)" '(( code == 1 ))'
expect "rm's own message should show" 'grep -q "missing.txt" $T/err'
finish_test

# ---------- summary ----------

print
print "$passed passed, $failed failed"
(( failed == 0 ))
