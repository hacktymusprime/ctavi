# Indirect binding diagnostics

`CTAVI_INDIRECT_BINDING_STATS=1` adds binding-category counters to the
existing indirect-merge telemetry. It is off by default, works in release
builds, and changes neither rendering nor merge eligibility. Keep
`CTAVI_INDIRECT_MERGE=0` during this measurement. No shader cache reset is
needed: the diagnostic does not change shader translation.

## Capture a run

Append these arguments to the usual Ctavi command on the gaming PC:

```text
--set CTAVI_INDIRECT_BINDING_STATS=1 --set CTAVI_INDIRECT_MERGE=0 --set CTAVI_CARD_METER_PIPELINES=0
```

Run outside Nsight, with frame generation off. Keep the usual resolution,
DLSS mode, worker count and other settings unchanged. After reaching gameplay
and warming the route, follow a repeatable route for about two minutes.
Retain the complete log outside the repository. Look for
`indirect binding changes per frame:` to confirm the counters are enabled.
Restart with `CTAVI_INDIRECT_BINDING_STATS=0` for ordinary performance runs.
Do not toggle this diagnostic through `CTAVI_AB` during a measurement.

## Interpret the counters

The denominator is calls rejected as `Rebound` or `Constants` by the existing
merge verdict, not all indirect calls. These calls passed the earlier checks:
no intervening recording title call, single records without count buffers,
neither kept alone, same command kind and host pipeline, and no new clamp
pass for the current record. Later checks may still reject them.

All values are per-frame averages over the reporting window, rounded to
integers. Category counts overlap: a call changing both a table and a view
contributes once to each, regardless of how many setters changed that category.

| Field | Meaning |
| --- | --- |
| `pipeline`, `heaps` | Title pipeline or descriptor-heap selection changed. The title pipeline can change and return to the same host pipeline before execution. |
| `graphics(table, view, constants)` | Graphics descriptor-table handles, root buffer addresses, or root constants changed. |
| `compute(table, view, constants)` | Corresponding compute-root changes. |
| `vertex`, `index` | Vertex or index buffer bindings changed, including clears. |
| `inactive-root-only` | Only compute roots changed before a graphics/mesh call, or only graphics roots changed before a compute call. Changes to pipeline, heaps or vertex/index bindings exclude this category. |
| `tail-compatible` | The previous binding settled, the list epoch is unchanged, and the current argument record follows at the same stride in the same scratch buffer. Binding changes are ignored only for this diagnostic count. |
| `inactive-root-only-and-tail-compatible` | Both of the previous two conditions hold. This identifies a candidate for investigation, not permission to merge. |

Identical repeated setter values do not advance the counters. Changing a
value and then restoring it does advance them. These are generations of
setter changes, not a comparison of the final state, actual descriptor
contents, shader resource usage, or CPU writes to referenced memory. Root
slots unused by the active pipeline are not distinguished. The categories
alone do not establish safe batching or explain shader/raster GPU cost.

The diagnostic adds local generation tracking and aggregate atomic counts.
Its runtime overhead has not been measured on the gaming PC. Do not interpret
this run as an FPS improvement or compare instrumented capture timings with
ordinary gameplay timings.

## Local validation

```text
cargo test --locked -p ctavi-gpu indirect::merge::tests
cargo test --locked -p ctavi-gpu indirect_binding_details_track_setters_and_reset
```

Run the setter test in separate processes with
`CTAVI_INDIRECT_BINDING_STATS=0` and `=1`. It requires no game or GPU.

## Resolved host arguments

`CTAVI_INDIRECT_RESOLVED_STATS=1` separately opts into comparing the final
root arguments produced by successful indirect-call preparation. It requires
`CTAVI_INDIRECT_MERGE=0`; it does nothing when merging is enabled. The earlier
setter diagnostic need not be enabled. Append to the usual launch:

```text
--set CTAVI_INDIRECT_RESOLVED_STATS=1 --set CTAVI_INDIRECT_BINDING_STATS=0 --set CTAVI_INDIRECT_MERGE=0 --set CTAVI_CARD_METER_PIPELINES=0
```

Use the same warmed two-minute gameplay procedure above. This still changes
no rendering or merge decisions. Root values and descriptor addresses stay
in process memory; only counts and existing pipeline names are logged.
The log prefix is `indirect resolved bindings per frame:`.

`scope=all` includes all observed pairs. Up to 128 pipeline names are tracked
per reporting window; the eight with the most compared pairs are printed.
Excess pipelines contribute to `scope=pipeline-cap-overflow` and `scope=all`.
Printed pipeline rows are therefore not an exhaustive sum of `all`.

Pairs must pass the existing early checks: consecutive recording-title-call
count, single records, not kept alone, same command kind and host pipeline,
and no new clamp pass. The snapshot must match the last indirect execution
on the same list. The diagnostic compares values after preparation, even
when normal root-argument caching suppresses a redundant setter.

| Field | Meaning |
| --- | --- |
| `pairs` | Successfully prepared pairs compared, including later blockers below. |
| `state` | Host root signature or actual descriptor heap objects differ. |
| `epoch` | Previous preparation did not settle, the list epoch changed between calls, or current preparation changes it. |
| `layout` | Root parameter sets, kinds or constant lengths differ. |
| `tables` | At least one actual host descriptor-table handle differs. |
| `constants` | Final root-constant values differ, including descriptor indices already lowered into constants. |
| `descriptors` | A final root CBV/SRV/UAV GPU address differs. |
| `candidates` | No state, epoch, layout or table blocker; constants and root descriptors may differ. This is a parameter-packing research candidate, not permission to batch. |
| `identical` | Candidate with identical final root values despite any setter history. |
| `adjacent` | Candidate whose existing argument record also follows at the previous stride in the same scratch buffer. Nonadjacent candidates would need repacking. |
| `run-starts` | Candidate links beginning a sequence of at least two calls. |
| `max-run` | Longest candidate sequence observed at a link in this window, in calls, not a per-frame average. A sequence may start in the previous window. |

Categories overlap. Other than `max-run`, values are per-frame window
averages, rounded to one decimal. A sequence breaks on any failed comparison
or early compatibility check. Counts do not inspect shader usage, descriptor
contents, memory writes, resource lifetimes or driver command-signature
support. They also do not prove every relevant GPU operation is represented
by the existing list epoch. These must be checked before implementing batching.

The diagnostic stores exact argument snapshots and aggregates under a mutex;
its overhead is unmeasured and it is not suitable for an FPS comparison.
Disable it for ordinary gameplay. A promising result should lead to a
synthetic D3D12 correctness test and an opt-in batching prototype, not a
relaxed guard in the existing merge path.

```text
cargo test --locked -p ctavi-gpu indirect::merge
```