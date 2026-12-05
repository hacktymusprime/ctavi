# Uniform guest descriptor experiment

`CTAVI_UNIFORM_GUEST_LOADS` defaults to `1`, selecting uniform
descriptors for scalar guest-memory loads only when both address words and any scalar offset are
proven to come from integer constants or invariant user-buffer rows. It is
on by default; `0` disables it. Unproven addresses retain nonuniform descriptor selection;
vector loads, stores, fault reporting, alignment and address arithmetic keep
their existing behavior.

Adapted from VIctory-xmem commit
`1fc613876a7796dc09ed331f83e6eac376e494f9`, by Tommie Hansen. This is a
shader translation change, not a port of that fork's patched AMD/RADV memory
mapping. Neither that commit nor this port establishes a game FPS gain.

The maintainer reports eliminated stutter with this and
`CTAVI_INDIRECT_PARAMETERS` enabled together. The old logs are no longer
available, and individual gains are not isolated.

The proof accepts a bounded subset of integer arithmetic, casts, comparisons
and selections. Other buffers, dynamic user-buffer rows, unknown values,
phis and expression trees beyond its 32-node budget fall back conservatively.
Uniform here means invariant across the dispatch/draw, not merely one console
wave. The switch is included in the translation cache key.

## Validation

```text
cargo test --locked -p ctavi-shader --lib uniform_guest_addresses
cargo test --locked -p ctavi-gpu --lib shader_cache::tests
```

Also run the shader library suite with the switch unset and set to `1` in
separate processes. These checks do not replace validation on the target GPU.

## Game comparison

Use the same executable, save, route, resolution, worker count and graphics
settings for both runs. Keep frame generation off. Disable pipeline-level
profiling (`CTAVI_CARD_METER_PIPELINES=0`) for performance comparisons;
its per-binding timestamps and resolves add work. `CTAVI_CARD_TIMES=1` may
remain enabled in both runs for the coarser GPU breakdown.

Compare `--set CTAVI_UNIFORM_GUEST_LOADS=0` against
`--set CTAVI_UNIFORM_GUEST_LOADS=1`. Warm each variant's pipelines before
measuring; switching variants changes the cache key and a cold run is not a
valid comparison. Do not delete existing caches.

Check image correctness as well as frame-window medians, long-frame share,
GPU-active time and submit time. Revert to `0` for rendering regressions or
no repeatable improvement. No sustained-FPS claim is justified until these
runs are complete on the gaming PC.