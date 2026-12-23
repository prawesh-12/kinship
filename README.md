# Kinship

Live, verified function optimization for families of forked [virtax](https://github.com/boxd-sh/virtax) microVMs.

Many virtual machines forked from one parent run the same library code from the same shared memory layers. Kinship finds hot functions across the whole family, validates faster C replacements against live calls in side-by-side KVM twin copies of a held scout machine, and inserts the new code into shared memory layers so every running, sleeping, and future relative gets it without a restart.

## How it works

1. **Host module (`virtax_host`)**: Adds `Control::insert(region, layer, above)` and `Control::take_out(region, layer)` so a shared memory layer can be inserted under or removed from a running machine's memory chain.
2. **Worker (`virtax-worker`)**: Watches `/var/lib/virtax/worker/kinship/*.json` records on every pass, inserts/removes layers using the pure rules in `kinship/plan`, protects them from merging/GC, and applies them before waking hibernated machines.
3. **VMM (`virtax-vmm`)**: Adds five RPCs (`Catch`, `Caught`, `LetOn`, `Sample`, `Mend`) to sample running vCPUs, hold a scout at a function entry, capture full processor state, and safely repair machines whose private page copy shadows a shared layer.
4. **Twin runner (`kinship/twin`)**: Runs each captured call in isolated KVM single-vCPU copies (`old` twice for determinism, then each candidate) using `MAP_PRIVATE` or `userfaultfd` demand paging, comparing observable registers and user-space memory via a 4-level / 5-level page-table walk.
5. **CLI tool (`kinship/tool`)**:
   - `kinship machines`, `kinship scouts`, `kinship where` — inspect held machines, manage egress-blocked scouts, map library file offsets via `atlas`.
   - `kinship apply`, `kinship status [--fix]`, `kinship share`, `kinship withdraw` — build layers, verify live guest bytes, manage rollouts and `Mend` repairs.
   - `kinship capture`, `kinship judge` — hold a scout at real calls and produce JSON verdicts (`sha256`, `accepted`, size distribution).
   - `kinship gate`, `kinship propose` — static compilation/relocation/ISA gate (`object` + `iced-x86`) and iterative proposer loop.
   - `kinship rollout`, `kinship watch`, `kinship cycle` — gradual 5→25→100% rollout, continuous post-rollout re-judging with automatic withdrawal, and closed observe→propose→rollout loop.
   - `kinship top`, `kinship survey` — family-wide VMM `Sample` profiler and ELF library coverage survey.

## What changed in virtax (`v0.1.18`)

| Patch | Files | Purpose |
|---|---|---|
| 1 | `worker/kernel/zig/{insert,control,abi}.zig`, `c/abi.h`, `src/{abi,control,failures,lib}.rs`, `tests/memory/insert.rs` | `insert` and `take_out` memory layers on running machines |
| 2 | `worker/bin/src/work/improve.rs`, `work.rs`, `memory.rs`, `tests/improve.rs` | Record-driven live delivery and wake-time layer injection |
| 3 | `worker/vmm/src/vm/catch.rs`, `vm/{vcpu,mod}.rs`, `orders.rs`, `proto/virtax/vmm/vmm.proto` | `Catch`, `Caught`, `LetOn`, `Sample`, and `Mend` RPCs |

## Layout

- `plan/` — pure Rust rules for doors, layer ordering, sharing, withdrawal, and JSON records (`12+1` tests passing)
- `twin/` — Rust KVM twin runner + 300-call QEMU lab verification (`5/5` unit tests passing, 100% match with C lab)
- `tool/` — `kinship` CLI binary and library (Phases 3–10)
- `functions/` — function cards, reference `old.c`, and candidate versions (`adler32_z`, `crc32_z`)
- `demo/` — VM helpers, family workload, `preflight.sh`, `family-check.sh`, `load.sh`, `measure.sh`, `plot.py`, `demo.sh`

## Quick start (lab VM)

```bash
# 1. Start the lab VM and install pinned virtax 0.1.18
kinship/demo/vm/start.sh
kinship/demo/family.sh 10
kinship/demo/preflight.sh

# 2. Build and swap in our worker, vmm, and host module
kinship/demo/vm/sync.sh
kinship/demo/vm/kin 'virtax/kinship/demo/vm/build.sh'
kinship/demo/vm/kin 'virtax/kinship/demo/vm/swap.sh ours'

# 3. Build kinship and run the demo
kinship/demo/vm/kin 'virtax/kinship/demo/vm/build.sh kinship'
kinship/demo/vm/kin 'virtax/kinship/demo/demo.sh'
```

## Verification status

- **Completed & verified**:
  - Phase 1: Lab VM (`7.0.0-56-generic`), pinned `virtax` `0.1.18`, 10 forks, `preflight.sh` all `ok`.
  - Phase 2: All 3 patches applied; `kinship-plan` 12+1 tests pass; `virtax-worker` (98M), `virtax-vmm` (16M), `virtax_host.ko` (3.9M) built; **5/5 worker `improve` tests pass**; snapshot `our-build` boots directly into **`abi=3`** (persisted in initramfs).
  - Phase 5: Rust `kinship-twin` 5/5 unit tests pass; **100% match** against C lab across 300 live calls on both `own` and `real` labs.
- **Implemented end-to-end (pending live VM run/compile check)**:
  - Phases 3, 4, 6, 7, 8, 9, 10, 11.

## Limits

- Live judging on real calls is strong evidence, not a mathematical proof for unseen inputs.
- Functions must fit in free executable-segment padding, have no mutable global/static state, and emit no syscalls/indirect calls.
- `returns: "float"` is not yet supported by the twin comparator.
- Multi-worker record distribution is currently a helper script (`demo/share-records.sh`).

## Prior work & credits

Starter patches (`1-host-module.patch`, `2-worker.patch`, `3-vmm-hold.patch`), `kinship-plan`, `atlas.c`, `flat.ld`, and the C twin lab (`twin.c`) were prepared prior to implementation with Claude; remaining Rust modules, CLI, and scripts were built on top of them.

Related work: `libpulp`, Linux livepatch, WFPATCH, pMVX, and SuperCoder.

## Licences

- Host module changes: `GPL-2.0-only` (interface files `GPL-2.0-only OR MIT`).
- `kinship/plan` and `kinship/twin`: Apache-2.0.
- Worker/VMM changes and `kinship/tool`: virtax core licence.
- `old.c` reference files: zlib licence.
