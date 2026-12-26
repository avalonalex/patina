#!/bin/bash
# run-all.sh [--record] [NAME...]: the tests of this prototype on every Scheme that is there:
# Patina's two backends, chibi and Gauche.  Each test has to write what tests/expected/NAME.txt
# says, on all of them.  --record writes that file with what Patina's VM says; look at the
# difference before you commit it.
#   PATINA      the binary (default: target/release/patina of this checkout)
#   JOBS        how many at a time (default 4)
#   LINES_MAX   how many lines of a difference to show (default 10)
here=$(cd "$(dirname "$0")" && pwd); root=$(cd "$here/../../.." && pwd)
patina=${PATINA:-$root/target/release/patina}
export PATINA_LIBRARY_PATH=$root/lib
out=$(mktemp -d); trap 'rm -rf "$out"' EXIT
# the other systems find (patina proof) here, and nothing else of lib/
mkdir -p "$out/hosts/patina" && ln -s "$root"/lib/patina/proof{,.sld} "$out/hosts/patina/"
if [ "$1" = --record ]; then record=1; shift; fi
names=("$@")
[ $# = 0 ] && names=($(cd "$here/tests" && ls *.scm | grep -v '^harness' | sed 's/\.scm$//'))
engines=()
[ -x "$patina" ] && engines+=(vm tree-walker) || echo "no $patina: build it, or set PATINA"
for e in chibi-scheme gosh; do
  command -v $e >/dev/null && engines+=($e) || echo "$e is not here: skipped"
done
run() {                                 # engine, test
  cd "$here/tests" || exit 1; ulimit -t 120   # seconds of processor time
  local ours=(-I "$here/lib" -I "$here/tests/files")
  case $1 in
    vm) "$patina" "${ours[@]}" "$2.scm";;
    tree-walker) "$patina" --tree-walker "${ours[@]}" "$2.scm";;
    chibi-scheme) chibi-scheme "${ours[@]}" -I "$out/hosts" "$2.scm";;
    gosh) gosh -r7 "${ours[@]}" -I "$out/hosts" "$2.scm";;
  esac >"$out/$1.$2.all" 2>&1 </dev/null
  echo $? >"$out/$1.$2.status"
  # chibi warns of a name that is not imported and of too many arguments; tests have both on purpose
  grep -v -e '^WARNING: reference to undefined variable' -e '^WARNING: too many args for opcode' \
    "$out/$1.$2.all" >"$out/$1.$2"
}
if [ -n "$record" ]; then
  mkdir -p "$here/tests/expected"
  for n in "${names[@]}"; do run vm "$n"; cp "$out/vm.$n" "$here/tests/expected/$n.txt"; done
  exit
fi
for n in "${names[@]}"; do
  for e in "${engines[@]}"; do
    while [ "$(jobs -rp | wc -l)" -ge "${JOBS:-4}" ]; do sleep 0.05; done
    run "$e" "$n" &
  done
done
wait
bad=0
for n in "${names[@]}"; do
  line=""
  for e in "${engines[@]}"; do
    expected=$here/tests/expected/$n.txt
    if cmp -s "$out/$e.$n" "$expected" && [ "$(cat "$out/$e.$n.status")" = 0 ]; then
      line+=" $e"
    else
      bad=$((bad+1)); line+=" [$e DIFFERS]"
      diff "$expected" "$out/$e.$n" | head -${LINES_MAX:-10}
    fi
  done
  echo "$n:$line"
done
[ $bad = 0 ] && echo "all as expected" || { echo "$bad runs differ"; exit 1; }
