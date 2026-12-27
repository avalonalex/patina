#!/bin/bash
# usage: run.sh OUT BINARY...   Every timing of the probe, in 12 short processes, each with its own addresses. About a minute on each binary.
out=$1; shift; mkdir -p "$out"; unset MallocNanoZone
for p in $(seq 1 12); do for b in "$@"; do v=$(basename "$(dirname "$(dirname "$b")")")
  $b time ema,mand,sum track+known,boxc+known,box+known,self+known 6 32 3 > "$out/float-$v-$p.jsonl"
  $b time ema,mand,sum track+known,boxc+known,box+known,self+known 2 8192 6 > "$out/float8m-$v-$p.jsonl"
  $b time fib,tak design,oneload,callee,nat,lean,nat+lean,cold,fill,nofloat 6 32 5 > "$out/call-$v-$p.jsonl"
  $b time fib nathost,nathost+lean 6 32 5 > "$out/host-$v-$p.jsonl"
  $b time loop design,fill,known,cold,nofloat 6 32 3 > "$out/loop-$v-$p.jsonl"
  $b sites design,nat 64 2 8 > "$out/sites-$v-$p.jsonl"; $b sites design,nat 1 2 8 >> "$out/sites-$v-$p.jsonl"
done; done
