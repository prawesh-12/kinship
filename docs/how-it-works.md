# How Kinship works

This page explains what happens between "this function is slow" and "every VM uses a faster one". The [README](../README.md) defines the words family, card, improvement, door, scout, and twin.

```mermaid
flowchart TB
    subgraph tool["kinship, a command on the server"]
        TOP["top<br/>where does the family spend its time?"] --> PRO["propose<br/>ask for faster C code"]
        PRO --> GATE["gate<br/>is it plain code that fits?"]
        GATE --> JUDGE["judge<br/>old against new, on live calls"]
        JUDGE --> ROLL["rollout<br/>5, 25, 100%"]
        ROLL --> WATCH["watch<br/>keep judging, withdraw if needed"]
    end
    TWIN["twin<br/>tiny KVM VM that runs one call"]
    REC[("records")]
    subgraph virtax["virtax, with my changes"]
        WORKER["virtax-worker"]
        VMM["virtax-vmm"]
        MOD["host module"]
    end
    FAM["the family: running, asleep, or not created yet"]
    TOP -- "Sample" --> VMM
    JUDGE -- "Catch, LetOn" --> VMM
    JUDGE --> TWIN
    ROLL --> REC --> WORKER -- "insert, take_out" --> MOD --> FAM
    VMM --> FAM
```

## Why it builds on virtax

Virtax keeps the memory of a VM as a stack of layers. All forks of a snapshot share the lower layers. A layer that sits right above the shared part therefore fits every VM of the family.

Other platforms also let VMs share the memory of a snapshot, and I tried parts of this idea with plain KVM. Virtax made it practical for two reasons. The layers already exist in a kernel module on the host, so a layer can be inserted below a running VM and removed again. The virtax worker also knows the stack of every VM.

## Insert a layer into a running VM

I added two operations to virtax's kernel module:

- `insert` puts a finished layer into the stack of a running VM, directly above a given layer.
- `take_out` removes it.

After each operation, the module unmaps only the pages that changed. The next access to such a page finds the new version. The VM sees either the old page or the new page, and never a mix of both.

## Find the function

`kinship top` asks the vmm 100 times a second where each virtual processor is. The answer is a memory page, which leads to a file and then to a function.

Ubuntu removes the names of internal functions, and the hottest functions in my workloads were all internal. Kinship finds their borders in the table that programs contain for unwinding the stack. It then names the function by its offset. `at_374dc0` is git's SHA-1 function.

## Redirect the callers

Each improvement consists of two layers:

- The **code layer** contains the last code page of the library. The new function is in the unused bytes after the library's own code.
- The **door layer** contains the jump that sends callers to the new function.

The code layer goes in first. Only the door layer is ever removed, because a thread may still be executing the new code.

The door goes to one of two places:

- **At the entry of the function.** An exported function starts with the instruction `endbr64`, which does nothing in these programs. It has four bytes, which is too short for a long jump. The door is therefore a short jump to the padding before the function, and the long jump is in that padding. If the padding is too small, Kinship uses the padding of a neighbouring function. It leaves a permanent jump there, a *stepping stone*, that leads back into the original function. My first design had no stepping stones, and the load test crashed a VM after 974 removals.
- **At the calls to the function.** An internal function starts with real work, so its first instruction cannot be replaced. Kinship changes the target address in each `call` instruction instead.

## Compare old and new code on a real call

Kinship tests a version on calls that a real program makes:

1. It forks a scout from a VM of the family. The scout has no network access.
2. It sets a breakpoint in the scout's own copy of the function's page. The next process that calls the function stops there.
3. It copies the registers and replays that one call three times in twins: twice with the original and once with the new version. A twin loads memory pages from the scout when it first uses them.
4. It compares the results, the registers that a function must preserve, and every byte of memory that the program can see.

The two runs of the original must be equal. If they differ, or if a call cannot finish in a twin, the result is "cannot be judged". Kinship does not count that as a pass.

## Test what live calls do not show

git's SHA-1 function also looks for known collision attacks. No normal call contains one, so a version that lost this check would pass on every live call. A function can therefore have its own test, `check.c`, which every version must pass first:

- The test for git's SHA-1 uses random blocks and the four published collision files.
- The test for `inflate_fast` decodes random data with random codes. Its buffers end next to memory that cannot be accessed. This test found two accesses past the end of a buffer in a version that I wrote by hand.

## Refuse unsafe code before it runs

The gate compiles a version and checks every instruction. It refuses code that

- calls other functions, apart from the original one,
- makes system calls or indirect jumps,
- changes global data or reads thread-local memory,
- needs a CPU feature that the family does not have,
- or is too large for the free space.

The record of an improvement also lists the CPU features that the code needs, such as AVX2. A family whose VMs do not have such a feature never gets the code. The worker checks its own server too. If a VM moves to a server without the feature, the worker creates it without the door.

## Deliver the improvement

An improvement is described by a record, a small JSON file. The record says which layers belong above which shared layer, and what percentage of the VMs should have them. The worker applies a record as soon as it changes:

- A running VM is changed while it runs.
- A sleeping VM gets the layers when it wakes up.
- A new fork starts with them.

A hash of the VM's ID decides whether the VM belongs to the first 5%. The same VMs are therefore chosen every time, and nothing has to be stored.

A withdrawal is first noted in memory and then written to disk. Doors therefore close without waiting for a slow disk.

## Use one version in several families

`kinship spread ID` offers a version to every other family that has the same build of the library. The code is reused, but it is judged again on that family's own calls. A family is skipped, with the reason, if the version fails there or is not faster.

In my tests, the versions of git's SHA-1 and `inflate_fast` went from the agent family to the RL family. The data family got only `inflate_fast`, because it does not use git.

## What I changed in virtax

The changes are on the branch `kinship` of [my fork](https://github.com/prawesh-12/virtax). They have about 2,100 lines, and two fifths of them are tests.

| Part | Files | Change |
|---|---|---|
| Kernel module | `worker/kernel/zig/{insert,control,abi}.zig`, `c/abi.h`, `src/{abi,control,failures,lib}.rs` | Adds `insert` and `take_out` |
| Worker | `worker/bin/src/work/improve.rs`, `work.rs`, `memory.rs` | Applies the records, and protects their layers from being merged or deleted |
| Vmm | `worker/vmm/src/vm/catch.rs`, `vcpu.rs`, `mod.rs`, `orders.rs`, `vmm.proto` | Adds the requests `Catch`, `Caught`, `LetOn`, `Sample`, and `Mend` |

The `kinship` command only reads the VMs of a family. It changes them through records, which the worker applies. There is one exception: if a VM has its own copy of a changed page, the command repairs it with `Mend`, which compares every old byte before it writes. `demo/check-rule-10.sh` checks this rule in the source code.
