#!/bin/zsh
# Run every test of the proof prototype on Patina's two backends, chibi and
# Gauche, and compare what they print.  It takes about ten seconds.
#
#   PRD/study/proof/run-all.sh target/release/patina
#
# To play with the prototype instead, start a REPL that can find it, and
# import (patina proof):
#
#   target/release/patina -I PRD/study/proof/lib
P=${1:?usage: run-all.sh PATINA-BINARY}; P=${P:A}; D=${0:A:h}; O=$(mktemp -d); T=$D/tests; cd $O
typeset -A how args only
how=(vm "$P -I $D/lib" tw "$P --tree-walker -I $D/lib"
     chibi "chibi-scheme -I $D/lib" gauche "gosh -r7 -I $D/lib")
args=(run-good "$T/corpus-good.scm" run-bad "$T/corpus-good.scm $T/corpus-bad.scm"
      fake-eq "" tour "" lying "" classical "" goals "" funext "" tauto ""
      extract "" sort "" forge "")
only=(forge "vm tw")                    # uses Patina's own %record-set!
hosts=(vm tw)
for h in chibi gauche; do
  if command -v ${how[$h]%% *} > /dev/null; then hosts+=$h; else echo "no $h here: skipped"; fi
done
for f in ${(k)args}; do for h in $hosts; do
  [[ -n ${only[$f]} && " ${only[$f]} " != *" $h "* ]] && continue
  ( timeout -s KILL 100 ${=how[$h]} $T/$f.scm ${=args[$f]} > $f.$h 2>&1; echo $? > $f.$h.rc ) &
  while (( $(jobs -r | wc -l) >= 6 )); do sleep 0.05; done
done; done; wait
bad=0
for f in ${(ok)args}; do
  line="$f:"
  for h in $hosts; do
    [[ -f $f.$h ]] || continue
    # times differ, and chibi writes '() in full
    grep -v ' ms$' $f.$h | sed "s/, [0-9.]* ms//; s/(quote ())/'()/g" > $f.$h.t
    if [[ $(cat $f.$h.rc) != 0 ]]; then line+=" $h=EXIT$(cat $f.$h.rc)"; bad=1
    elif ! cmp -s $f.vm.t $f.$h.t; then line+=" $h=differs"; bad=1
    else line+=" $h=ok"; fi
  done; echo $line
done
echo "outputs in $O"; exit $bad
