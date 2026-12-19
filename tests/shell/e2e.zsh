#!/usr/bin/env zsh
# End-to-end tests: the real hook, the real engine and the real rm.
# Each test deletes files through the hook, runs `undo`, and checks that every
# file came back exactly: names, types, permissions, times and contents.
#
# Build the engine first, then run from anywhere:
#   cargo build
#   zsh tests/shell/e2e.zsh                 # uses target/debug/undo
#   zsh tests/shell/e2e.zsh path/to/undo    # or name another build
#
# Saved copies go to a temporary HOME, never to yours.
# Works on Linux and macOS. Exit code is 0 only if every test passes.

emulate -L zsh
setopt extended_glob
zmodload -F zsh/stat b:zstat

ROOT=${0:A:h:h:h}
HOOK=$ROOT/shell/undo.zsh
ENGINE=${1:-$ROOT/target/debug/undo}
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

# sh <zsh code>: a fresh zsh with only the hook loaded, inside $T/work.
# `undo` runs the engine under test.
sh() {
  (
    cd $T/work &&
      HOME=$T/home XDG_DATA_HOME= UNDO_BIN=$ENGINE \
        zsh -f -c "source ${(q)HOOK}; undo() { command ${(q)ENGINE} \"\$@\" }; $1"
  ) >$T/out 2>$T/err
  code=$?
}

# Everything that should survive a delete and undo, one line per item.
describe() {
  local dir=$1 item
  local -A st
  for item in $dir/**/*(DNon); do
    zstat -L -H st -- $item || continue
    local line="${item#$dir/} mode=$st[mode] mtime=$st[mtime]"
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
sh 'undo'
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
sh 'undo'
expect "every file, folder and symlink should be back exactly" '[[ $(describe $T/work) == $before ]]'
finish_test

begin "rm *.txt with awkward names, then undo"
touch -- "$T/work/two words.txt" "$T/work/-starts-with-dash.txt" "$T/work/new"$'\n'"line.txt"
touch -- $T/work/keep.md
before=$(describe $T/work)
sh 'rm -- *.txt'
expect "only keep.md should be left" '[[ $(print -r -- $T/work/*(DN:t)) == keep.md ]]'
sh 'undo'
expect "all the .txt files should be back" '[[ $(describe $T/work) == $before ]]'
finish_test

begin "rm -i answered 'no': nothing is deleted and there is nothing to undo"
print -r -- "keep me" >$T/work/keep.txt
print n >$T/answer
(
  cd $T/work &&
    HOME=$T/home XDG_DATA_HOME= UNDO_BIN=$ENGINE \
      zsh -f -c "source ${(q)HOOK}; rm -i keep.txt" <$T/answer
) >$T/out 2>$T/err
expect "keep.txt should still exist" '[[ -e $T/work/keep.txt ]]'
sh 'undo'
expect "undo should say there is nothing to undo" 'grep -q "Nothing to undo" $T/out'
expect "no saved action should be kept" '[[ -z $(print -r -- $T/home/.local/share/undo/actions/*(/N)) ]]'
finish_test

begin "a newer file in the way is kept, and the old one is put beside it"
print -r -- "old" >$T/work/report.txt
sh 'rm report.txt'
print -r -- "new" >$T/work/report.txt
sh 'undo'
expect "the newer report.txt should be untouched" '[[ $(<$T/work/report.txt) == new ]]'
expect "the old one should be beside it" '[[ $(cat $T/work/report.txt.restored-*(N)) == old ]]'
finish_test

begin "undo twice brings back the last two deletions, newest first"
print -r -- "one" >$T/work/a
print -r -- "two" >$T/work/b
sh 'rm a'
sh 'rm b'
sh 'undo'
expect "first undo should bring back b" '[[ -e $T/work/b && ! -e $T/work/a ]]'
sh 'undo'
expect "second undo should bring back a" '[[ $(<$T/work/a) == one ]]'
sh 'undo'
expect "third undo should find nothing" 'grep -q "Nothing to undo" $T/out'
finish_test

begin "rm still works and keeps its exit code with the real engine"
sh 'rm missing.txt'
expect "exit code should be rm's own (1)" '(( code == 1 ))'
expect "rm's own message should show" 'grep -q "missing.txt" $T/err'
finish_test

# ---------- summary ----------

print
print "$passed passed, $failed failed"
(( failed == 0 ))
