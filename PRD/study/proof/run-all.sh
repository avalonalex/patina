#!/bin/zsh
# Run every test of the proof prototype on Patina's two backends, chibi and
# Gauche, and compare what they print.  It takes about twenty seconds.
#
#   PRD/study/proof/run-all.sh target/release/patina
#
# To play with the prototype instead, start a REPL that can find it, and
# import (patina proof):
#
#   target/release/patina -I PRD/study/proof/lib
P=${1:?usage: run-all.sh PATINA-BINARY}; P=${P:A}; D=${0:A:h}; O=$(mktemp -d); T=$D/tests; cd $O
K=lib/patina/proof
typeset -A how args only
how=(vm "$P -I" tw "$P --tree-walker -I" chibi "chibi-scheme -I" gauche "gosh -r7 -I")
args=(run-good "$T/corpus-good.scm" run-bad "$T/corpus-good.scm $T/corpus-bad.scm"
      run-paradox "$T/corpus-paradox.scm" raw "" door "" environments "$T/corpus-good.scm"
      fake-eq "" tour "" ladder "" lying "" classical "" goals "" funext "" tauto ""
      reflection "" extract "" sort "" written "" forge "forged-HOST")
only=(forge "vm tw")                    # uses Patina's own %record-set!
hosts=(vm tw)
for h in chibi gauche; do
  if command -v ${how[$h]%% *} > /dev/null; then hosts+=$h; else echo "no $h here: skipped"; fi
done
start() {                               # output-name host library-root file argument ...
  local o=$1.$2 h=$2 lib=$3; shift 3
  ( timeout -s KILL 100 ${=how[$h]} $lib "$@" > $o 2>&1; echo $? > $o.rc ) &
  while (( $(jobs -r | wc -l) >= 6 )); do sleep 0.05; done
}
for f in ${(k)args}; do for h in $hosts; do
  [[ -n ${only[$f]} && " ${only[$f]} " != *" $h "* ]] && continue
  start $f $h $D/lib $T/$f.scm ${=args[$f]//HOST/$h}
done; done
# Each paradox again, on a kernel without the one guard that refuses it.
guards=(${(uo)$(grep -oE '^\([a-z-]+ "' $T/corpus-paradox.scm | tr -d '( "')})
for g in $guards; do
  mkdir -p without/$g/$K; cp $D/$K/kernel.sld $D/$K/core.* without/$g/$K
  $P $T/weaken.scm $g $D/$K/kernel.scm without/$g/$K/kernel.scm || exit 1
  for h in $hosts; do
    start without-$g $h $O/without/$g/lib $T/run-paradox.scm $T/corpus-paradox.scm $g
  done
done
# The corpora again, on a kernel with one mistake in it, which they must notice.
mistakes=($($P $T/weaken.scm mistakes))
for m in $mistakes; do
  mkdir -p without/$m/$K; cp $D/$K/*.s* without/$m/$K; cp $D/$K/../proof.sld without/$m/$K/..
  $P $T/weaken.scm $m $D/$K/kernel.scm without/$m/$K/kernel.scm || exit 1
  start mistake-$m vm $O/without/$m/lib $T/run-bad.scm $T/corpus-good.scm $T/corpus-bad.scm
  for t in raw door written; do start mistake-$t-$m vm $O/without/$m/lib $T/$t.scm; done
done
# The ladder of theorems again, on a kernel without one of its rules, to see
# which theorems need it.
rules=(recursors-compute quotients-compute proofs-are-equal K eta level-laws)
grep -v '^(print' $T/ladder.scm > ladder.scm
$P -I $D/lib $T/write-ladder.scm ladder.scm ladder-declarations.scm || exit 1
start needs-all vm $D/lib $T/needs.scm ladder-declarations.scm
for r in $rules; do
  mkdir -p without/$r/$K; cp $D/$K/kernel.sld $D/$K/file.* without/$r/$K
  $P $T/weaken.scm $r $D/$K/kernel.scm without/$r/$K/kernel.scm || exit 1
  start needs-$r vm $O/without/$r/lib $T/needs.scm ladder-declarations.scm
done
wait
bad=0
# Two theorems forged in memory are in this file.  A fresh process must notice.
for h in $hosts; do start forged-checked $h $D/lib $T/check-file.scm forged-vm; done; wait
for f in ${(ok)args} without-$^guards; do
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
missed=()
for m in $mistakes; do          # a good declaration refused, or a bad one accepted
  [[ $(cat mistake-$m.vm.rc) == 0 ]] && ! grep -q ACCEPTED mistake-$m.vm &&
    cmp -s mistake-raw-$m.vm raw.vm && cmp -s mistake-door-$m.vm door.vm && cmp -s mistake-written-$m.vm written.vm && missed+=$m
done
echo "Planted mistakes: ${#mistakes}, not noticed: ${missed:-none}"; (( ${#missed} )) && bad=1
for h in $hosts; do
  [[ $(cat forged-checked.$h) == "refused: (kernel) type mismatch: dishonest" ]] || { echo "forged and not noticed: $h"; bad=1 }
done
echo "The ladder, with all rules: $(cat needs-all.vm)"
for r in $rules; do echo "  without $r: $(cat needs-$r.vm)"; done
echo "outputs in $O"; exit $bad
