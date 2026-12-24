"""The `targets` mode of scripts/benchmarks.py (#941, GC stage 4e.1): the
capture targets, as the owner ruled them on #782 (ruling 5, 2026-11-28).

Each capture probe in crates/patina-tests/bench_programs/gc/targets.json
runs beside its twin, the same program with every capture replaced by a
call that captures nothing, and is judged per operation: (probe - twin)
divided by the probe's count of captures, re-entries or applications.
The two run back to back on one side under one environment size, their
order alternating by round.

The base side is the basis, the revision targets.json names: `main` at
4e.1's merge, before stack D. It is built once per SDK into
target/benchmark-runs/basis/ and run from there, so a later run neither
rebuilds it nor depends on a worktree. `--base` names another revision, for
attribution: its ratios are reported and not judged.

Judged, where the basis has figures and the run and the basis are on the
machine targets.json names (the instruction ratios also need the targets'
rounds, and a base that is the basis):
- instructions per op: a probe fails when the 95% interval of its per-op
  ratio, branch over the mean of its round's two base runs, lies wholly
  above the limit (1.02); the probes' geomean, taken per round, fails when
  its interval lies wholly above 1.01. A probe whose per-op figure is not
  positive, a twin that costs as much as it does, has no ratio: it fails,
  is left out of the geomean, and the others are judged (#1213);
- charged bytes per op, from `bytes-allocated` read with no collection
  forced: identical in every run and never above the basis, to the
  targets' resolution (0.1 B): a probe's charge moves by tens of bytes
  between runs of one binary, under 0.01 B per op (measured 2026-11-29);
- retention: the live bytes per kept capture of the retention probe,
  probe less twin after two `(gc)`s in runs of their own, the median never
  above the basis by more than its resolution (1 B);
- footprint: no run's peak past twice the basis's highest run (the owner's
  ruling on #941, 2026-11-29: ctakdeep's basis runs span 2.19x).

Reported only: cycles per op with the toy's expectation
(scripts/gc_probes/continuation_toy.rs), and user time per op beside the
oracle column, each oracle's time per op for the same probe less its twin
as targets.json records it (chez, chibi and Gauche, measured by hand; a
probe of continuation prompts runs in none of them); every run's peak
footprint with its count of modes; and each twin's own instruction ratio,
which reads `abort100`: its twin returns through the frames the probe
cuts.

Only the instruction ratios need the targets' rounds; the stored-basis
gates judge any run on the basis's machine. A basis is taken only over
the targets' rounds, on the machine targets.json names.

A probe may name its program as written before a feature it uses
(`before`, #1029 Q1 (i)), as a workload of the gc mode may, and its twin's
too where the twin uses the feature: a side whose binary lacks the feature
runs those in their places, so that the stored basis, a binary older than
the feature, stays measurable. The report notes each probe a side ran an
earlier program of.

`--update-basis` measures one side, the checkout or `--base`'s revision,
and writes its figures into targets.json as the basis. Nothing else
changes them.
"""
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import shutil
import statistics
import subprocess
import sys

import gc_bench

ROOT = gc_bench.ROOT
GC = gc_bench.GC
TARGETS = GC / 'targets.json'

# The charge without a collection: what `bytes-allocated` has counted and
# how many collections ran, read once the program ends.
EPILOGUE = """
(import (patina debug))
(let ((s (gc-stats)))
  (display "GC_FINAL")
  (for-each (lambda (k)
              (let ((p (assq k s)))
                (display " ") (display k) (display "=") (display (if p (cdr p) "none"))))
            '(bytes-allocated collections))
  (newline))
"""

# A footprint this much above the one below it starts a new mode.
MODE_STEP = 1.05


class TargetsError(Exception):
    pass


def load_targets(path=TARGETS):
    """targets.json, checked: each probe's programs exist, an earlier one
    and its feature's check included, its ops are a positive count, and
    the retention probe is one of the probes."""
    table = json.loads(Path(path).read_text())
    names = [p['name'] for p in table['probes']]
    if len(names) != len(set(names)):
        raise TargetsError(f'{path}: a probe named twice')
    for probe in table['probes']:
        for key in ('probe', 'twin'):
            if not (GC / probe[key]).is_file():
                raise TargetsError(f'{probe["name"]}: no {key} program at {probe[key]}')
        before = probe.get('before')
        for key in ('probe', 'twin'):
            if before and key in before and not (GC / before[key]).is_file():
                raise TargetsError(f'{probe["name"]}: no earlier {key} program at {before[key]}')
        if before and not gc_bench.feature_program(before['feature']).is_file():
            raise TargetsError(f'{probe["name"]}: no check of the feature {before["feature"]}')
        if probe['probe'] == probe['twin']:
            raise TargetsError(f'{probe["name"]}: the twin is the probe')
        if not isinstance(probe['ops'], int) or probe['ops'] <= 0:
            raise TargetsError(f'{probe["name"]}: ops must be a positive count')
    if table['retention']['probe'] not in names:
        raise TargetsError(f'the retention probe {table["retention"]["probe"]} is not a probe')
    for key in ('instructions', 'geomean', 'footprint'):
        if not table['limits'][key] > 1:
            raise TargetsError(f'the {key} limit must be above 1')
    for key in ('bytes_per_op', 'live_bytes_per_kept'):
        if not table['resolution'][key] > 0:
            raise TargetsError(f'the {key} resolution must be above 0')
    return table


def cpu_model():
    """The machine, as the basis records it."""
    if sys.platform == 'darwin':
        result = subprocess.run(['sysctl', '-n', 'machdep.cpu.brand_string'], text=True, capture_output=True)
        if result.returncode == 0 and result.stdout.strip():
            return result.stdout.strip()
    return platform.processor() or platform.machine()


def sdk_name():
    """The SDK a build links against, by the canonical name its
    SDKSettings.json gives (`macosx27.2`): SDKROOT's (which Xcode's python3
    sets when the caller has not), or the one xcrun picks. Xcode's
    versioned names are links to an unversioned `MacOSX.sdk`, so the path
    alone does not say which SDK it is. 'none' off macOS."""
    if sys.platform != 'darwin':
        return 'none'
    root = os.environ.get('SDKROOT')
    if not root:
        result = subprocess.run(['xcrun', '--show-sdk-path'], text=True, capture_output=True)
        root = result.stdout.strip() if result.returncode == 0 else 'unknown'
    try:
        return json.loads((Path(root) / 'SDKSettings.json').read_text())['CanonicalName']
    except (OSError, ValueError, KeyError):
        return Path(root).name or 'unknown'


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def basis_side(revision, env, keep_worktree=False):
    """The side for `revision`: its binary, lib/ and manifest archived under
    target/benchmark-runs/basis/<sha>-<sdk>/, built there once per SDK."""
    sha = subprocess.run(['git', 'rev-parse', revision], cwd=ROOT, capture_output=True, text=True,
                         check=True).stdout.strip()
    archive = ROOT / 'target/benchmark-runs/basis' / f'{sha[:12]}-{sdk_name()}'
    binary = archive / 'target/release/patina'
    if not binary.exists():
        worktree, _ = gc_bench.base_checkout(sha, ROOT / 'target/benchmark-runs/worktrees')
        try:
            built = gc_bench.build_side('base', worktree, env)
            shutil.rmtree(archive, ignore_errors=True)
            binary.parent.mkdir(parents=True)
            shutil.copy2(worktree / 'Cargo.toml', archive / 'Cargo.toml')
            shutil.copytree(worktree / 'lib', archive / 'lib')
            shutil.copy2(built['binary'], binary)
        finally:
            if not keep_worktree:
                subprocess.run(['git', 'worktree', 'remove', '--force', str(worktree)], cwd=ROOT, check=False)
    return {'label': 'base', 'root': str(archive), 'binary': str(binary), 'example': None}, sha


def program(probe, which, side):
    """A probe's program or its twin's, as gc_bench runs a workload on
    `side`: a side whose binary lacks the feature a probe's `before` names
    runs the probe, and the twin where `before` names one, as written
    before it (gc_bench.for_side)."""
    source = probe[which]
    before = probe.get('before')
    if before and which in before and not gc_bench.has_feature(side, before['feature']):
        source = before[which]
    return {'name': f'{probe["name"]}.{which}', 'kind': 'patina', 'source': source}


def earlier_programs(table, sides, failed=()):
    """{probe: {side: [probe program, twin program]}} for each probe a
    side ran an earlier program of, the failed ones left out; and one line
    printed for each."""
    notes = {}
    for probe in table['probes']:
        before = probe.get('before')
        if not before or probe['name'] in failed:
            continue
        ran = {label: [program(probe, which, side)['source'] for which in ('probe', 'twin')]
               for label, side in sides.items()}
        earlier = [before[which] for which in ('probe', 'twin') if which in before]
        if any(source in earlier for sources in ran.values() for source in sources):
            notes[probe['name']] = ran
            print(f'EARLIER PROGRAM {probe["name"]}: '
                  + ', '.join(f'{label} ran {" and ".join(sources)}' for label, sources in sorted(ran.items()))
                  + f' (a binary without {before["feature"]} runs {" and ".join(earlier)})')
    return notes


def measure(args, table, sides, order, scratch):
    """Per round, under one environment size: each probe and its twin on
    each side in `order`; then the retention probe and its twin, each
    after (gc), on each side. Rows of metrics, and failures by probe."""
    rng = random.Random(args.seed)
    retention = next(p for p in table['probes'] if p['name'] == table['retention']['probe'])
    rows, failed = [], {}
    for round_number in range(args.rounds):
        pad = rng.randrange(gc_bench.PAD_MAX)
        jobs = [(probe, 'ops', EPILOGUE) for probe in table['probes']]
        jobs.append((retention, 'retention', gc_bench.EPILOGUE))
        for probe, kind, epilogue in jobs:
            name = probe['name']
            if name in failed:
                continue
            pair = ('probe', 'twin') if round_number % 2 == 0 else ('twin', 'probe')
            for position, side in enumerate(order):
                for which in pair:
                    try:
                        metrics = gc_bench.run_one(sides[side], program(probe, which, sides[side]), 'vm', scratch, pad,
                                                   args.timeout, epilogue)
                    except RuntimeError as error:
                        failed[name] = f'{side} {which}: {error}'
                        break
                    expected = probe['output' if which == 'probe' else 'twin_output']
                    if metrics.pop('output') != expected:
                        failed[name] = f'{side} {which}: printed something other than {expected!r}'
                        break
                    rows.append({'probe': name, 'kind': kind, 'which': which, 'side': side,
                                 'round': round_number, 'position': position, 'pad': pad, 'metrics': metrics})
                if name in failed:
                    break
        print(f'round {round_number + 1} of {args.rounds} done', flush=True)
    return rows, failed


# ---------------------------------------------------------------- analysis

def pairs(rows, kind):
    """{(probe, round, side, position): {'probe': metrics, 'twin': metrics}}
    for the rows of `kind`, keeping only complete pairs."""
    out = {}
    for row in rows:
        if row['kind'] == kind:
            out.setdefault((row['probe'], row['round'], row['side'], row['position']), {})[row['which']] = row['metrics']
    return {key: pair for key, pair in out.items() if len(pair) == 2}


def per_op(rows, ops):
    """Each run pair's figures per op: instructions, cycles, the charged
    bytes' difference (whole, and per op), the probe's peak footprint, and
    the twin's own instructions."""
    out = {}
    for key, pair in pairs(rows, 'ops').items():
        probe, twin = pair['probe'], pair['twin']
        n = ops[key[0]]

        def delta(metric):
            if probe.get(metric) is None or twin.get(metric) is None:
                return None
            return (probe[metric] - twin[metric]) / n
        charged = (None if probe.get('bytes_allocated') is None or twin.get('bytes_allocated') is None
                   else probe['bytes_allocated'] - twin['bytes_allocated'])
        user = delta('user_s')
        out[key] = {'instructions': delta('instructions'), 'cycles': delta('cycles'),
                    'ns': None if user is None else user * 1e9, 'bytes_delta': charged,
                    'footprint': probe.get('peak_footprint'), 'twin_instructions': twin.get('instructions')}
    return out


def round_ratios(figures, probe, metric, order, dropped=None):
    """Per round: branch over the mean of the round's base runs.

    A non-positive per-op figure means the probe measured nothing: for a
    gated metric it raises, and `summarize` fails that probe. For a metric
    only reported, where `dropped` is a list, it is noise on a short probe
    (poll-callcc's cycles per op are tens, #969): that round is left out of
    the metric's ratios and its number appended to `dropped`, for the
    report to say."""
    rounds = {}
    for (name, round_number, side, _), f in figures.items():
        if name == probe and f.get(metric) is not None:
            rounds.setdefault(round_number, {}).setdefault(side, []).append(f[metric])
    ratios = {}
    for round_number, by_side in sorted(rounds.items()):
        base, branch = by_side.get('base'), by_side.get('branch')
        if 'base' in order and base and branch:
            mean = statistics.mean(base)
            if mean <= 0 or branch[0] <= 0:
                if dropped is not None:
                    dropped.append(round_number)
                    continue
                raise TargetsError(f'{probe}: {metric} per op is not positive ({branch[0]} over {mean})')
            ratios[round_number] = branch[0] / mean
    return ratios


def interval(ratios):
    """The geomean of the ratios with its bootstrap 95% interval."""
    values = list(ratios.values())
    if not values:
        return None
    low, high = gc_bench.bootstrap(values)
    return [gc_bench.geomean(values), low, high]


def modes(values):
    """How many modes the footprints fall in, a mode starting MODE_STEP
    above the value below it."""
    count, previous = 0, None
    for value in sorted(v for v in values if v):
        if previous is None or value > previous * MODE_STEP:
            count += 1
        previous = value
    return count


def median_of(figures, probe, side, metric):
    values = [f[metric] for (name, _, s, _), f in figures.items()
              if name == probe and s == side and f.get(metric) is not None]
    return statistics.median(values) if values else None


def summarize(rows, table, order):
    """Per probe: each side's figures per op, the ratios with intervals,
    and the branch's charged bytes and footprints; the per-round geomean;
    the retention probe's live bytes per kept capture."""
    ops = {p['name']: p['ops'] for p in table['probes']}
    figures = per_op(rows, ops)
    summary, ratios_by_probe = [], {}
    measured = 'branch' if 'branch' in order else order[-1]
    for probe in table['probes']:
        name = probe['name']
        entry = {'probe': name, 'ops': probe['ops'], 'toy': probe.get('toy'), 'oracle': probe.get('oracle')}
        for side in sorted(set(order)):
            for metric in ('instructions', 'cycles', 'ns'):
                entry[f'{side}_{metric}_per_op'] = median_of(figures, name, side, metric)
            per = sorted(f['bytes_delta'] / probe['ops'] for (n, _, s, _), f in figures.items()
                         if n == name and s == side and f['bytes_delta'] is not None)
            entry[f'{side}_bytes_per_op_range'] = [per[0], per[-1]] if per else None
            entry[f'{side}_bytes_per_op'] = statistics.median(per) if per else None
            entry[f'{side}_footprints'] = [f['footprint'] for (n, _, s, _), f in sorted(figures.items())
                                           if n == name and s == side and f['footprint']]
        entry['footprint_modes'] = modes(entry.get(f'{measured}_footprints', []))
        if 'base' in order:
            # A probe with no ratio fails alone: the others were measured too.
            try:
                ratios_by_probe[name] = round_ratios(figures, name, 'instructions', order)
                entry['instructions_ratio'] = interval(ratios_by_probe[name])
            except TargetsError as error:
                entry['instructions_ratio'] = None
                entry['instructions_note'] = str(error)
            dropped = []
            entry['cycles_ratio'] = interval(round_ratios(figures, name, 'cycles', order, dropped))
            entry['cycles_dropped_rounds'] = dropped
            entry['twin_instructions_ratio'] = interval(round_ratios(figures, name, 'twin_instructions', order))
        summary.append(entry)
    geomean = None
    if ratios_by_probe:
        rounds = set.intersection(*(set(r) for r in ratios_by_probe.values())) if ratios_by_probe else set()
        per_round = {r: gc_bench.geomean([ratios_by_probe[p][r] for p in ratios_by_probe]) for r in sorted(rounds)}
        geomean = interval(per_round)
    kept = table['retention']['kept']
    retention = {'probe': table['retention']['probe'], 'kept': kept}
    for side in sorted(set(order)):
        # One value a run, repeats kept: the gate reads their median.
        values = sorted((pair['probe']['live_bytes'] - pair['twin']['live_bytes']) / kept
                        for (_, _, s, _), pair in pairs(rows, 'retention').items()
                        if s == side and pair['probe'].get('live_bytes') is not None
                        and pair['twin'].get('live_bytes') is not None)
        retention[f'{side}_live_bytes_per_kept'] = values
    return summary, geomean, retention


def judge(summary, geomean, retention, table, gates):
    """Each gate's verdict: 'pass', 'FAIL', or why it was not judged.
    `gates` is {'ratios': bool or reason, 'basis': bool or reason}: whether
    the instruction ratios are judged (a run against the basis, on its
    machine, with enough rounds) and whether the figures are judged against
    the basis's stored ones (it has some, and this is its machine)."""
    limits = table['limits']
    basis = {p['name']: p.get('basis') or {} for p in table['probes']}
    failures = {}

    def ratio_verdict(ratio, limit):
        if gates['ratios'] is not True:
            return gates['ratios']
        if ratio is None:
            return 'no ratio'
        return 'FAIL' if ratio[1] > limit else 'pass'

    for entry in summary:
        name = entry['probe']
        verdicts = {'instructions': 'FAIL' if entry.get('instructions_note')
                    else ratio_verdict(entry.get('instructions_ratio'), limits['instructions'])}
        stored = basis[name]
        span = entry.get('branch_bytes_per_op_range')
        resolution = table['resolution']['bytes_per_op']
        if span and span[1] - span[0] > resolution:
            verdicts['bytes'] = 'FAIL'
            entry['bytes_note'] = f'charged bytes per op differ between runs by more than {resolution}: {span}'
        elif gates['basis'] is not True:
            verdicts['bytes'] = gates['basis']
        elif not span or stored.get('bytes_per_op') is None:
            verdicts['bytes'] = 'no figure'
        else:
            verdicts['bytes'] = 'FAIL' if entry['branch_bytes_per_op'] > stored['bytes_per_op'] + resolution else 'pass'
            if verdicts['bytes'] == 'FAIL':
                entry['bytes_note'] = f'{entry["branch_bytes_per_op"]:.2f} B per op, over the basis {stored["bytes_per_op"]}'
        footprints = entry.get('branch_footprints', [])
        if gates['basis'] is not True:
            verdicts['footprint'] = gates['basis']
        elif not footprints or not stored.get('footprint_max'):
            verdicts['footprint'] = 'no figure'
        else:
            verdicts['footprint'] = ('FAIL' if max(footprints) > limits['footprint'] * stored['footprint_max']
                                     else 'pass')
        entry['verdicts'] = verdicts
        for gate, verdict in verdicts.items():
            if verdict == 'FAIL':
                failures[f'{name} {gate}'] = entry.get(f'{gate}_note') or verdict
    geomean_verdict = ratio_verdict(geomean, limits['geomean'])
    if geomean_verdict == 'FAIL':
        failures['geomean instructions'] = 'FAIL'
    values = retention.get('branch_live_bytes_per_kept', [])
    stored = (table['retention'].get('basis') or {}).get('live_bytes_per_kept')
    resolution = table['resolution']['live_bytes_per_kept']
    if gates['basis'] is not True:
        retention['verdict'] = gates['basis']
    elif not values or stored is None:
        retention['verdict'] = 'no figure'
    else:
        retention['verdict'] = 'FAIL' if statistics.median(values) > stored + resolution else 'pass'
    if retention['verdict'] == 'FAIL':
        failures['retention'] = (f'{statistics.median(values):.1f} live bytes per kept capture, over the basis '
                                 f'{stored} by more than {resolution}')
    return geomean_verdict, failures


def gates_for(table, base_sha, cpu, rounds):
    """Which gates a run can judge, or why not."""
    basis = table.get('basis') or {}
    if not basis:
        return {'ratios': 'no basis', 'basis': 'no basis'}
    if basis.get('cpu') != table['machine']:
        other = f'not judged: the basis was taken on {basis.get("cpu")}, not on {table["machine"]}'
        return {'ratios': other, 'basis': other}
    if cpu != table['machine']:
        other = f'not judged: this is {cpu}, not {table["machine"]}'
        return {'ratios': other, 'basis': other}
    if base_sha is None:
        ratios = 'no base side'
    elif base_sha != basis['revision']:
        ratios = 'attribution: the base is not the basis'
    elif rounds < table['rounds']:
        ratios = f'not judged: fewer than {table["rounds"]} rounds'
    else:
        ratios = True
    return {'ratios': ratios, 'basis': True}


def basis_figures(summary, retention, side, resolution):
    """The figures --update-basis stores, from one side's runs: each
    probe's medians, its highest charge per op and its footprints' range,
    and the retention probe's highest live bytes per kept capture."""
    probes = {}
    for entry in summary:
        span = entry[f'{side}_bytes_per_op_range']
        if not span or span[1] - span[0] > resolution:
            raise TargetsError(f'{entry["probe"]}: the charged bytes per op differ between runs by more than '
                               f'{resolution} ({span}); a basis needs them identical at that resolution')
        footprints = entry[f'{side}_footprints']
        probes[entry['probe']] = {
            'instructions_per_op': round(entry[f'{side}_instructions_per_op']),
            'cycles_per_op': round(entry[f'{side}_cycles_per_op']),
            'bytes_per_op': round(span[1], 2),
            'footprint_min': min(footprints) if footprints else None,
            'footprint_max': max(footprints) if footprints else None,
        }
    live = retention[f'{side}_live_bytes_per_kept']
    if not live:
        raise TargetsError('no retention figure to store')
    return probes, {'live_bytes_per_kept': round(max(live), 1)}


def write_basis(path, table, probes, retention, record):
    """targets.json with the figures as its basis."""
    table = dict(table, basis=record)
    table['probes'] = [dict(p, basis=probes[p['name']]) for p in table['probes']]
    table['retention'] = dict(table['retention'], basis=retention)
    Path(path).write_text(json.dumps(table, indent=1, ensure_ascii=False) + '\n')


def pct(r):
    return f'{100 * (r[0] - 1):+.2f}% [{100 * (r[1] - 1):+.2f}, {100 * (r[2] - 1):+.2f}]' if r else '-'


def user_time(entry, side):
    """A side's user time per op, or '-' where there is none or where
    time(1)'s 10 ms step, spread over the probe's ops, is more than a
    tenth of it."""
    ns = entry.get(f'{side}_ns_per_op')
    step = 1e7 / entry['ops']
    if ns is None or abs(ns) < 10 * step:
        return f'user - ns/op (step {step:,.0f})'
    return f'user {ns:,.0f} ns/op'


def oracles(entry):
    """The oracles' ns per op, as targets.json records them."""
    if not entry:
        return '-'
    return ', '.join(f'{k} {v:,.0f}' if v is not None else f'{k} -' for k, v in entry.items() if k != 'measured')


def print_table(summary, geomean, geomean_verdict, retention, order):
    measured = 'branch' if 'branch' in order else 'base'
    for e in summary:
        v = e.get('verdicts', {})
        ins = e.get(f'{measured}_instructions_per_op')
        cyc = e.get(f'{measured}_cycles_per_op')
        line = f'{e["probe"]:24} {ins or 0:>11,.0f} instr/op'
        if 'base' in order and 'branch' in order:
            line += f' {pct(e.get("instructions_ratio"))} {v.get("instructions", "")}'
            dropped = e.get('cycles_dropped_rounds')
            line += f' | cycles {pct(e.get("cycles_ratio"))}'
            if dropped:
                line += f' ({len(dropped)} round{"s" if len(dropped) != 1 else ""} dropped, not positive)'
            line += f' (toy {e.get("toy")})'
            line += f' | {user_time(e, "branch")}, oracles {oracles(e.get("oracle"))}'
            line += f' | twin {pct(e.get("twin_instructions_ratio"))}'
        else:
            line += f', {cyc or 0:>11,.0f} cycles/op | {user_time(e, measured)}, oracles {oracles(e.get("oracle"))}'
        b = e.get(f'{measured}_bytes_per_op')
        fps = e.get(f'{measured}_footprints') or [0]
        line += (f' | bytes/op {b:,.2f} {v.get("bytes", "")}' if b is not None else ' | bytes/op -')
        line += (f''
                 f' | footprint {min(fps) / 2**20:.1f}-{max(fps) / 2**20:.1f} MiB '
                 f'({e["footprint_modes"]} modes) {v.get("footprint", "")}')
        print(line)
    unmeasured = [e['probe'] for e in summary if e.get('instructions_note')]
    for e in summary:
        if e.get('instructions_note'):
            print(f'FAILED {e["instructions_note"]}')
    if geomean:
        left_out = f' (without {", ".join(unmeasured)})' if unmeasured else ''
        print(f'geomean instructions per op: {pct(geomean)} {geomean_verdict}{left_out}')
    print(f'retention ({retention["probe"]}): {retention.get(f"{measured}_live_bytes_per_kept")} live bytes per kept '
          f'capture {retention.get("verdict", "")}')


def targets_mode(args, directory, env):
    """benchmarks.py targets: build or fetch each side, measure, judge,
    print; the report's fields and whether any gate failed."""
    table = load_targets()
    scratch = directory / 'scratch'
    scratch.mkdir(parents=True, exist_ok=True)
    cpu = cpu_model()
    basis = table.get('basis') or {}
    base_revision = args.base or (None if args.update_basis else basis.get('revision'))
    base_sha = None
    if args.update_basis and (args.rounds < table['rounds'] or cpu != table['machine']):
        raise TargetsError(f'a basis is taken over at least {table["rounds"]} rounds on {table["machine"]}; '
                           f'this run would be {args.rounds} on {cpu}')
    try:
        sides = {}
        if args.update_basis and base_revision:
            order = ('base',)
        else:
            sides['branch'] = gc_bench.build_side('branch', ROOT, env)
            order = gc_bench.SIDES_ABA if base_revision else ('branch',)
        if base_revision:
            sides['base'], base_sha = basis_side(base_revision, env, args.keep_base)
        sides = {label: gc_bench.stage_side(side, scratch) for label, side in sides.items()}
        binaries = {label: sha256(side['binary']) for label, side in sides.items()}
        rows, failed = measure(args, table, sides, order, scratch)
        # Asked while the staged binaries are there; each side has answered.
        programs = earlier_programs(table, sides, failed)
    finally:
        shutil.rmtree(scratch / 'roots', ignore_errors=True)
    for name, reason in failed.items():
        print(f'FAILED {name}: {reason}')
    if failed:
        return dict(kind='targets', failed=failed, earlier_programs=programs, runs=rows, measurements=[]), True
    summary, geomean, retention = summarize(rows, table, order)
    gates = ({'ratios': 'updating the basis', 'basis': 'updating the basis'} if args.update_basis
             else gates_for(table, base_sha, cpu, args.rounds))
    geomean_verdict, failures = judge(summary, geomean, retention, table, gates)
    print_table(summary, geomean, geomean_verdict, retention, order)
    report = dict(kind='targets', base=base_sha, basis=basis, cpu=cpu, sdk=sdk_name(), rounds=args.rounds,
                  seed=args.seed, binaries=binaries, gates=gates, earlier_programs=programs,
                  targets_sha256=sha256(TARGETS), geomean=geomean, geomean_verdict=geomean_verdict,
                  retention=retention, failed=failures, measurements=summary, runs=rows)
    if args.update_basis:
        side = order[-1]
        probes, kept = basis_figures(summary, retention, side, table['resolution']['bytes_per_op'])
        revision = base_sha or subprocess.run(['git', 'rev-parse', 'HEAD'], cwd=ROOT, capture_output=True,
                                              text=True, check=True).stdout.strip()
        record = {'revision': revision, 'date': dt.date.today().isoformat(),
                  'cpu': cpu, 'sdk': sdk_name(), 'rounds': args.rounds, 'binary_sha256': binaries[side]}
        write_basis(TARGETS, table, probes, kept, record)
        print(f'Wrote the basis at {revision[:12]} into {TARGETS.relative_to(ROOT)}')
        report['failed'] = {}
        return report, False
    return report, bool(failures)
