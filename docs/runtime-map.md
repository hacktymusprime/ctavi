# Ctavi Runtime Map

This map describes the Windows/D3D12 path in this checkout. Optional paths depend
on switches, driver support, and memory budgets. It is not a promise that every
resource uses the same backing or that the whole frame runs serially.

## 1. From Game to Screen

```mermaid
flowchart TD
    Files["User-owned executable and assets"] --> Loader["ctavi-loader: prepare, map, bind imports"]
    Loader --> CPU["Game x86-64 code runs natively on CPU"]
    CPU --> HLE["ctavi-hle: console API implementations"]
    HLE --> OS["Windows APIs: files, threads, input and other services"]
    OS --> CPU
    HLE --> Graphics["ctavi-gpu: console D3D12.X objects and calls"]
    Graphics --> Record["Thin lists record command arguments"]
    Record --> Workers["Translation workers build host lists"]
    Workers --> Submit["Submission preparation: memory refresh, copies and ordering"]
    Submit --> Queue["Host D3D12 command queue"]
    Queue --> GPU["GPU executes graphics, compute and transfers"]
    GPU --> Upscale["Optional DLSS or FSR processing and frame generation"]
    Upscale --> Present["Swap chain, overlays and display"]
    GPU --> Fence["Completion fences"]
    Fence --> Retire["Complete readbacks and recycle finished resources"]
    Retire --> Submit
```

The CPU instruction stream is not emulated instruction by instruction. Ctavi
adapts the console environment around the native game code, including selected
instruction and executable patches where needed. The graphics and memory models
still need substantial translation.

Thin-list workers can translate while the game continues recording. Submission
order and fences preserve dependencies; parallel translation does not permit
arbitrary reordering of GPU work. The current rig uses eight translation workers.
Upscaling is itself GPU work; its box is a logical stage, not a separate CPU step
that waits for every rendering operation to finish.

Sources: [architecture](architecture.md),
[thin-list recording](../crates/ctavi-gpu/src/list/thin.rs),
[host submission and presentation](../crates/ctavi-gpu/src/host.rs).

## 2. Shaders and Pipelines

A shader is a program executed by the GPU. A pipeline state object (PSO) combines
shader programs with the state needed for a draw or dispatch. A command list is
the sequence of draws, dispatches, copies and barriers that uses those PSOs.

```mermaid
flowchart TD
    Request["Game creates or first uses a pipeline"] --> Key["Identify shader bytes, translation settings and pipeline state"]
    Key --> Cache{"Translated shader cache hit?"}
    Cache -->|yes| DXIL["Host DXIL shader"]
    Cache -->|no| Parse["Parse console container and decode RDNA2 instructions"]
    Parse --> IR["Build SSA and structure control flow"]
    IR --> Resources["Track resources and raise shader inputs/outputs"]
    Resources --> Emit["Lower to DXIL; validate when available"]
    Emit --> DXIL
    Emit --> Save["Persist translated shader in disk cache"]
    DXIL --> Pipeline["Pipeline workers: host shaders plus graphics/compute state"]
    Library["Host pipeline library on disk"] <--> Pipeline
    Pipeline --> PSO["D3D12 PSO: load cached state or ask driver to compile"]
    PSO --> Ready["Ready pipeline used by draw or dispatch"]
    Waiting["First use may wait within a configured budget"] -.-> Pipeline
```

There are two different caches: Ctavi's shader translation cache and the host
pipeline library used to avoid repeating driver work. Cold caches can cause
startup stalls or missing passes when a pipeline is not ready within its wait
policy. A warm-cache comparison is needed to measure steady-state rendering.

Shaders normally arrive from the game's pipeline-creation calls. Offline
translation only warms the same cache. Translation-affecting switches belong in
the cache key; changing one can require new translations. These disk caches are
not the same as a GPU resource's allocation or physical VRAM residency.

Sources: [shader stages](architecture.md#shaders),
[shader cache](../crates/ctavi-gpu/src/shader_cache.rs),
[pipeline workers](../crates/ctavi-gpu/src/pipeline/make.rs).

## 3. Memory and Synchronisation

The console presents a unified CPU/GPU memory model. A discrete PC GPU has local
VRAM separate from system RAM. Ctavi reproduces the console's addressing and
visibility rules using host resources, tracked writes, explicit transfers and,
where supported and enabled, direct placement.

```mermaid
flowchart TD
    CPU["Game CPU reads and writes title addresses"] <--> Title["Title memory in system RAM: allocations and section views"]
    Title --> Watch["Write watch, page guards and write journal"]
    Watch --> Check["At submission: check coverage, write epochs and pending GPU writes"]
    Check -->|copy already current| Skip["Skip copying; keep using existing contents"]
    Check -->|changed or not proven current| Refresh["Refresh required bytes into host-visible backing"]
    Title --> Refresh
    Refresh --> Shared["GPU-visible system-memory backing"]
    Shared -->|explicit upload when a card side exists| VRAM["Device-local buffers, textures and render targets"]
    Shared <-->|GPU access over PCIe| GPU["Host GPU"]
    VRAM <--> GPU
    Title -.->|optional eligible direct placement| Direct["D3D12 buffer over title memory; no mirror"]
    Direct <--> GPU
    GPU --> Written["Declared GPU-written ranges and completion fence"]
    Written --> Back["Where required: read back, compare and merge writes"]
    Back --> Title
    Skip -.-> Shared
    Skip -.-> VRAM
```

This is the common buffer model, not a claim that every buffer has both a shared
and a VRAM copy. Placement policy can select different backing. Textures have
their own layout conversion/staging path; copies, render targets and depth
resources also have different lifetimes and synchronisation requirements.

Important distinctions:

- **Title address versus host GPU address:** translated descriptors and memory
  accesses resolve title addresses to host resources and offsets. An arbitrary
  CPU pointer is not automatically a usable D3D12 GPU address.
- **Refresh versus transfer:** a refresh candidate often needs only a check.
  "Known to copy nothing" still costs bookkeeping, range checks and scheduling.
- **Covered versus clean:** a submission snapshot proves that write tracking
  covered a range. Per-copy epochs must still prove that its contents are current.
  Pending shader writes and partial-page copies require their own checks.
- **GPU writes versus CPU writes:** a GPU-written result cannot simply be copied
  over newer CPU data. Completion, ownership and merge logic preserve visibility.
- **Capacity versus traffic:** spare RAM/VRAM does not remove PCIe transfers,
  locks, page scanning, barriers or cache misses.
- **Heap class versus residency:** D3D12 reports the requested heap class; WDDM
  can change physical residency. A DEFAULT heap is not proof that every byte is
  resident in local VRAM at that moment.
- **Direct placement versus VRAM:** direct access can remove a mirror without
  moving title memory into VRAM. GPU access to system RAM still has bus costs.

Sources: [memory separation](memory-separation.md),
[copy bridges](copy-bridges.md), [shadow buffers](../crates/ctavi-gpu/src/shadow.rs),
[write tracking](../crates/ctavi-gpu/src/watch.rs).

## 4. Current Performance Work

The supplied refresh-sifting capture, sampled from 30 to 210 seconds after its
first recorded DLSS evaluation, gives these medians of logged measurement
windows. These are not a raw-frame percentile calculation.

| Measurement | Observed time |
| --- | ---: |
| Window frame-time median | 36.25 ms |
| GPU-active median | 32.01 ms |
| Submission preparation median | 26.90 ms |
| Refresh time within preparation | 7.90 ms |

These numbers overlap: refresh is part of preparation, CPU and GPU work can
overlap, and the telemetry has different measurement boundaries. Do not add
them to obtain a frame time. Native 50 FPS needs a sustained 20 ms frame budget;
60 FPS needs about 16.67 ms. Improving CPU preparation alone does not establish
that the GPU can meet either budget. Frame generation changes displayed frame
rate, not the game's native simulation/rendering throughput.

The capture reports roughly 10,300 refresh candidates per frame, about 9,100 of
them known to copy nothing. Add-time sifting examines about 15 and skips about
one per frame: most candidates are handled by other batching paths. Neither the
uniform-guest-load experiment nor add-time sifting has demonstrated a repeatable
FPS benefit on the supplied runs. Cache, scene and instrumentation differences
prevent treating the run-to-run changes as causal measurements.

The next local change is in `watch::nothing_new_with`: check the already-captured
submission coverage before taking the global owned-range read lock. Covered
ranges avoid that lock, but still run exactly the same page-epoch checks.
Unknown ranges still consult ownership; no snapshots are retained for longer,
and no copy or fence is skipped on new assumptions. Synthetic tests cover lock
independence, unknown/uncopied ranges, ownership fallback and mixed buffer states.
Actual FPS benefit remains unmeasured.