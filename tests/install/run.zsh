#!/usr/bin/env zsh
# Tests for install.sh and uninstall.sh.
#
#   cargo build
#   zsh tests/install/run.zsh
#
# Each test gets a fresh, empty HOME. A fake release (the engine you just
# built, plus a checksum) is served from a temporary folder, so the real
# download, checksum and unpack steps run. Nothing outside the temporary
# folders is touched. Set SH=bash to run the scripts with another shell.

emulate -L zsh
setopt extended_glob

ROOT=${0:A:h:h:h}
ENGINE=$ROOT/target/debug/putback
SH=${SH:-sh}
[[ -x $ENGINE ]] || { print -u2 "Run 'cargo build' first."; exit 2 }

integer passed=0 failed=0 code
typeset -a failures
typeset T current

# ---------- a fake release ----------

REL=$(mktemp -d)
case $(uname -s) in Linux) os=unknown-linux-musl ;; Darwin) os=apple-darwin ;; esac
case $(uname -m) in x86_64 | amd64) arch=x86_64 ;; arm64 | aarch64) arch=aarch64 ;; esac
ASSET=putback-$arch-$os.tar.gz
# fake_release <folder> <files...>: a release holding these files.
fake_release() {
  local dir=$1 sum
  shift
  mkdir -p $dir/pkg
  cp $ENGINE $ROOT/uninstall.sh $dir/pkg/
  cp $@ $dir/pkg/
  tar -czf $dir/$ASSET -C $dir/pkg $(cd $dir/pkg && print -r -- *)
  if (( $+commands[sha256sum] )); then sum=$(sha256sum $dir/$ASSET); else sum=$(shasum -a 256 $dir/$ASSET); fi
  print -r -- "${sum%% *}  $ASSET" >$dir/$ASSET.sha256
}
fake_release $REL $ROOT/shell/putback.zsh $ROOT/shell/putback.bash
# Like 0.1.0: no bash hook yet.
REL_OLD=$REL/old
fake_release $REL_OLD $ROOT/shell/putback.zsh
trap 'rm -rf $REL' EXIT

# ---------- helpers ----------

begin() {
  current=$1
  T=$(mktemp -d)
  T=${T:A}
  mkdir $T/home
  failures=()
  # A zsh user unless a test says otherwise. Set explicitly, because bash fills
  # in SHELL from the account when it's unset, which would change the answer.
  ANSWER='' URL=file://$REL XDG='' ZDOT='' USER_SHELL=/bin/zsh TIMEOUT=''
}

# The environment a fresh user would have: no ~/.local/bin on PATH.
env_for() {
  print -r -- HOME=$T/home PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin \
    PUTBACK_DOWNLOAD_URL=$URL PUTBACK_INSTALL_TTY=${ANSWER:-/nonexistent/tty} \
    ${XDG:+XDG_DATA_HOME=$XDG} ${ZDOT:+ZDOTDIR=$ZDOT} ${USER_SHELL:+SHELL=$USER_SHELL} \
    ${TIMEOUT:+PUTBACK_DOWNLOAD_TIMEOUT=$TIMEOUT}
}

# install <args>: run the installer the way `curl ... | sh` does, with the
# script arriving on stdin.
install() {
  env -i $(env_for) $SH -s -- "$@" <$ROOT/install.sh >$T/out 2>$T/err
  code=$?
}

uninstall() {
  env -i $(env_for) $SH $data/uninstall.sh "$@" >$T/out 2>$T/err
  code=$?
}

# answer <text>: what the user types when asked.
answer() { print -r -- $1 >$T/answer; ANSWER=$T/answer }

# user_shell <code>: a new zsh that reads ~/.zshrc, like opening a terminal.
user_shell() {
  (cd $T/home && env -i $(env_for) zsh -f -c "source ${ZDOT:-$T/home}/.zshrc; $1") >$T/out 2>$T/err
  code=$?
}

# bash_shell <code>: a new interactive bash that reads its startup file, like
# opening a terminal. Only its stdout is checked: without a real terminal,
# bash -i always warns about job control.
bash_shell() {
  (cd $T/home && env -i $(env_for) bash --norc --noprofile -i -c "source $bashrc; $1") >$T/out 2>$T/err
  code=$?
}

fail() { failures+=("$1") }
expect() { eval "$2" || fail "$1" }

finish_test() {
  if (( $#failures )); then
    failed+=1
    print -r -- "FAIL  $current"
    local f
    for f in $failures; do print -r -- "        - $f"; done
    [[ -s $T/out ]] && print -r -- "        stdout: $(<$T/out)"
    [[ -s $T/err ]] && print -r -- "        stderr: $(<$T/err)"
  else
    passed+=1
    print -r -- "ok    $current"
  fi
  chmod -R u+rwx $T 2>/dev/null
  rm -rf $T
}

typeset data
set_paths() {
  data=${XDG:-$T/home/.local/share}/putback
  rc=${ZDOT:-$T/home}/.zshrc
  bin=$T/home/.local/bin/putback
  [[ $(uname -s) == Darwin ]] && bashrc=$T/home/.bash_profile || bashrc=$T/home/.bashrc
}
# How many of our lines ~/.zshrc has. (grep -c prints 0 and fails when there are none.)
our_lines() { local n; n=$(grep -c 'added by the Putback installer' $rc 2>/dev/null); print -r -- ${n:-0} }

# ---------- installing ----------

begin "curl | sh --yes installs, and a new terminal can rm and putback"
set_paths
print -r -- "export EDITOR=vim" >$rc
install --yes
expect "installer should succeed" '(( code == 0 ))'
expect "engine should be installed and runnable" '[[ -x $bin ]] && $bin --version >/dev/null'
expect "hooks should be installed" '[[ -f $data/shell/putback.zsh && -f $data/shell/init.zsh ]]'
expect "uninstaller should be installed" '[[ -f $data/uninstall.sh ]]'
expect "exactly one line should be added" '(( $(our_lines) == 1 ))'
expect "the user's own line should still be first" '[[ $(head -n 1 $rc) == "export EDITOR=vim" ]]'
expect "the data folder should be private" '[[ $(ls -ld $data) == drwx------* ]]'
mkdir $T/home/project && print -r -- "work" >$T/home/project/notes
user_shell 'rm -r project; putback'
expect "rm + putback in a new terminal should bring project/ back" '[[ $(<$T/home/project/notes) == work ]]'
finish_test

begin "it shows the exact line, then asks; answering 'n' leaves ~/.zshrc alone"
set_paths
print -r -- "alias ll='ls -l'" >$rc
cp $rc $T/rc.before
answer n
install
expect "installer should succeed" '(( code == 0 ))'
expect "~/.zshrc should be byte-for-byte unchanged" 'cmp -s $rc $T/rc.before'
expect "the engine should still be installed" '[[ -x $bin ]]'
expect "the line should be shown before the question" '[[ $(<$T/out) == *"[ -f "*"added by the Putback installer"*"Add it? [Y/n]"* ]]'
expect "it should say how to add the line later" 'grep -q "add this line to" $T/out'
finish_test

begin "answering 'y' adds the line"
set_paths
answer y
install
expect "exactly one line should be added" '(( $(our_lines) == 1 ))'
finish_test

begin "pressing Enter (the default) adds the line"
set_paths
answer ''
print >$T/answer
ANSWER=$T/answer
install
expect "exactly one line should be added" '(( $(our_lines) == 1 ))'
finish_test

begin "no terminal to ask on: ~/.zshrc is left alone and the line is printed"
set_paths
install
expect "installer should succeed" '(( code == 0 ))'
expect "~/.zshrc should not be created" '[[ ! -e $rc ]]'
expect "it should suggest --yes" 'grep -q -- "--yes" $T/out'
finish_test

begin "--no-modify-rc never touches ~/.zshrc, even with --yes"
set_paths
install --yes --no-modify-rc
expect "~/.zshrc should not be created" '[[ ! -e $rc ]]'
expect "the line should be printed" 'grep -q "added by the Putback installer" $T/out'
finish_test

begin "installing twice adds the line once, and fixes a missing final newline"
set_paths
printf 'export A=1' >$rc
install --yes
install --yes
expect "second install should succeed (upgrade)" '(( code == 0 ))'
expect "exactly one line, even after two installs" '(( $(our_lines) == 1 ))'
expect "the user's last line should be intact" '[[ $(head -n 1 $rc) == "export A=1" ]]'
finish_test

begin "a symlinked ~/.zshrc (dotfiles) stays a symlink, keeps its mode, and is restored exactly"
set_paths
mkdir $T/home/dotfiles
print -r -- "# my dotfiles" >$T/home/dotfiles/zshrc
chmod 600 $T/home/dotfiles/zshrc
cp -p $T/home/dotfiles/zshrc $T/rc.before
ln -s dotfiles/zshrc $rc
install --yes
expect "~/.zshrc should still be a symlink" '[[ -L $rc ]]'
expect "the real file should have the line" '(( $(grep -c "added by the Putback installer" $T/home/dotfiles/zshrc) == 1 ))'
uninstall --yes
expect "~/.zshrc should still be a symlink after uninstall" '[[ -L $rc ]]'
expect "the real file should be byte-for-byte what it was" 'cmp -s $T/home/dotfiles/zshrc $T/rc.before'
expect "its mode should still be 600" '[[ $(ls -l $T/home/dotfiles/zshrc) == -rw-------* ]]'
finish_test

begin "ZDOTDIR and XDG_DATA_HOME are respected"
ZDOT=$T/home/.config/zsh XDG=$T/home/xdg-data
mkdir -p $ZDOT
set_paths
install --yes
expect "the line should go to \$ZDOTDIR/.zshrc" '(( $(our_lines) == 1 ))'
expect "~/.zshrc should not be created" '[[ ! -e $T/home/.zshrc ]]'
expect "hooks should be under \$XDG_DATA_HOME" '[[ -f $XDG/putback/shell/init.zsh ]]'
mkdir $T/home/d
user_shell 'rm -r d; putback'
expect "rm + putback should work with these settings" '[[ -d $T/home/d ]]'
finish_test

# ---------- refusing ----------

begin "a damaged download (wrong checksum) installs nothing"
set_paths
mkdir $T/badrel
cp $REL/$ASSET $T/badrel/
print -r -- "0000000000000000000000000000000000000000000000000000000000000000  $ASSET" >$T/badrel/$ASSET.sha256
URL=file://$T/badrel
print -r -- "mine" >$rc
cp $rc $T/rc.before
install --yes
expect "installer should fail" '(( code != 0 ))'
expect "it should say why" 'grep -q "checksum" $T/err'
expect "no engine should be installed" '[[ ! -e $bin ]]'
expect "no data folder should be created" '[[ ! -e $data ]]'
expect "~/.zshrc should be unchanged" 'cmp -s $rc $T/rc.before'
finish_test

begin "a failed download installs nothing"
set_paths
URL=file://$T/nowhere
install --yes
expect "installer should fail" '(( code != 0 ))'
expect "no engine should be installed" '[[ ! -e $bin ]]'
finish_test

begin "it won't overwrite an 'putback' it didn't install"
set_paths
mkdir -p ${bin:h}
print -r -- "someone else's tool" >$bin
install --yes
expect "installer should fail" '(( code != 0 ))'
expect "the other file should be untouched" '[[ $(<$bin) == "someone else'"'"'s tool" ]]'
expect "~/.zshrc should not be created" '[[ ! -e $rc ]]'
finish_test

begin "--help works under curl | sh, and unknown options are refused"
set_paths
install --help
expect "--help should succeed" '(( code == 0 ))'
expect "--help should list --yes" 'grep -q -- "--yes" $T/out'
install --frobnicate
expect "unknown option should fail" '(( code != 0 ))'
expect "and install nothing" '[[ ! -e $bin ]]'
finish_test

begin "a download that stalls is tried 3 times, then fails clearly instead of hanging"
set_paths
# A server that takes each connection and never answers, and writes down
# how many it got.
perl -MIO::Socket::INET -e '
  my $s = IO::Socket::INET->new(LocalAddr => "127.0.0.1", LocalPort => 0, Listen => 5, ReuseAddr => 1) or die;
  open my $f, ">", $ARGV[0]; print $f $s->sockport; close $f;
  my ($n, @open) = (0);
  while (my $c = $s->accept) { push @open, $c; $n++; open my $g, ">", $ARGV[1]; print $g $n; close $g }
' $T/port $T/count &
stall=$!
for _ in {1..50}; do [[ -s $T/port ]] && break; sleep 0.1; done
URL=http://127.0.0.1:$(<$T/port)
integer started=$SECONDS
TIMEOUT=1
install --yes
integer took=$(( SECONDS - started ))
kill $stall 2>/dev/null; wait $stall 2>/dev/null
expect "installer should fail" '(( code != 0 ))'
expect "it should give up within 30 seconds (took ${took}s)" '(( took < 30 ))'
expect "it should try 3 times (tried $(<$T/count 2>/dev/null))" '[[ $(<$T/count) == 3 ]]'
expect "it should say the download stalled" 'grep -q "failed or stalled" $T/err'
expect "and install nothing" '[[ ! -e $bin && ! -e $rc ]]'
finish_test

# ---------- uninstalling ----------

begin "uninstall removes only our line and our files; rm is plain again"
set_paths
print -r -- "export EDITOR=vim" >$rc
print -r -- "# I like putback   # added by me, not the installer" >>$rc
cp $rc $T/rc.before
install --yes
uninstall --yes
expect "uninstaller should succeed" '(( code == 0 ))'
expect "~/.zshrc should be byte-for-byte what it was" 'cmp -s $rc $T/rc.before'
expect "the engine should be gone" '[[ ! -e $bin ]]'
expect "the hooks should be gone" '[[ ! -e $data/shell ]]'
expect "with nothing saved, the data folder should be gone" '[[ ! -e $data ]]'
user_shell 'whence -w rm'
expect "rm should be the plain command again" 'grep -q "rm: command" $T/out'
finish_test

begin "saved copies are kept unless the user says yes"
set_paths
install --yes
print -r -- "precious" >$T/home/f
user_shell 'rm f'
uninstall
expect "uninstaller should succeed" '(( code == 0 ))'
expect "saved copies should be kept (no terminal = no)" '[[ -n $(print -r -- $data/actions/*(/N)) ]]'
expect "it should say where they are" 'grep -q "Kept the saved copies" $T/out'
expect "the engine should still be removed" '[[ ! -e $bin ]]'
finish_test

begin "answering 'y' deletes the saved copies too"
set_paths
install --yes
print -r -- "x" >$T/home/f
user_shell 'rm f'
answer y
uninstall
expect "saved copies should be gone" '[[ ! -e $data/actions ]]'
expect "the data folder should be gone" '[[ ! -e $data ]]'
finish_test

begin "--purge deletes the saved copies without asking"
set_paths
install --yes
print -r -- "x" >$T/home/f
user_shell 'rm f'
uninstall --purge
expect "saved copies should be gone" '[[ ! -e $data ]]'
finish_test

begin "if the user edited our line, uninstall leaves ~/.zshrc alone and says so"
set_paths
install --yes
sed 's/added by the Putback installer/my putback line/' $rc >$T/rc.edited && cat $T/rc.edited >$rc
cp $rc $T/rc.before
uninstall --yes
expect "~/.zshrc should be unchanged" 'cmp -s $rc $T/rc.before'
expect "it should say so" 'grep -q "Didn.t find the Putback line" $T/out'
user_shell 'true'
expect "a new terminal should start without errors" '[[ ! -s $T/err ]]'
finish_test

begin "uninstall refuses without the installer's receipt, and deletes nothing"
set_paths
install --yes
rm $data/install-receipt
uninstall --yes
expect "uninstaller should fail" '(( code != 0 ))'
expect "the engine should still be there" '[[ -x $bin ]]'
finish_test

# ---------- bash ----------

begin "a bash user: both lines are shown, one question adds both, and bash can rm and putback"
set_paths
print -r -- "export EDITOR=vim" >$bashrc
answer y
install
expect "installer should succeed" '(( code == 0 ))'
expect "both lines should be shown before one question" '[[ $(<$T/out) == *"these lines will be added"*.zshrc*.bash*"Add them? [Y/n]"* ]]'
expect "the bash hook should be installed" '[[ -f $data/shell/putback.bash && -f $data/shell/init.bash ]]'
expect "exactly one line should be added to the bash file" '(( $(grep -c "added by the Putback installer" $bashrc) == 1 ))'
expect "the user's own line should still be first" '[[ $(head -n 1 $bashrc) == "export EDITOR=vim" ]]'
expect "zsh should be set up too" '(( $(our_lines) == 1 ))'
mkdir $T/home/project && print -r -- "work" >$T/home/project/notes
bash_shell 'rm -r project; putback; type -t rm'
expect "rm + putback in a new bash terminal should bring project/ back" '[[ $(<$T/home/project/notes) == work ]]'
expect "rm should be our function in bash" 'grep -qx function $T/out'
finish_test

begin "bash scripts keep the plain rm: only terminals you type in get the hook"
set_paths
touch $bashrc
install --yes
print -r -- "source $bashrc; type -t rm" >$T/script.bash
(cd $T/home && env -i $(env_for) bash --norc --noprofile $T/script.bash) >$T/out 2>$T/err
expect "a script should still see the plain rm (a file, not our function)" 'grep -qx file $T/out'
finish_test

begin "SHELL is bash and there's no bash startup file yet: it is created with our line"
set_paths
USER_SHELL=/bin/bash
install --yes
expect "the bash file should hold our line" '(( $(grep -c "added by the Putback installer" $bashrc 2>/dev/null) == 1 ))'
finish_test

begin "a zsh user who doesn't use bash: no bash startup file is created"
set_paths
USER_SHELL=/bin/zsh
install --yes
expect "zsh should be set up" '(( $(our_lines) == 1 ))'
expect "no bash startup file should be created" '[[ ! -e $bashrc ]]'
finish_test

begin "a release without the bash hook (0.1.0) still installs, for zsh only"
set_paths
touch $bashrc
URL=file://$REL_OLD
install --yes
expect "installer should succeed" '(( code == 0 ))'
expect "zsh should be set up" '(( $(our_lines) == 1 ))'
expect "the bash file should be left alone" '[[ ! -s $bashrc ]]'
uninstall --yes
expect "uninstall should succeed" '(( code == 0 ))'
expect "the zsh line should be gone" '(( $(our_lines) == 0 ))'
finish_test

begin "uninstall removes the bash line too, and leaves the user's lines exactly"
set_paths
print -r -- "export EDITOR=vim" >$bashrc
cp $bashrc $T/bashrc.before
install --yes
uninstall --yes
expect "uninstaller should succeed" '(( code == 0 ))'
expect "the bash file should be byte-for-byte what it was" 'cmp -s $bashrc $T/bashrc.before'
bash_shell 'type -t rm'
expect "rm should be plain in bash again" 'grep -qx file $T/out'
finish_test

if [[ $(uname -s) == Darwin ]]; then
  begin "macOS: no ~/.bash_profile is created when ~/.profile exists, so bash still reads it"
  set_paths
  print -r -- "export FROM_PROFILE=1" >$T/home/.profile
  USER_SHELL=/bin/bash
  install --yes
  expect "~/.bash_profile should not be created" '[[ ! -e $T/home/.bash_profile ]]'
  expect "it should say which line to add, and where" 'grep -q ".profile" $T/out'
  finish_test
fi

# ---------- summary ----------

print
print "$passed passed, $failed failed"
(( failed == 0 ))
