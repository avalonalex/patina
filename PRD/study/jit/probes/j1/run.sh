#!/bin/bash
# usage: run.sh OUT BINARY...   Every timing of the probe, in three processes. About a minute on each binary.
out=$1; shift; mkdir -p "$out"; unset MallocNanoZone
for p in 1 2 3; do for b in "$@"; do v=$(basename "$(dirname "$(dirname "$b")")")
  $b time ema,mand,sum track+known,boxc+known,box+known,self+known 16 32 4 > "$out/float-$v-$p.jsonl"
  $b time ema,mand,sum track+known,boxc+known,box+known,self+known 6 8192 8 > "$out/float8m-$v-$p.jsonl"
  $b time fib,tak design,oneload,callee,nat,lean,nat+lean,cold,fill,nofloat 16 32 8 > "$out/call-$v-$p.jsonl"
  $b time fib nathost,nathost+lean 16 32 8 > "$out/host-$v-$p.jsonl"
  $b time loop design,fill,known,cold,nofloat 16 32 4 > "$out/loop-$v-$p.jsonl"
  $b sites design,nat 64 6 8 > "$out/sites-$v-$p.jsonl"; $b sites design,nat 1 6 8 >> "$out/sites-$v-$p.jsonl"
done; done
