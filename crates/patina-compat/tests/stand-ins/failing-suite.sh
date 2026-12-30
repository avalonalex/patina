#!/bin/sh
# Stands in for `patina` in `suite_log_is_read_before_scratch_is_removed`
# (src/run.rs): a suite with one failure, whose log is in the directory that it
# ran in. It writes that directory's name beside the program.
previous=
for arg do
    if [ "$previous" = --diagnostics-file ]; then
        printf '%s\n' '{"protocol":"patina-diagnostics","version":1}' > "$arg"
    fi
    previous=$arg
    program=$arg
done
pwd > "$program.scratch"
cat > suite.log <<'LOG'
Test begin:
  test-name: logged failure
  source-form: (+ 1 1)
Test end:
  result-kind: fail
  actual-value: 2
  expected-value: 3
LOG
printf '%s\n' '%%%% Starting test suite (Writing full log to "suite.log")' '# of failures      1'
