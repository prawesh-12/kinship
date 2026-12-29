# Kinship

**All machines of a family get a faster function at once, while they run. Nothing is restarted, and one command takes it back.**

![What each running machine unzips over time, rising as the improvement arrives](demo/results/work-over-time.svg)

## What it does

Machines forked from one parent run the same code from the same shared memory. Kinship watches where such a family spends its time, and picks the hottest library function. It asks a model, or anyone, for a faster version in C. It does not trust the answer: each version runs beside the original, on real calls, in copies of a live machine. A version that behaves the same goes into the shared memory, first for one machine, then for all.

In our lab the family unzips data all day. `kinship cycle` found `adler32_z` in zlib, had Claude write a new one, and gave it to every machine. Then it looked again, found `crc32_z`, and did the same, in one run with no hand on it. Afterwards each machine unzipped 6.1 GB/s in place of 2.4. [What it said on the way](demo/results/cycle.jsonl).

## Why only virtax can do this

Virtax keeps a machine's memory as a stack of layers, and all forks of a point share the lower ones. A layer put in just above the shared parent is under every relative at once: those that run, those asleep, and those not made yet. No agent runs in the machines, and no program in them has to cooperate.

## How it works under the hood

```mermaid
flowchart TB
    subgraph tool["kinship, a command on the server"]
        TOP["top<br/>where the family spends its time"] --> PRO["propose<br/>asks for faster C"]
        PRO --> GATE["gate<br/>only plain code that fits"]
        GATE --> JUDGE["judge<br/>live calls, old against new"]
        JUDGE --> ROLL["rollout: 5, 25, 100%"]
        ROLL --> WATCH["watch<br/>goes on judging, withdraws"]
    end
    TWIN["twin<br/>small KVM machines that run one call"]
    REC[("records")]
    subgraph virtax["virtax, with our changes"]
        WORKER["virtax-worker"]
        VMM["virtax-vmm"]
        MOD["host module"]
    end
    FAM["the family: running, asleep, not made yet"]
    TOP -- "Sample" --> VMM
    JUDGE -- "Catch, LetOn" --> VMM
    JUDGE --> TWIN
    ROLL --> REC --> WORKER -- "insert, take_out" --> MOD --> FAM
    VMM --> FAM
```

**Putting a layer into a running machine.** The host module gets two new operations. `insert` puts a frozen layer into the stack below a running machine, right above a given one. `take_out` removes it. The module then drops the machine's mappings of just the pages that changed, so the next access finds the new page. The processor never sees half a page.

**The door.** We build two layers. The *code layer* has the library's last code page, with the new function in the unused bytes behind the library's code. The *door layer* has the page of the original function, whose first instruction (`endbr64`, which does nothing there) becomes a jump to the new code. The code goes in first. Only the door is ever taken out, since a thread may still be inside the new code.

That first instruction has four bytes, too few for a long jump. So it jumps to the filler right before the function, and the long jump is there. A thread that stands between the two when the door is taken out finds a no-operation, and runs on into the original function. Where that filler is too short, we use one before another function, and put a stepping stone in it for good: a jump back into the original's body. Our first design had no stones. The load test crashed one machine after 974 removals, and that is how we learned it.

**Delivery.** One JSON record says which layers belong above which parent, and which share of the machines gets them. The worker looks at its machines as soon as a record changes. A running machine is changed as it runs. A sleeping one gets the layers when its memory is made again. A new fork has them from birth. Which machines are in the first 5% follows from their id alone, so nothing has to be remembered.

**Holding a live machine and its twins.** A *scout* is a fork with no way out to the network. A hardware breakpoint stops it at the function's first instruction. We take its registers, and run that one call three times in tiny KVM machines of our own: the original twice, then the new version. Their memory comes from the held scout page by page, when it is first used. Then we compare the result, the registers that must be kept, and every byte the program could see. The original against itself must never differ. If it does, or if a call cannot finish in a twin, the answer is "cannot be judged", which is not "accepted".

**Gate.** Before anything runs, the code is compiled and looked at instruction by instruction: no calls out, no system calls, no indirect jumps, no data that changes, no reads of thread memory, no processor feature the family lacks, and it must fit.

**Observer.** The vmm says where each processor is, 100 times a second. That place in memory leads to a file and a function. No program or symbol is needed in the machines.

## What we changed in virtax

The branch has v0.1.23 merged, and these changes on top of it: about 1,900 lines, two fifths of them tests.

| Part | Files | What |
|---|---|---|
| Host module | `worker/kernel/zig/{insert,control,abi}.zig`, `c/abi.h`, `src/{abi,control,failures,lib}.rs` | `insert` and `take_out` |
| Worker | `worker/bin/src/work/improve.rs`, `work.rs`, `memory.rs` | Follows the records. Keeps their layers from being merged or given up |
| Vmm | `worker/vmm/src/vm/catch.rs`, `vcpu.rs`, `mod.rs`, `orders.rs`, `vmm.proto` | `Catch`, `Caught`, `LetOn`, `Sample`, `Mend` |

This repository is the rest, and lies in the folder `kinship/` of that branch.

| Folder | What |
|---|---|
| `plan/` | The rules, as plain functions: who gets what, and which layer goes where |
| `twin/` | Runs one call with old and new code, and compares |
| `tool/` | The command `kinship` |
| `functions/` | For each function: its card, the original's source, and versions, right and wrong |
| `demo/` | The lab, the demo, the load test, and the measurements |

## Numbers

Measured on 29 December 2026 in a VM with 6 processors, on a laptop (Intel i5-12450H), with 10 forks of 512 MB. Machines inside a VM are slower than on a server.

| What | Number |
|---|---|
| `adler32`, as Python calls it | 3.1 to 10.1 GB/s |
| `crc32` | 4.2 to 10.1 GB/s |
| Unzipping | 2.4 to 6.1 GB/s |
| From the record to the last of 10 running machines | 0.15 s, at worst 0.20 s |
| Both functions back again | 0.41 s, at worst 0.46 s |
| The other way: 10 new forks of a new point | 0.85 s, at worst 0.96 s, and the old ones' work is lost |
| Longest pause a program saw in 25 s | 16 ms with 177 changes, 1.9 ms without any |
| What `top` costs while it runs, at 100 samples a second | under 4%, about what two readings differ by anyway |
| Making a scout, stopping it once, and removing it | 0.37 s |
| How long a scout stands still for one judged call | 44 ms |

It costs 20 KB of memory for both functions together, not for each machine. That saves little: the gain is time, and that nothing restarts.

The lines in the picture sometimes step down by a third. We think that is the laptop, whose processors are not all equally fast.

The whole table is [demo/results/table.md](demo/results/table.md). `demo/measure.py` makes every number in it.

![Seconds until 5 and 10 machines have the faster function](demo/results/delivery-against-restart.svg)

## How do we know it is right?

- **Old against old: 0 of 17,660 calls differed.** Each judged call runs the original twice.
- **Wrong versions are caught.** Three were made by hand. Judged 10 times each on 300 calls, `wrong-late` and `wrong-tail` fell within 8 calls, every time. `wrong-final` is wrong in about 1 call of 100, and is the reason to go on judging: 9 of 10 judgements caught it, at about the 100th call, and **one did not**.
- **One was given out on purpose.** We forced `wrong-final` past the judge to every machine. `watch` found it in its first round and took it back by itself. A rollout of another wrong one stopped at its first machine.
- **Every way to come to an improvement was tried:** running, asleep, a new fork of the old point, a fork of an improved fork, after a restart of the worker, and the withdrawal in each case.
- **Load test:** 30 minutes, 5 machines at work, the two improvements given and taken 8,342 times, 59 machines put to sleep and woken in between. No wrong result, no restart. 11 changes took longer than a second, the longest 5.1 s. An earlier run is how we found that our first door was not safe to take out.
- **The host module's own test** puts a layer in and takes it out 162,281 times under threads that read and write. None lost a write, or saw anything but the old byte or the new.
- **Outside of live calls,** a fuzzer ran Claude's two versions against zlib, with pages that cannot be read on both sides of the buffer: 2.3 and 4.5 million calls, all the same. It found nothing the judge had missed.

**What this does not prove.** A judge that looks at real calls says nothing about a call that never came. It is evidence, not a proof. That is why judging goes on after 100%, on fresh points of running machines, and why taking a version back takes seconds.

## Limits

- x86-64 only, and machines of at most 3 GiB.
- The function must be exported by a shared library, begin with `endbr64`, be repeatable, and return an integer. No floating point.
- All improvements of a library share the unused bytes at the end of its code: 1,894 in Ubuntu's libz. What was given out once keeps its place.
- Few functions fit. Of 8,573 exported functions in libz, libc, libcrypto, libzstd and liblzma, 7,364 can have a door, 2,023 could be judged, and 147 are also long enough to be worth it. A program's own code has no exported functions at all.
- The library's pages must be pinned in the parent (`mlock`), and Linux's compaction of pinned pages switched off. `demo/parent.sh` does both.
- A machine that boots again from its disk leaves the family, and has the old function.
- A program that writes to the library's file in place would write the door to its disk. Package managers write a new file instead.
- Copies of a function that a compiler put into other functions stay as they are.
- A twin has one processor. Mistakes that need two processors at the same data are not seen.
- The new code may use what the family's processors have. A machine that moves to a server with an older processor must not take it along: nothing checks that yet.
- Where a disk is so slow that the worker's own writes stall, a withdrawal waits for them: 12 s at worst in our lab, 0.1 s as a rule.
- Records are files on one server. `demo/share-records.sh` copies them to a second one, which we have not tried.

The tool only reads family machines. It changes them through records that the worker carries out, and through `Mend`, for a machine with its own copy of the page, which compares every old byte first. `demo/check-rule-10.sh` checks this in the source.

## Build and run

You need Ubuntu 26.04 on x86-64 with KVM, 6 GB of free memory and 60 GB of disk. The host module is loaded in a VM only. On your own computer:

```bash
# Put this repository at virtax/kinship, on the branch with our changes. The path must have no spaces.
cd virtax/kinship
demo/vm/start.sh                                  # a VM, reached with demo/vm/kin
demo/vm/kin 'sudo apt-get update -q && sudo apt-get install -yq jq rsync build-essential binutils zstd xz-utils zlib1g-dev'
demo/vm/sync.sh                                   # copies the source into the VM
```

Then in the VM (`demo/vm/kin` opens a shell):

```bash
cd ~/virtax
kinship/demo/vm/install.sh                        # virtax 0.1.23, pinned
./setup && . ~/.cargo/env                         # virtax's own tools: Rust, Zig, Go, clang
kinship/demo/vm/build.sh                          # our worker, vmm and module, about 5 minutes
kinship/demo/vm/build.sh kinship kinship-twin
kinship/demo/vm/swap.sh ours                      # puts them in place. swap.sh release goes back
kinship/demo/family.sh 10                         # one parent, ten forks
kinship/demo/preflight.sh                         # does the machines' Linux have all we need
kinship/demo/demo.sh                              # the story in seven parts. --auto checks each part
```

If `./setup` stops at `virtme-ng` with a hash that does not match, go on with `./setup --go-modules`: only virtax's own kernel tests need that package.

To have a model write the versions, run `demo/vm/brain.py` on your computer, with Claude Code installed, and `demo.sh --model` in the VM. Any command will do that reads a task and answers with C.

```bash
K=~/virtax/kinship/demo/vm/k
$K top                                            # where the family spends its time
$K cycle --rounds 2 --room 928 --with 'COMMAND'   # the whole loop, twice
$K status                                         # what every machine has, read from its memory
$K withdraw adler32_z-1                           # and back
# Goes on judging what is given out, on fresh calls, and takes it back at the first that differs:
sudo systemd-run --unit kinship-watch --collect --property=Restart=on-failure --property=SuccessExitStatus=130 $K watch --every 10m
```

The checks: `demo/family-check.sh` (every way to come to an improvement), `demo/load.sh 10` (ten minutes of giving and taking), `demo/measure.py OUT` (all numbers).

## What existed before

Written with Claude while planning, before 22 December 2026: the host module's two operations with their tests, the rules in `plan/`, first versions of the worker's and the vmm's changes, `tool/guest/atlas.c`, `flat.ld`, and the twin runner's prototype in C (`twin/lab/`). All else came after, also with Claude. `versions/ai.c` was written by Claude Opus 5.6 through `kinship propose`, from the task text alone. `versions/good.c` and the wrong ones were written by hand with Claude.

## Related work

- [libpulp](https://github.com/SUSE/libpulp) and [Linux live patching](https://docs.kernel.org/livepatch/livepatch.html) change one running program, or one kernel.
- [WFPATCH](https://www.usenix.org/system/files/osdi20-rommel.pdf) changes a running program without stopping all its threads.
- [pMVX](https://xiaoguang.wang/files/agenticos26-pmvx.pdf) runs versions of a program side by side.
- [SuperCoder](https://arxiv.org/abs/2505.11480) has models write faster assembly.

New here: one change reaches a whole family of machines through memory they share, and it is judged on copies of a live one.

## Licences

`plan/`, `twin/`, `functions/` and `tool/guest/` are under Apache-2.0. The tool links virtax's core, so it is under the core's licence. `old.c` files have zlib's licence. Our changes to virtax keep the licence of the part they are in: GPL-2.0-only for the host module. [REUSE.toml](REUSE.toml) says it for each file.
