# Kinship

**AI agents run in thousands of machines that are copies of one. Kinship finds the function they all spend their time in, has a faster one written, tests it on live calls, and gives it to all of them at once, while they work. Nothing is restarted, and one command takes it back.**

![How much more work agents, data preparation and RL rollouts get done](demo/results/whole-jobs.svg)

## What for

Each session of a coding agent gets a machine of its own. [E2B](https://github.com/e2b-dev/runtime) runs one Firecracker microVM for each, and forks a live one into up to a hundred at a time. Those who train with reinforcement learning report far more: [one paper](https://arxiv.org/abs/2612.11230) quotes DeepSeek with over 380,000 sandboxes at once, and Kimi K3 with more than 50 million in all (the companies' own numbers). [FineWeb](https://arxiv.org/abs/2406.17557), a training set, was made from 96 crawls of the web.

All these machines run the same few libraries, and nobody can stop them to install a faster one. A long agent session would lose its work. So I built three such workloads, and looked at where the time goes:

| Family | What each machine does, again and again | Same tasks, before and after |
|---|---|---|
| **AI agents** | `pip install`, `git clone`, `checkout` and `fsck`, unpacking archives, running a test suite. No network, and each fork in its own order | 8.83 to 7.47 s: **17.9% more work** |
| **Data preparation** | web pages from `.warc.gz`, text out of the HTML, poor pages and duplicates dropped, `.jsonl.gz` written and read back | 3.88 to 3.75 s: **3.3% more work** |
| **RL rollouts** | a new machine for each: clone, put in a change, run the tests, give the reward | 2.03 to 1.87 s: **8.7% more work** |

`git clone` with its checks alone does 42% more. `pip install` gains nearly nothing (1.6%): its time goes to Python itself. These are whole tasks, processes and all, not a loop around one function. The old code against itself differs by 0.6% for the agents, 0.9% for the data and 1.4% for RL.

What was replaced:

| Function | Of | Who has the time | Faster, on live calls | Written by |
|---|---|---|---|---|
| `sha1_process` (`at_374dc0`) | git | 18% of the agents' time | 1.2 to 1.7 times | Claude, 2,432 bytes |
| `inflate_fast` (`at_34f0`) | zlib | 7% of the agents', 5% of the data family's | 1.2 to 1.8 times | Claude, 1,392 bytes |
| `longest_match` (`at_3340`) | zlib | 11% of the data family's | 1.1 to 1.2 times | Claude, 402 bytes |
| `crc32_z`, `adler32_z` | zlib | under 1% of either | 3.2 and 3.0 times | Claude, 784 and 928 bytes |

`longest_match` is at the edge of what the tool gives out, 1.1 times: once it judged the same code at 1.06 and refused it. The last line is a warning I took to heart. I began with the two checksums, in a loop that does little else, and there each machine unzips 4.5 GB/s in place of 1.9. In real work nobody would notice. That is why `kinship top` looks first at what really runs ([agents](demo/results/top-agent.json), [data](demo/results/top-data.json)).

## Two ways to gain

**A long session** (an agent at work for hours, a data job) gets the faster function in the middle of its work. No restart, no lost state. From the record to the last of 10 running machines it takes 0.09 s.

**A short rollout** is over before anything could reach it. But it is born from the family's point, and has every improvement from birth. And `kinship spread ID` takes a version to every other family with the same build of the library: it is judged there anew, on that family's own calls, and a family where it fails, or gains nothing, is left out and told why. In my lab git's faster SHA-1 and `inflate_fast` went from the agents to the RL family. `inflate_fast` went to the data family, too, which has no git and was left out there.

## What virtax makes possible

Virtax keeps a machine's memory as a stack of layers, and all forks of a point share the lower ones. A layer put in just above the shared parent is under every relative at once: those that run, those asleep, and those not made yet. No agent of Kinship runs in the machines, and no program in them has to cooperate.

Others let machines share the memory of a snapshot, too, and I tried parts of this with plain KVM. What helped here is that the layers are there already, in the host's own module, where one can go in *below* a running machine and come out again, and that a worker knows every machine's stack.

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
    subgraph virtax["virtax, with my changes"]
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

**Finding the function.** The vmm says where each processor is, 100 times a second. That place in memory leads to a file and a function. Ubuntu removes the names of internal functions, and all the hot ones here were internal. So Kinship takes their borders from the table that every program has for unwinding its stack, and calls them by their place: `at_374dc0` is git's SHA-1.

**The door.** There are two layers. The *code layer* has the last code page of the library, with the new function in the unused bytes behind the library's code. The *door layer* changes who runs it. The code goes in first. Only the door is ever taken out, since a thread may still be inside the new code. There are two kinds:

- *At the entry.* An exported function begins with `endbr64`, which does nothing there. It has four bytes, too few for a long jump. So it becomes a short one, to the filler right before the function, and the long jump is there. Where that filler is too short, Kinship uses one before another function, and puts a stepping stone in it for good: a jump back into the original's body. My first design had no stones. The load test crashed one machine after 974 removals, and that is how I learned it.
- *At the calls.* An internal function begins with real work. Here each `call` of it gets the new target: one number of four bytes, in one page.

**Holding a live machine and its twins.** A *scout* is a fork with no way out to the network. A breakpoint in the scout's own copy of the function's page stops it there, in whichever process calls first: agents start a new `git` every second, each at another address. Kinship takes the registers, and runs that one call three times in tiny KVM machines of its own: the original twice, then the new version. Their memory comes from the held scout page by page, when it is first used. Then it compares the result, the registers that must be kept, and every byte the program could see. The original against itself must never differ. If it does, or if a call cannot finish in a twin, the answer is "cannot be judged", which is not "accepted".

**What live calls cannot show.** git's SHA-1 also looks for collision attacks. No live call has one, so a version that lost this would pass on every call that is ever seen. So a function may bring its own check, which each version must pass first. git's has the four published collisions and random blocks. The one for `inflate_fast` decodes random data with random codes, in buffers that end at pages nobody may touch. It found two accesses past a buffer in the version written by hand.

**Gate.** Before anything runs, the code is compiled and looked at instruction by instruction: no calls out, no system calls, no indirect jumps, no data that changes, no reads of thread memory, no processor feature the family lacks, and it must fit.

**Which processor.** The record says what the code needs, such as AVX2. The tool gives it to no family whose machines are not shown that, and the worker to no machine on a server that lacks it. One that comes to such a server is made without its door.

**Delivery.** One JSON record says which layers belong above which parent, and which share of the machines gets them. The worker looks at its machines as soon as a record changes. A running machine is changed as it runs. A sleeping one gets the layers when its memory is made again. A new fork has them from birth. Which machines are in the first 5% follows from their id alone, so nothing has to be remembered. Before all machines get a version it was judged on 1,000 live calls at least. A withdrawal is a note in memory first, so that no door waits for a slow disk.

## What I changed in virtax

My changes are in [my fork of virtax](https://github.com/prawesh-12/virtax), on the branch `kinship`, which begins at v0.1.23: about 2,100 lines, two fifths of them tests. [All changes in one view](https://github.com/prawesh-12/virtax/compare/v0.1.23...kinship). Virtax's `main` has moved on since, and the branch stays on the release that I tested.

| Part | Files | What |
|---|---|---|
| Host module | `worker/kernel/zig/{insert,control,abi}.zig`, `c/abi.h`, `src/{abi,control,failures,lib}.rs` | `insert` and `take_out` |
| Worker | `worker/bin/src/work/improve.rs`, `work.rs`, `memory.rs` | Follows the records. Keeps their layers from being merged or given up |
| Vmm | `worker/vmm/src/vm/catch.rs`, `vcpu.rs`, `mod.rs`, `orders.rs`, `vmm.proto` | `Catch`, `Caught`, `LetOn`, `Sample`, `Mend` |

This repository is the rest. To build, it is cloned into the folder `kinship/` of the fork: [Build and run](#build-and-run) has the two commands.

| Folder | What |
|---|---|
| `plan/` | The rules, as plain functions: who gets what, and which layer goes where |
| `twin/` | Runs one call with old and new code, and compares |
| `tool/` | The command `kinship` |
| `functions/` | For each function: its card, the original's source, its own check, and versions, right and wrong |
| `demo/` | The lab, the three workloads in `demo/work/`, the demo, the load test, and the measurements |

## Numbers

Measured on 30 December 2026 in a VM with 6 processors, on a laptop (Intel i5-12450H). Machines inside a VM are slower than on a server.

**Whole jobs** ([work.json](demo/results/work.json)). The same tasks on the same machines, with the improvements given and taken by turns: with, without, without, with. Eight rounds, 2 machines at once, processor time. For RL, 60 short rounds.

| What | Before | After | More work, middle | Worst round | Best | Old against old |
|---|---|---|---|---|---|---|
| **Agents, whole job** | 8.83 s | 7.47 s | +17.9% | +8.3% | +24.8% | 0.6% |
| `git clone`, `checkout`, `fsck` | 2.79 s | 1.96 s | +42.4% | +22.3% | +51.3% | 0.5% |
| clone, and run the tests | 3.00 s | 2.56 s | +17.3% | +12.7% | +24.3% | 1.0% |
| unpack archives | 0.54 s | 0.49 s | +8.3% | -18.5% | +19.1% | 3.7% |
| `pip install` | 2.49 s | 2.46 s | +1.6% | -8.9% | +6.6% | 1.4% |
| **Data, whole job** (20 shards) | 3.88 s | 3.75 s | +3.3% | -4.0% | +7.8% | 0.9% |
| **One RL rollout** | 2.03 s | 1.87 s | +8.7% | | | 1.4% |

A single rollout varies by more than the gain. So there are 1,440 of them, the same six in every turn, and the result is a range: the mean gain is 8.7% and lies between 7.3 and 10.1% with 95% certainty. The old code against itself gives a range that includes zero.

`demo/measure_work.py` makes these numbers. I did not change the workloads after I saw them.

**The machinery**, with 10 forks of 512 MB that do nothing but pack, unpack and check data:

| What | Number |
|---|---|
| From the record to the last of 10 running machines | 0.09 s, at worst 0.15 s |
| Two improvements back again | 1.60 s, at worst 2.60 s |
| The other way: 10 new forks of a new point | 1.14 s, at worst 1.24 s, and the old ones' work is lost |
| Longest pause a program saw in 25 s | 26 ms with 87 changes, 5.2 ms without any |
| What `top` costs while it runs, at 100 samples a second | 3% of what five busy machines unzip. Two readings without it differ by 1.1% |
| Making a scout, stopping it once, and removing it | 0.48 s |
| How long a scout stands still for one judged call | 40 ms |

It costs 20 KB of memory for two functions together, not for each machine. That saves little: the gain is time, and that nothing restarts.

![What each running machine unzips over time, rising as the improvement arrives](demo/results/work-over-time.svg)

This picture is that same checksum loop. It shows the delivery, and not what a real job gains. The lines sometimes step down by a third. I think that is the laptop, whose processors are not all equally fast. The whole table is [demo/results/table.md](demo/results/table.md), from `demo/measure.py`.

![Seconds until 5 and 10 machines have the faster function](demo/results/delivery-against-restart.svg)

## How do I know it is right?

- **Old against old: 0 of 32,500 calls differed.** Each judged call runs the original twice.
- **Wrong versions are caught.** Three were made by hand. `wrong-late` and `wrong-tail` fell within 12 calls, every time. `wrong-final` is wrong in 149 of 30,000 calls, about 1 in 200. 300 calls missed it 17 times of 90. So all machines get a version only after 1,000 calls, which caught it in all 30 judgements. By the numbers they would miss it about once in 150 times. That is the reason to go on judging.
- **One was given out on purpose.** I forced `wrong-final` past the judge to every machine. `watch` found it in its first round and took it back by itself. A rollout of another wrong one stopped at its first machine.
- **Every way to come to an improvement was tried:** running, asleep, a new fork of the old point, a fork of an improved fork, after a restart of the worker, and the withdrawal in each case.
- **After a crash of the server** (mine ran out of memory once, by my own tests) two layers were nowhere any more: no machine had them at that moment. The tool now makes such layers again from their record, which has every byte.
- **Two servers:** in a cluster of two workers with one pool, a machine on the second got the improvement 0.1 s after the record was there, and lost it the same way. One that moved from server to server while it worked kept it. When I told the second server that its processor lacks AVX-512, and the code needs it, the worker took it out of every machine there. `demo/vm/two-servers.sh` builds that cluster.
- **Load tests.** 30 minutes on each family, with machines put to sleep and woken in between: the agents' improvements given and taken 3,360 times, the data family's 7,047 times, the checksums' 8,342 times. On the final build both real families were loaded at the same time for ten more minutes, 1,458 changes with 28 sleeps. No wrong result, no restart, and no door open for longer than 9 s after it was withdrawn.
- **What these tests found, and I fixed:** a door that was not safe to take out (one crash after 974 removals), a withdrawal that waited a minute when the storage pool was full, one that waited 37 s for a slow disk, and the worst: my own tool, which mends machines that have their own copy of a page, once took a machine for such a one, wrote into it, and so hid later improvements from it. The last one came with a nearly full disk: a door that was withdrawn and given again lay in the storage pool twice under one name, and a machine that had it could not fall asleep. Now a door has a new name each time it opens. And one in a demo run: virtax merged a machine's layers just while `spread` read them, and the family was left out. The tool now looks again. I provoked that race six times, and it got through each time.
- **The host module's own test** puts a layer in and takes it out 162,281 times under threads that read and write. None lost a write, or saw anything but the old byte or the new.
- **Own checks:** git's SHA-1 was right on over 11 million random blocks and four published collisions, `inflate_fast` on 566,000 calls that wrote 1.35 GB, errors in the data among them. A SHA-1 that no longer sees attacks would pass every live call. It fails here.
- **Outside of live calls,** a fuzzer ran Claude's two versions against zlib, with pages that cannot be read on both sides of the buffer: 2.3 and 4.5 million calls, all the same. It found nothing the judge had missed.

**What this does not prove.** A judge that looks at real calls says nothing about a call that never came. It is evidence, not a proof. That is why judging goes on after 100%, on fresh points of running machines, and why taking a version back takes seconds.

## Limits

- x86-64 only, and machines of at most 3 GiB.
- The function must begin with `endbr64`, or be called directly from within one page. It must do the same again when it is called again, and return an integer or nothing. No floating point.
- All improvements of a file share the unused bytes at the end of its code: 1,920 in Ubuntu's libz, 2,943 in git, and about 2,100 in the middle of the 1,484 libraries I looked at. What was given out once keeps its place. New code cannot go anywhere larger. It must be memory that every program with this library has already, that may be executed, and that a jump of 2 GB reaches: that is the library's own code, and nothing else. The body of the replaced function would be larger, but a thread may be asleep in the middle of it.
- Few functions fit. Of 8,573 exported functions in libz, libc, libcrypto, libzstd and liblzma, 7,364 can have a door, 2,023 could be judged, and 147 are also long enough to be worth it. Internal ones come on top: I have not counted them.
- A function without a name is known by its place, so its card is about one build of the file. Another build needs its own.
- The files' pages must be pinned in the parent (`mlock`), and Linux's compaction of pinned pages switched off. `demo/work/common.py` and `demo/work/begin.sh` do both.
- Nothing here is about the model itself: no GPU, no tokenizer. libcrypto, with its SHA-256, takes 0.1% of the agents' time and has fast code already.
- Half of an agent's time and a third of the data family's goes to Python itself, spread over hundreds of functions. I have not touched it.
- A machine that boots again from its disk leaves the family, and has the old function.
- A program that writes to the library's file in place would write the door to its disk. Package managers write a new file instead.
- Copies of a function that a compiler put into other functions stay as they are.
- A twin has one processor. Mistakes that need two processors at the same data are not seen.
- A withdrawal takes well under a second with a few machines. In my load tests the worst was 9 s, on a laptop whose disk was nearly full.
- When virtax's pool is full, every write of every machine waits, and so does a rollout that has begun. It happened to me with four families in a pool of 64 GB: each machine that sleeps keeps up to a few layers of its memory there. The demos now check for room first.
- Records are files on one server. In a cluster `demo/share-records.sh` copies them to the others, and must run after each change. A machine that moves to a server without the records keeps what it has, and no withdrawal reaches it there.

The tool only reads family machines. It changes them through records that the worker carries out, and through `Mend`, for a machine with its own copy of the page, which compares every old byte first. `demo/check-rule-10.sh` checks this in the source.

## Build and run

You need Linux on x86-64 with KVM and QEMU, 10 GB of free memory and 60 GB of disk. The host module is loaded in a VM only. On your own computer:

```bash
# My branch of virtax, and this repository inside of it. The path must have no spaces.
git clone --branch kinship https://github.com/prawesh-12/virtax.git virtax
git clone https://github.com/prawesh-12/kinship.git virtax/kinship
cd virtax/kinship
demo/vm/start.sh                                  # a VM in ~/kinship/vm. 3 minutes
demo/vm/sync.sh                                   # copies the source into the VM
demo/vm/pin.sh                                    # after each start: keeps the VM on the fast cores, where a laptop has slow ones too
```

For another folder set LAB, for each command here. The VM's disk grows to about 25 GB. Then in the VM (`demo/vm/kin` opens a shell there):

```bash
cd ~/virtax
kinship/demo/vm/install.sh                        # virtax 0.1.23, pinned. It warns of a pool larger than the disk: it takes only what is used
./setup; . ~/.cargo/env                           # virtax's own tools: Rust, Zig, Go, clang. 8 minutes
kinship/demo/vm/build.sh                          # the changed worker, vmm and module, about 5 minutes
kinship/demo/vm/build.sh kinship kinship-twin
kinship/demo/vm/swap.sh built                     # puts them in place. swap.sh release goes back
kinship/demo/family.sh 5 agent                    # one parent, five forks that work as coding agents do. 2 minutes
kinship/demo/family.sh 3 data                     # web pages to clean text
kinship/demo/family.sh 1 rl                       # the image that rollouts are made of
kinship/demo/demo.sh                              # the story in eight parts. --auto checks each part, in 12 minutes
```

If `./setup` ends with a Python package whose hash does not match (`charset-normalizer`, on 30 December 2026), and says that "someone may have tampered with them", it has not installed that package. Only virtax's own kernel tests need it. Go on with `./setup --go-modules; . ~/.cargo/env`.

The whole loop with no hand on it is `$K cycle --rounds 2 --spread --with 'COMMAND'`. On the agents' family it took 58 minutes with Claude: it found git's SHA-1 and then `inflate_fast`, refused one version that was right but hardly faster, gave out both functions, spread them to the other families, and judged all of it again. [What it said on the way](demo/results/cycle-agents.jsonl).

To have a model write the versions, run `demo/vm/brain.py` on your computer, with Claude Code installed, and `demo.sh --model` in the VM. Any command will do that reads a task and answers with C.

```bash
K=~/virtax/kinship/demo/vm/k
export KINSHIP_FAMILY=agent                       # or data, or rl
$K top                                            # where the family spends its time
$K propose CARD --with 'COMMAND'                  # new versions, until one is right and faster. CARD: functions/git/at_374dc0/card.json
$K rollout CARD TRY                               # to 5, 25 and 100% of the family, judged at each step. TRY: the folder that propose names
$K spread at_374dc0-1                             # to every other family
$K status                                         # what every machine has, read from its memory
$K withdraw at_374dc0-1                           # and back
$K share at_374dc0-1 100                          # and again
# Goes on judging what is given out, on fresh calls, and takes it back at the first that differs:
sudo systemd-run --unit kinship-watch --collect --property=Restart=on-failure --property=SuccessExitStatus=130 $K watch --every 10m
```

Each copy of a file has an improvement of its own, with its own number, and Ubuntu has git twice: `$K status` lists them. In a family of a few machines the first step is the smallest share that reaches one of them, so it may say 55 where a large family has 5.

The checks: `demo/family-check.sh` (every way to come to an improvement), `demo/load.sh 10` (ten minutes of giving and taking), `demo/measure_work.py OUT agent` (whole jobs), `demo/rollouts.py` (rollouts a minute).

The checksum family is `family.sh 10`, without a second word. Its demo is `demo-checksums.sh`, its numbers come from `demo/measure.py OUT`, and `kinship cycle` improves both of its functions in one run: [what it said on the way](demo/results/cycle.jsonl).

## What existed before

Written with Claude while planning, before 22 December 2026: the host module's two operations with their tests, the rules in `plan/`, first versions of the worker's and the vmm's changes, `tool/guest/atlas.c`, `flat.ld`, and the twin runner's prototype in C (`twin/lab/`). All else came after, also with Claude. `versions/ai.c` was written by Claude Opus 5.6 through `kinship propose`, from the task text alone. `versions/good.c` and the wrong ones were written by hand with Claude.

## Related work

- [libpulp](https://github.com/SUSE/libpulp) and [Linux live patching](https://docs.kernel.org/livepatch/livepatch.html) change one running program, or one kernel.
- [WFPATCH](https://www.usenix.org/system/files/osdi20-rommel.pdf) changes a running program without stopping all its threads.
- [pMVX](https://xiaoguang.wang/files/agenticos26-pmvx.pdf) runs versions of a program side by side.
- [SuperCoder](https://arxiv.org/abs/2505.11480) has models write faster assembly.

New here: one change reaches a whole family of machines through memory they share, and it is judged on copies of a live one.

## Licences

`plan/`, `twin/`, `functions/` and `tool/guest/` are under Apache-2.0. The tool links virtax's core, so it is under the core's licence. What comes from zlib keeps zlib's licence, and what comes from git's sha1dc the MIT licence: `old.c`, `check.c` and `reference/` beside each card. My changes to virtax keep the licence of the part they are in: GPL-2.0-only for the host module. [REUSE.toml](REUSE.toml) says it for each file.
