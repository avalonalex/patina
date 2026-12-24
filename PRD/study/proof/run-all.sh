#!/bin/zsh
# Run every test of the proof prototype on Patina's two backends, chibi and
# Gauche, and compare what they print.  A test that finds something wrong exits
# with an error or prints three stars.  Then the same tests with the second
# kernel, a checker written in Python, and damaged copies of the kernel, which
# the tests must notice.  It needs python3 and takes about half a minute.
#
#   PRD/study/proof/run-all.sh target/release/patina
#
# To play with the prototype instead, start a REPL that can find it, and
# import (patina proof):
#
#   target/release/patina -I PRD/study/proof/lib
P=${1:?usage: run-all.sh PATINA-BINARY}; P=${P:A}; D=${0:A:h}; O=$(mktemp -d); T=$D/tests
S=${D:h:h:h}/scripts/proof                # the tools that attack the kernel moved there; see #1224
cd $O
K=lib/patina/proof
typeset -A how args only
how=(vm "$P -I" tw "$P --tree-walker -I" chibi "chibi-scheme -I" gauche "gosh -r7 -I")
args=(run-good "$T/corpus-good.scm" run-bad "$T/corpus-good.scm $T/corpus-bad.scm"
      run-paradox "$T/corpus-paradox.scm" raw "" places "" levels "" door ""
      questions "$T/corpus-good.scm" environments "$T/corpus-good.scm"
      fake-eq "" tour "" ladder "" lying "" classical "" goals "" funext "" tauto ""
      reflection "" extract "" sort "" exercises "" written "" forge "forged-HOST")
only=(forge "vm tw")                    # uses Patina's own %record-set!
hosts=(vm tw)
for h in chibi gauche; do
  if command -v ${how[$h]%% *} > /dev/null; then hosts+=$h; else echo "no $h here: skipped"; fi
done
clean() {                               # without times, and with one spelling for '(), @ and ⊢
  grep -v ' ms$' $1 | sed "s/, [0-9.]* ms//; s/(quote ())/'()/g; s/|@|/@/g; s/|⊢|/⊢/g"
}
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
  $P $S/weaken.scm $g $D/$K/kernel.scm without/$g/$K/kernel.scm || exit 1
  for h in $hosts; do
    start without-$g $h $O/without/$g/lib $T/run-paradox.scm $T/corpus-paradox.scm $g
  done
done
# The tests again with the second kernel, which computes in another way.
python3 $D/second/assemble.py second || exit 1
for f in ${(k)args}; do [[ $f == forge ]] || start second-$f vm $O/second $T/$f.scm ${=args[$f]}; done
# A checker in Python that shares no code with either: the lists of the suite, the ladder,
# and 1,000 declarations changed at random.
python() {                              # output-name argument ...
  local o=$1; shift; ( python3 $S/oracle.py --scheme=$P --lib=$D/lib "$@" > $o 2>&1; echo $? > $o.rc ) &
}
python python-1 corpus; python python-2 changes 1 1000
python python-3 --lib=$O/second --casts=yes corpus; python python-4 --lib=$O/second --casts=yes changes 2 1000
# The ladder of theorems again, on a kernel without one of its rules, to see
# which theorems need it.
rules=(beta delta recursors-compute zeta quotients-compute K congruence eta proofs-are-equal level-laws)
grep -v '^(print' $T/ladder.scm > ladder.scm
$P -I $D/lib $T/write-ladder.scm ladder.scm ladder-declarations.scm || exit 1
start needs-all vm $D/lib $T/needs.scm ladder-declarations.scm
for r in $rules; do
  mkdir -p without/$r/$K; cp $D/$K/kernel.sld $D/$K/{core,file,standard}.* without/$r/$K
  $P $S/weaken.scm $r $D/$K/kernel.scm without/$r/$K/kernel.scm || exit 1
  start needs-$r vm $O/without/$r/lib $T/needs.scm ladder-declarations.scm
done
wait
# The tests of the kernel again, on a kernel with one mistake in it, which one of them
# must notice: a good declaration refused, a bad one accepted, or another answer.
notice() {
  local m=$1 t
  for t in run-bad raw places questions fake-eq levels door written; do
    timeout -s KILL 100 $P -I $O/without/$m/lib $T/$t.scm ${=args[$t]} > mistake-$t-$m 2>&1 || return
    # run-bad exits with an error.  A refusal in other words is one all the same.
    [[ $t == run-bad || $(clean mistake-$t-$m) == "$(clean $t.vm)" ]] || return
  done
  echo $m >> missed
}
mistakes=($($P $S/weaken.scm mistakes)); : > missed
for m in $mistakes; do
  mkdir -p without/$m/$K; cp $D/$K/*.s* without/$m/$K; cp $D/$K/../proof.sld without/$m/$K/..
  $P $S/weaken.scm $m $D/$K/kernel.scm without/$m/$K/kernel.scm || exit 1
  notice $m &
  while (( $(jobs -r | wc -l) >= 6 )); do sleep 0.05; done
done
wait
bad=0
# Two theorems forged in memory are in this file.  A fresh process must notice.
for h in $hosts; do start forged-checked $h $D/lib $T/check-file.scm forged-vm; done; wait
for f in ${(ok)args} without-$^guards; do
  line="$f:"
  for h in $hosts; do
    [[ -f $f.$h ]] || continue
    clean $f.$h > $f.$h.t
    if [[ $(cat $f.$h.rc) != 0 ]]; then line+=" $h=EXIT$(cat $f.$h.rc)"; bad=1
    elif grep -qF '***' $f.$h; then line+=" $h=WRONG"; bad=1
    elif ! cmp -s $f.vm.t $f.$h.t; then line+=" $h=differs"; bad=1
    else line+=" $h=ok"; fi
  done; echo $line
done
unnoticed=(${(f)"$(cat missed)"})
echo "Planted mistakes: ${#mistakes}, not noticed: ${unnoticed:-none}"; (( ${#unnoticed} )) && bad=1
# The second kernel gives other answers in two places.  It knows that a cast which
# still waits for its proof is a function, and it sees that a term which doubles
# 60 times is a small one.
for f in ${(ok)args}; do
  [[ -f second-$f.vm ]] && clean second-$f.vm | diff $f.vm.t - | sed -n "s/^> */$f: /p"
done | sed 's/[0-9]* wrong declarations/wrong declarations/' > second.txt
cmp - second.txt <<'END' && echo "The second kernel: the same, but for two known answers" || { cat second.txt; bad=1 }
door: a term that doubles 60 times: *** ACCEPTED ***
run-bad: *** ACCEPTED ***
run-bad: wrong declarations, 1 accepted, 0 crashed
END
for i in 1 2 3 4; do
  echo "The checker in Python, $i: $(tail -1 python-$i)"; [[ $(cat python-$i.rc) == 0 ]] || bad=1
done
for h in $hosts; do
  [[ $(cat forged-checked.$h) == "refused: (kernel) type mismatch: dishonest" ]] || { echo "forged and not noticed: $h"; bad=1 }
done
echo "The ladder, with all rules: $(cat needs-all.vm)"
for r in $rules; do echo "  without $r: $(cut -c1-300 needs-$r.vm)"; done
echo "outputs in $O"; exit $bad
