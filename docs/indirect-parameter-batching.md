# Per-record root constant batching

Status: default-on live prototype for a deliberately narrow constants-only
subset, with synthetic D3D12 tests. Unset or `1` enables
`CTAVI_INDIRECT_PARAMETERS`; `0` uses the existing path. The maintainer
reports eliminated stutter with this and `CTAVI_UNIFORM_GUEST_LOADS` enabled
together. The old logs are no longer available, and individual gains are not
isolated. The general resource-preparation split is not complete.

The resolved-binding investigation found a constants-only subset worth
testing. Candidate counts are not a proof that commands can safely be held
back: they compare values after preparation, when preparation has already
recorded commands. They also measure links between calls, not saved GPU time.

## Synthetic contract

The WARP tests in
[parameter_tests.rs](../crates/ctavi-gpu/src/indirect/parameter_tests.rs)
render a five-pixel integer target with ordinary draws, owned prepared root
arguments replayed through the production emitter, then one `ExecuteIndirect`
containing four records. Both draw and indexed-draw
variants use two changing root-constant parameters and a third unchanged
parameter. The tests check:

- Each record selects its own output pixel and value.
- A later draw overwrites the same pixel, checking raster output order.
- Constants included in the signature are zero after `ExecuteIndirect`.
- The root constant omitted from the signature remains intact.
- Explicitly restoring constants permits a correct following draw.
- The exact integer output matches the separate-draw reference.
- The production GPU packer copies draw arguments from GPU-only storage,
  preserves the same output and restores the last record's constants.
- Failed allocation and mismatched layouts do not append a record; the
  256-record capacity rejects a further append without changing the output.

```text
cargo test --locked -p ctavi-gpu indirect::merge::parameter_tests -- --nocapture
```

The tests print whether WARP actually ran. They return with an explicit
`SKIPPED` message when the adapter is unavailable, following the repository's
optional GPU harness convention. They use synthetic shaders only. They do
not verify mesh dispatches, gameplay, debug-layer cleanliness or performance.

The separate live test in
[live_parameter_tests.rs](../crates/ctavi-gpu/src/indirect/live_parameter_tests.rs)
registers a synthetic title pipeline and invokes `State::execute_indirect`
on the normal host device. With the switch enabled it requires an actual
parameter join. With it disabled the same pixel references pass without
parameter joins. It covers ordinary/indexed draws, an intervening title
call, failed preparation, close, submitted reset and unsubmitted reset.

```powershell
$env:CTAVI_INDIRECT_PARAMETERS = '1'
cargo test --locked -p ctavi-gpu live_parameter_draws_survive_flush_close_and_reset -- --nocapture
$env:CTAVI_INDIRECT_PARAMETERS = '0'
cargo test --locked -p ctavi-gpu live_parameter_draws_survive_flush_close_and_reset -- --nocapture
```

## Live subset

`State::prepare_parameter_constants` only reads owned title root constants
and shader metadata. It records no commands and does not update bound-state
caches. The first draw prepares normally. Subsequent draws skip normal
preparation only if all of these conditions hold:

- One ordinary or indexed record, without a count buffer or builder work.
- No mesh, compute, rectangle conversion, pixel mask, depth target,
  vertex-buffer inputs, mirror or ambient special pass.
- Shader metadata declares no resource accesses, stores, descriptor tables,
  indexed views or root descriptors; all user-data words are title constants.
- The same pipeline and nonconstant setter generation, title-call count,
  settled resource epoch, clamped source buffer and source stride.
- The same constant layout and room in the 256-record batch.

Every other call flushes held work before normal preparation. These checks
are substantially stricter than the resolved-binding telemetry: table-backed
game draws in those candidate counts are NOT supported by this prototype.
Indexed draws reuse the stable index binding, retaining the existing merge
path's assumption that skipped preparation need not refresh CPU-written
buffer contents between calls. This is not a new memory-coherency guarantee.

[parameters.rs](../crates/ctavi-gpu/src/indirect/parameters.rs) owns the
constant records. Allocation is lazy at the second record, so a singleton
uses the original indirect call. At flush it copies constants from list-owned
upload storage and already-clamped argument bytes from their GPU buffer into
pooled device-local storage. It restores the source's indirect state, executes
the packed records, returns pooled storage to COMMON and restores the final
root constants. The existing indirect wrapper also clears the root cache.
Resources and signatures remain retained through the list's fence lifetime.
Signatures are cached by retained root identity and full layout, with a
16-entry per-thread bound. A capacity or allocation failure flushes the old
batch and prepares the current draw normally.

`CTAVI_INDIRECT_PARAMETER_STATS=1` enables the frame line reporting
`batches`, `draws` and `saved-executions`; this telemetry is off by default.
These count recorded commands, not GPU time. Two copies per draw and batch
barriers add overhead; fewer executions can still be slower.

## Gameplay comparison

Use the same release build, route, warmed caches and graphics settings for
both runs. Keep `CTAVI_INDIRECT_MERGE=0`,
`CTAVI_INDIRECT_BINDING_STATS=0`, `CTAVI_INDIRECT_PARAMETER_STATS=0` and
`CTAVI_INDIRECT_RESOLVED_STATS=0` in
both; change only `CTAVI_INDIRECT_PARAMETERS` from `0` to `1` before launching
each process. Keep frame generation off. Check the enabled counter line
in a separate diagnostic run with `CTAVI_INDIRECT_PARAMETER_STATS=1`:
zero joined draws means this strict subset does not cover the route.
Compare frame times and CPU/GPU timings as well as visual correctness and
memory use. Revert the switch to `0` for regressions. No new shader-cache
invalidation is required by this runtime experiment.

## Implemented root-argument boundary

[prepared.rs](../crates/ctavi-gpu/src/root_args/prepared.rs) defines borrowed
root argument commands and an owned snapshot of resolved constants, root
descriptors and descriptor-table handles. Resolving or discarding a snapshot
does not issue commands or update the bound-state cache. Its constants are
copied; resource addresses and descriptor handles do not own the resources.
Only the existing command-list lifetime retention keeps those valid.

The production draw binder now sends root constants and views through one
emitter. Emission alone applies the graphics redundant-setter cache;
compute setters remain unconditional. The normal path constructs borrowed
arguments and adds no snapshot allocation. Resolved-binding diagnostics
reuse the owned snapshot instead of keeping a separate representation.
The compute defragmentation-counter root UAV now also passes through this
boundary, including diagnostic capture.

The snapshot represents final parameter values, not an ordered log of all
setters. Replacing a parameter with another kind removes its previous value.
It must only be replayed after a matching root signature and resources have
been established. It is not a prepared draw and does not authorize batching.

The fallback still emits arguments at their original positions within
preparation. This deliberately preserves ordering with copies, barriers and
special passes. Resource preparation, heap/pipeline state, vertex/index
bindings and draw emission have not been separated for the general case.
Only the strict no-work subset above bypasses preparation.

```text
cargo test --locked -p ctavi-gpu root_args
cargo test --locked -p ctavi-gpu indirect::merge
```

## Implemented resource boundaries

`HostList::before_resource_work` flushes held indirect work before advancing
the resource epoch. It is used for first-use and changed texture states,
alias activations, pending activation recording and twin texture settling.
An unchanged non-aliased texture state does not flush or advance the epoch.
The direct staging-upload path invokes it before pooled alias barriers and
upload predication. Texture zero fills also invoke it, including writes
whose destination is already in the copy state.

The D3D12 integration test checks first-use and changed-state flushing,
unchanged-state retention and that a later buffer copy observes both held
dispatches exactly once, even with a repeated boundary call:

```text
cargo test --locked -p ctavi-gpu held_indirect_executes_before_resource_copy -- --nocapture
```

This is partial coverage, not a complete preparation/recording split. The
test executes the state-transition paths but does not exercise every upload
or alias activation path. Submission-deferred CPU buffer work is unchanged;
it must not be confused with a GPU copy recorded in the current list.
Special passes and other command/state mutations still require an audit.
Transition currently flushes while holding the texture-state lock; held
recording uses raw D3D12 commands and must not re-enter that lock or allocate
through HostList. Packing storage is therefore allocated during append.

## Broader support

The existing merge path in
[draw.rs](../crates/ctavi-gpu/src/draw.rs) flushes held work **before**
preparing a call with changed bindings. This is necessary today:

- `State::bind` resolves resources and directly records root signatures,
  descriptor heaps, pipeline state, constants and root views.
- `State::prepare_for` may additionally record mirror work, buffer refreshes,
  vertex/index bindings and texture/depth state changes.
- `HostList::changed_something` describes changes relevant to resource
  freshness; it is not a transaction or a complete command-recording log.
- A post-preparation epoch check cannot undo commands already placed before
  a held draw, even when the final roots happen to compare equal.

Simply removing that flush, or using resolved diagnostic candidates as a
merge verdict, is therefore not a safe implementation.

Broader support needs a preparation/recording boundary that returns
an owned prepared draw without overwriting a pending batch's state. Any
resource copy, barrier, special pass, or incompatible state must flush the
pending batch before being recorded. This requires auditing every command
emitted by preparation, not just root setters. Alternatively, a narrowly
proven no-work preparation path may admit calls while all others fall back.

Requirements to preserve when widening the supported subset:

1. Keep PSO, root signature, heaps, descriptor tables, root descriptors,
   vertex/index bindings and other graphics state stable. Exclude mesh,
   compute, special passes and resource-writing shaders initially.
2. Capture resolved constants into owned records. Copy the already-clamped
   GPU draw arguments without assuming the CPU has current values. Flush
   before any intervening GPU work or command-list boundary.
3. Build signatures keyed by the root signature and full parameter layout,
   not only command kind/stride. Keep signatures, argument storage and all
   referenced resources alive through fence completion.
4. Account for `ExecuteIndirect` clearing its argument state: restore the
   expected values or invalidate all affected caches before subsequent work.
   The current root-argument skip cache must never treat cleared values as
   still bound.
5. Test incompatible state, failed preparation, reset/close, buffer capacity,
   ordering and fallback before an off-by-default gameplay experiment.

Only a validated prototype should be measured for CPU submission and GPU
time on the gaming PC. The WARP correctness result is not an FPS result.