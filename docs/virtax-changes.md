# What I changed in virtax

Kinship is a command, but the command alone cannot change the memory of a running VM. Virtax has to do that. This page explains what I added to virtax, why each part is needed, and how it works inside.

You do not need to know virtax to read this page. [The problem that Kinship solves](the-problem.md) explains why the changes exist.

## The short version

Virtax keeps the memory of a VM as a stack of layers. All VMs that start from the same snapshot share the lower layers. Before my change, virtax could not put a new layer below a running VM, or take one out. Now it can do both while the VM works.

![One virtax server. The VMM, the worker, and the kernel module were there before. I added Sample, Catch, and Mend to the VMM, the handling of Kinship's records to the worker, and insert and take_out to the kernel module. The kinship command talks to the VMM and writes records for the worker](../assets/virtax-overview.png)

| Part of virtax | Its job | What I added | Added lines | Of these, tests |
|---|---|---|---|---|
| Kernel module | Stacks the memory layers of every VM | `insert` and `take_out` | 774 | 469 |
| Worker, one on each server | Creates, moves, and hibernates VMs | Applies Kinship's records to every VM | 822 | 426 |
| VMM, one for each VM | Runs the VM | `Sample`, `Catch`, `Caught`, `LetOn`, and `Mend` | 688 | two tests inside `catch.rs` |

In these three parts, I removed only 39 lines. The control plane, the network, the storage servers, and the API of virtax are unchanged. My test servers run the released versions of those parts next to my three changed ones. [See every change](https://github.com/prawesh-12/virtax/compare/v0.1.23...kinship) in my fork, which starts at virtax v0.1.23.

## 1. The kernel module: change the memory of a running VM

**What was missing.** The module could stack layers when it created the memory of a VM. For a running VM, it could freeze the top layer and put a new one above it, which is how virtax takes a snapshot. It could also merge several layers into one with the same content. It could not put new content *below* a running VM.

**What I added.** Two operations:

- `insert` puts a finished layer directly above a layer that you name.
- `take_out` removes it.

**How it works.** The module keeps the stack of a VM as a list of layers. My code never edits that list while the VM uses it. It builds a new list and switches to it in four steps:

![Four steps. The VM runs with a private layer above the shared memory. The module builds a new list that also contains the new layer, while the VM still uses the old list. It switches to the new list with one write in memory and waits until no page fault uses the old one. Then it unmaps only the pages that changed, so the next access finds the new page](../assets/virtax-insert.png)

1. The VM runs. When it first uses a page, the CPU reports a *page fault*. The module then searches the layers from the top down and maps the first page that it finds.
2. The module copies the list and adds the new layer at the right place.
3. It switches to the new list with one write in memory. A page fault may still be using the old list, so the module waits until all of them are done. Only then does it free the old list.
4. It unmaps the pages that the new layer contains, and no others. The next access to such a page causes a page fault, which finds the new version.

A processor therefore sees the old page or the new page, and never a mix of both.

**What happens to a VM's own data.** If a VM has written to a page, it has a private copy of that page in its top layer. That copy stays in use, because the search starts at the top. `insert` returns how many pages are hidden in this way. `kinship status` finds such VMs, and `kinship status --fix` repairs them with `Mend`, which [part 3](#3-the-vmm-look-inside-a-vm) explains.

**Limits that I set.**

| Limit | Reason |
|---|---|
| A layer can have at most 64 pages | The module holds its lock while it unmaps pages, and other VMs must not wait long |
| A stack can have at most 64 layers | This limit of virtax already existed. `insert` fails if the stack is full |
| The layer must be complete, and must not be in the stack already | Otherwise the VM could read missing or wrong data |

If `insert` or `take_out` fails, the VM keeps the stack that it had.

**Time.** In my lab, the worker needed 0.5 ms from the first to the second layer of an improvement, including its own bookkeeping (median of 61, longest 10 ms).

The code is in [`insert.zig`](https://github.com/prawesh-12/virtax/blob/kinship/worker/kernel/zig/insert.zig). Its core, the function `put`, has about 25 lines.

## 2. The worker: bring the change to every VM

**What was missing.** The kernel module changes one VM at a time. Something must know all VMs of a server, including those that are asleep and those that will start tomorrow. In virtax, that is the worker.

**What I added.** The worker reads a folder of small files, called *records*. Each record describes one improvement. This one is shortened:

```json
{
	"id": "at_374dc0-1",
	"parent": "mch_4c1dff851d9387af19d8.18f5feb05f2e3e29",
	"layers": ["kin-at_374dc0-1.code", "kin-at_374dc0-1.door"],
	"share": 25,
	"needs": ["sha_ni", "avx2"]
}
```

It says: put these two layers above that shared layer, for 25% of the VMs that have it, and only on servers whose CPU has these features.

![A record changes. The worker looks at the folder ten times a second. A running VM gets the layer at once while it works, a sleeping VM gets it when it wakes up, and a new VM starts with it. If a layer or a CPU feature is missing, the VM runs with the original function and never waits](../assets/virtax-worker.png)

**How it works.** The worker compares what each VM has with what the records say, and takes the steps in between:

- **A running VM** is changed while it runs. The worker calls `insert` and `take_out`.
- **A sleeping VM** has no memory on the server. When it wakes up, the worker creates its memory with the right layers from the start. The same happens for a new VM, and for a VM that arrives from another server.

The worker still checks all VMs every five seconds, as before. I added a check of the records folder every 0.1 s, so a change does not wait for the next round.

**A VM never waits for an improvement.** If a layer is not available yet, or if the CPU lacks a feature that the code needs, the worker treats the improvement as withdrawn. The VM starts with the original function, and the log says why.

**Protect the layers from virtax's own cleaning.** Virtax cleans up memory layers in several places, and each of them had to learn about improvements:

| What virtax does | What would go wrong | What I changed |
|---|---|---|
| Merges the layers of a VM when the stack gets deep | A merged layer has no name any more, so it could not be taken out | Layers of improvements are never merged |
| Deletes layers that no VM uses | The improvement would be gone before the next VM wakes up | Layers in a record are kept |
| Drops a layer from the storage pool when no VM has it | The worker would believe that the layer is still saved | The worker saves it again when it is needed |

**A withdrawal must be fast.** If a version turns out to be wrong, every second counts. My tests found five places where a withdrawal had to wait for something slow. The worker now removes the jump to the new code first, and does the slow work afterwards:

| The withdrawal waited for | Now |
|---|---|
| The disk that stores the record | The command notes the withdrawal in memory first, and the worker reads that note |
| The disk that stores the worker's own state | The worker keeps applying records while the disk writes |
| A layer that is being saved to a slow pool | The worker stops waiting when a record changes |
| A full pool, where a failed merge is tried again after a minute | The worker applies records before it waits |
| A VMM that does not answer | The worker applies records first, because they do not need the VMM |

The new code is in [`improve.rs`](https://github.com/prawesh-12/virtax/blob/kinship/worker/bin/src/work/improve.rs). The places where the worker calls it are in [`work.rs`](https://github.com/prawesh-12/virtax/blob/kinship/worker/bin/src/work.rs). The rules that decide which VM gets which layer are in this repository, in [`plan/`](../plan/src/plan.rs). The worker and the `kinship` command share that code, so they always reach the same decision.

## 3. The VMM: look inside a VM

**What was missing.** The VMM is the process that runs one VM. It could pause a VM and save its state. It could not say where the VM spends its time, and it could not stop at a certain function.

**What I added.** Five requests, in three groups:

| Request | What it does | Who uses it |
|---|---|---|
| `Sample` | Returns the current address of each processor, and the memory page behind it | `kinship top`, to find slow functions |
| `Catch`, `Caught`, `LetOn` | Stop the VM at the next call of a function, show the stopped processor, and let the VM go on | `kinship judge`, to compare old and new code on real calls |
| `Mend` | Changes bytes in the memory of a VM, but only if the old bytes are what the caller expects | `kinship status --fix`, for a VM with its own copy of a changed page |

**How stopping at a call works.** Kinship does this only in a *scout*, a temporary copy of a VM without network access.

![Four steps. A breakpoint replaces the first byte of the function in the scout. When any program in the scout calls the function, the VMM stops all processors. Kinship reads the registers and the memory and replays the call in tiny VMs. Then the scout resumes until the next call, and at the end the byte is put back](../assets/virtax-catch.png)

The breakpoint is in the memory page and not at an address. This matters, because each program has the library at a different address, and an agent starts a new `git` every second. A breakpoint in the page catches all of them.

Some details were harder than they look:

- **The first instruction.** When the scout goes on, the breakpoint is still in the place of the first instruction. In many library functions, that instruction does nothing, so the VMM skips it. For all others, the VMM puts the original byte back, runs one instruction, and sets the breakpoint again.
- **Breakpoints of the VM itself.** A debugger inside the VM may use breakpoints too. The VMM recognizes which ones are not its own and passes them on to the VM.
- **Finding the page of an address.** KVM has a request for this, but it fails for the memory of programs, because modern CPUs forbid the kernel to read it. The VMM therefore walks the page tables itself.

The code is in [`catch.rs`](https://github.com/prawesh-12/virtax/blob/kinship/worker/vmm/src/vm/catch.rs), and the requests are described in [`vmm.proto`](https://github.com/prawesh-12/virtax/blob/kinship/worker/vmm/proto/virtax/vmm/vmm.proto).

`Mend` is the only request that changes one of your own VMs. It pauses the VM's processors for a moment, compares every old byte, and writes either all changes or none.

## How the three parts work together

One improvement goes through virtax in these steps:

1. `kinship top` asks each VMM where its processors are (`Sample`) and finds the slow function.
2. `kinship judge` stops a scout at real calls (`Catch`) and compares the new code with the old code.
3. `kinship rollout` builds two layers, one with the new code and one with the jump to it. It creates a record.
4. The worker sees the record and calls `insert` for each running VM that is chosen.
5. The kernel module switches the stack. The next call of the function runs the new code.
6. For a withdrawal, the worker calls `take_out` for the layer with the jump. The next call runs the original function again.

## How I tested the changes

| Part | Tests |
|---|---|
| Kernel module | Seven tests in [`insert.rs`](https://github.com/prawesh-12/virtax/blob/kinship/worker/kernel/tests/memory/insert.rs). In the hardest one, threads read and write a page while a layer goes in and out. In my longest run, that happened 162,281 times. No write was lost, and no thread saw a mix of old and new bytes |
| Worker | 14 tests in [`improve.rs`](https://github.com/prawesh-12/virtax/blob/kinship/worker/bin/src/work/tests/improve.rs), for running, sleeping, and new VMs, missing layers, and missing CPU features. Four of them check that a withdrawal does not wait. The full test suite of the worker, 1,059 tests, also passed with my changes |
| VMM | Two small tests in `catch.rs`. Stopping a real VM at real calls is tested by the demo and the load tests, and not by a test of its own |

[How Kinship is tested](testing.md) describes the load tests, the test with two servers, and the bugs that they found.

## What to know before you use the fork

- The interface of the kernel module changed from version 2 to version 3, because it has two new operations. Install the module, the worker, and the VMM of the fork together. `demo/vm/swap.sh` does this, and it can restore the released files.
- You must stop or hibernate all VMs of a server once, to replace the kernel module.
- The worker of the fork needs the crate `kinship-plan` from this repository. Clone Kinship into the folder `kinship/` of the fork before you build it, as [Build and run](../README.md#build-and-run) describes.
- The records are files on each server. Virtax's control plane does not know them. In a cluster, copy them with `demo/share-records.sh` after each change. [More than one server](limits.md#more-than-one-server) lists the steps.
- Stopping at a function works on x86-64 only.
