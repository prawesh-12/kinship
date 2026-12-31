# Kinship

**Kinship is a command-line tool for servers that run [virtax](https://github.com/boxd-sh/virtax) microVMs. It speeds up a slow library function in every running copy of a VM at once, without a restart.**

<p align="center">
  <a href="https://youtu.be/rcKgHHp79dA"><img src="assets/demo-video.jpg" alt="Watch the demo video on YouTube" width="800"></a>
</p>

---

## Table of Contents

- [Overview](#overview)
  - [How to read this chart](#how-to-read-this-chart)
- [The problem](#the-problem)
  - [Why not just update git?](#why-not-just-update-git)
- [What I changed in virtax](#what-i-changed-in-virtax)
- [Use cases](#use-cases)
  - [When Kinship does not help](#when-kinship-does-not-help)
- [Why this matters for AI clusters](#why-this-matters-for-ai-clusters)
  - [What the gains would mean for 1,000 servers](#what-the-gains-would-mean-for-1000-servers)
- [Words that Kinship uses](#words-that-kinship-uses)
- [How you use it](#how-you-use-it)
  - [All commands](#all-commands)
- [How it works](#how-it-works)
  - [The workflow](#the-workflow)
  - [The architecture](#the-architecture)
- [Is it safe?](#is-it-safe)
- [Build and run](#build-and-run)
  - [Use the CLI in the VM](#use-the-cli-in-the-vm)
- [Limits](#limits)
- [Repository layout](#repository-layout)
- [How I built this](#how-i-built-this)
  - [The idea](#the-idea)
  - [What is new](#what-is-new)
  - [Where AI is part of the product](#where-ai-is-part-of-the-product)
- [Related work](#related-work)
- [Licences](#licences)

---

## Overview

AI platforms often start thousands of sandboxes as copies of one VM. They all run the same git, the same zlib, and the same Python. If one function in those files is slow, every sandbox pays for it. Kinship finds that function, gets a faster version of it from an AI model, tests the version on real calls, and puts it into all the running VMs through the memory they share. One command takes it back.

**In my tests, VMs that imitate a coding agent got 17.9% more work done in the same CPU time.** By calculation, a cluster of 1,000 servers that are fully busy with such work, and limited by their CPUs, would need about 150 fewer. About 94% of the saving comes from the two tasks that clone a git repository, so an agent that rarely clones gains less. [Why this matters for AI clusters](#why-this-matters-for-ai-clusters) shows the calculation and its assumptions.

![How much more work agents, data preparation and RL rollouts get done](demo/results/whole-jobs.svg)

### How to read this chart

Each row is one kind of work. The number on the right is the gain: +17.9% means that a VM finishes 17.9% more tasks in the same CPU time.

- **The dot** is the typical gain, the median of all rounds.
- **The line** goes from the worst round to the best round. A short line means a steady result. If a line crosses 0%, some rounds were slower than before.
- **The thick rows** are whole jobs. The thin rows under "AI agents" show the four tasks of that job. Most of its gain comes from the two tasks that clone a git repository.
- **The RL row** shows the mean of 1,440 short runs and its 95% confidence interval.

---

## The problem

A *slow function* is a small part of a program that runs millions of times and wastes CPU time on each call. In 2017, git switched to a SHA-1 function that detects attacks, although its developers measured it as [2.7 times slower](https://github.com/git/git/commit/8325e43b82dd0bd00c37abed45861bb8c155b022) than the one before. Most git commands hardly notice, but checking a downloaded copy of the Linux repository took 4 min 19 s instead of 2 min 19 s.

![One snapshot with Ubuntu, git, zlib, and Python is copied into 10,000 agent VMs. Each of them contains the same slow SHA-1 function](assets/problem.png)

### Why not just update git?

There are two usual ways, and both are hard with thousands of VMs:

- **A new image** reaches only new VMs. To replace a running VM, you must stop it, and an agent that is hours into its task loses its work.
- **An update inside each VM** must run in every VM, and sleeping VMs must wake up for it. Each VM then stores its own copy. Programs that are already running keep the old library.

Neither way tells you whether the new code gives the same results as the old code on your real calls. Kinship makes one change on the server, tests it on real calls first, and can take it back.

[The problem that Kinship solves](docs/the-problem.md) explains this step by step, with real examples and the reason why I built it on virtax.

---

## What I changed in virtax

Virtax already shares the memory of a snapshot between all VMs that start from it. It had no way to change that shared memory under a running VM. I added this way to three parts of virtax:

| Part of virtax | What it already did | What I added |
|---|---|---|
| **Kernel module** | Stacks the memory of each VM in layers | Two operations: insert a layer into the stack of a running VM, and take it out again |
| **Worker**, one on each server | Creates, moves, and hibernates the VMs of its server | Gives the new layers to running VMs, to VMs that wake up, and to new VMs, and takes them away again |
| **VMM**, one for each VM | Runs the VM | Shows where a VM spends its time, and stops a temporary copy of a VM at a function call, so that Kinship can test new code on that call |

These changes add about 2,300 lines to virtax v0.1.23, and two fifths of them are tests. They remove only 39 lines, and the test suite of virtax's worker passes with them. The code is in [my fork of virtax](https://github.com/prawesh-12/virtax), and [this page shows every change](https://github.com/prawesh-12/virtax/compare/v0.1.23...kinship). The `kinship` command itself is in this repository. [What I changed in virtax](docs/virtax-changes.md) explains each part in detail, with diagrams.

---

## Use cases

Kinship is for you if you run many VMs that were forked from the same snapshot. It helps most when they run for hours and you cannot replace them. For VMs that live for seconds, a new image also works, and Kinship only saves you from rebuilding it.

| You run | Your problem | What Kinship does | More work in the same CPU time |
|---|---|---|---|
| **AI agent sandboxes** | An agent works for hours. A restart loses its session. | Swaps the slow functions while the agent keeps working. | **17.9%** |
| **RL rollouts** | Each VM lives for a few seconds, and millions of them start. | Every new VM starts with the faster functions already in place. | **8.7%** |
| **Data preparation** | Many workers run the same compression code for hours or days. | Speeds up that code in the middle of the job. | **3.3%** (single rounds: -4.0% to +7.8%) |

These numbers are for whole jobs, measured on a laptop. The jobs are scripts that I built to imitate each workload, such as cloning a repository and running its tests. No AI model runs in them. [docs/results.md](docs/results.md) has every measurement and explains how to repeat it.

### When Kinship does not help

There are four such cases:

- **The time goes to the GPU, the network, or the Python interpreter.** Kinship replaces one compiled function at a time.
- **Your running VMs come from a snapshot that was not prepared.** The library's pages must be pinned before you take the snapshot. To install my virtax fork, you must also stop or hibernate all VMs once.
- **Your VMs do not share a snapshot.** Without a common snapshot, there is no shared memory to change.
- **You do not use virtax.** Kinship depends on how virtax stores VM memory.

---

## Why this matters for AI clusters

AI agents and RL training run in sandboxes, and in very large numbers. These reported figures show the size of the field. As far as I know, none of these systems runs on virtax:

| Who | Reported scale |
|---|---|
| Modal | [More than a million sandboxes](https://modal.com/resources/best-code-execution-sandboxes-ai-agents) at the same time, in a demonstration |
| DeepSeek | Support for [more than 380,000 sandboxes](https://arxiv.org/html/2612.11230v1) at the same time |
| Moonshot AI, for Kimi K3 | [More than 50 million sandboxes](https://arxiv.org/html/2612.11230v1) in total, built from over a million images |
| Mistral AI | Handles [spikes of over 30,000 sandboxes](https://cloud.google.com/blog/products/containers-kubernetes/accelerate-agentic-rl-with-gke-agent-sandbox) on one cluster |

Sandboxes run on CPUs, but they can also hold up the GPUs. The authors of SandWeaver, a sandbox service for training coding agents, say that ["insufficient CPU and memory capacity stalls expensive GPU-based model execution"](https://arxiv.org/abs/2612.11230). I also found the DeepSeek and Kimi figures in their paper.

Kinship uses what these sandboxes have in common. **You find, build, and test a faster function once, and every VM of the family gains from it.** Within a family, that work is the same for ten VMs and for ten thousand. Each server stores the new code once and not once per VM: 20 KB for two improvements.

### What the gains would mean for 1,000 servers

The table takes a cluster of 1,000 servers that are fully busy with such work:

| Work | Measured gain | CPU time saved for the same work | Servers freed, out of 1,000 |
|---|---|---|---|
| AI agent sandboxes | 17.9% | 15.2% | about 150 |
| RL rollouts | 8.7% | 8.0% | about 80 |
| Data preparation | 3.3% | 3.2% | about 30 |

The gains are measured on a laptop, with scripts that imitate each kind of work. **The last two columns are calculated, not measured.** VMs that do 17.9% more work in the same CPU time need 1 / 1.179 of the CPU time for the same work, and that is 15.2% less. The calculation assumes three things: the CPU is the limit, the servers do nothing else, and they gain as much as my laptop does.

The gain also depends on the work. In single rounds, the agents gained between 8.3% and 24.8%, which would be about 80 to 200 servers. Agents that rarely clone a repository gain less than that. The largest setups that I tested are 10 running VMs in one family, and a cluster of two servers.

The gain is easiest to reach when many VMs share few images. With many images, `kinship spread` can reuse a version wherever the library is the same build, and it checks the version again for each family.

Kinship needs VMs that share a snapshot, and this is where virtax matters. The SandWeaver paper says that large RL runs typically turn snapshots off, because resuming them costs time, CPU, and disk traffic. Such systems would have to use snapshots before Kinship could help them. Virtax is [built to run thousands of machines from one template](https://github.com/boxd-sh/virtax#what-is-virtax). Its machines share the snapshot's memory, and [taking a snapshot copies nothing](https://github.com/boxd-sh/virtax#the-four-primitives). In [virtax's own benchmark](https://docs.virtax.dev/internals/performance) on server hardware, a machine started from a snapshot answers after 0.09 s. With Kinship, it has the faster code from the start.

---

## Words that Kinship uses

The tool calls VMs *machines*. These words appear throughout its output and the documentation:

| Word | Meaning |
|---|---|
| **Family** | VMs that were forked from the same snapshot. Virtax calls the snapshot a *point*. |
| **Card** | A JSON file that describes one function: its file, its signature, and what it does. |
| **Improvement** | A faster version of one function, in use in a family. It has an ID, such as `at_374dc0-1`. |
| **Door** | The jump that sends callers of the old function to the new code. Withdrawing an improvement removes only the door. |
| **Scout** | A temporary fork of a VM, without network access. To look at real calls, Kinship stops the scout and not your VMs. Forking a scout from a running VM pauses that VM for about 30 ms. |
| **Twin** | A tiny VM that replays one captured call: twice with the old code and once with the new code. |

---

## How you use it

You run `kinship` as root on the virtax server. Kinship installs nothing in your running VMs, and you do not change your programs. The VM that you take the snapshot of needs one preparation: it must pin the library's pages in memory ([details](docs/limits.md#which-vms)). The server needs [my fork of virtax](https://github.com/prawesh-12/virtax), which adds the operations that Kinship uses.

**1. Find the slow function.** `kinship top` is a profiler for a whole family of VMs. These are its top three lines for the agent sandboxes:

```console
$ kinship top --seconds 90
   N  share  function                     library              improve?
   1  12.2%  at_374dc0                    /usr/lib/git-core/git can have a door (10428 bytes)
   2   6.9%  at_34f0                      libz.so.1.3.1        can have a door (5292 bytes)
   3   5.5%  at_374dc0                    /usr/bin/git         can have a door (10428 bytes)
```

`at_374dc0` is git's SHA-1 function. Ubuntu strips the names of internal functions, so Kinship identifies this one by its offset in the file. "Can have a door" means that Kinship can redirect its callers to new code.

**2. Describe the function once.** `kinship top --card 1` creates a draft card for line 1 of the table. You fill in the signature and what the function does, and save its original source next to the card as `old.c`. This repository has finished cards for five functions in git and zlib.

**3. Get a faster version.** `kinship propose` sends the source and the card to a command of your choice, such as an AI model. It checks each answer with a static check, then with the function's own test, and then on live calls. This example replays two recorded versions: a wrong one that I built on purpose, and one from an AI model (output shortened). The numbers count all tries so far.

```console
$ kinship propose functions/git/at_374dc0/card.json --with 'COMMAND'
try 29
  REFUSED: it was refused by the gate: the function's own test failed: wrong result for shattered-1.
try 30
  2432 bytes   at_374dc0 30                   accepted   200 of 200 calls equal   1.5 times as fast
  ACCEPTED
```

**4. Roll it out.** `kinship rollout` gives the version to 5%, then 25%, then 100% of the VMs. After each step, it checks their health and compares the old and the new code on new calls. Before a step reaches all running VMs, 1,000 live calls must have been equal. If a check fails, or if a VM that was chosen does not get the version, `rollout` withdraws it by itself. Only two of the five VMs are awake here, so the first step already reaches one of them (output shortened):

```console
$ kinship rollout functions/git/at_374dc0/card.json /var/lib/kinship/tries/at_374dc0/30
at_374dc0-1: at 75%, 1 of 2 running machines have it, after 0.0 s
at_374dc0 at_374dc0-1          accepted   300 of 300 calls equal   1.3 times as fast
at_374dc0-1: 500 calls judged so far. 1000 are needed before every machine gets it
at_374dc0 at_374dc0-1          accepted   500 of 500 calls equal   1.5 times as fast
at_374dc0-1: at 100%, 2 of 2 running machines have it, after 0.1 s
```

**5. Offer it to the rest.** Ubuntu has git at two paths, and an improvement belongs to one file. `kinship spread at_374dc0-1` offers it to the second copy, and to other families, after new checks.

**6. Take it back, or turn it on again.** `kinship withdraw at_374dc0-1` restores the original function of that file in every VM of the family. Each copy that `spread` improved has its own ID. `kinship share at_374dc0-1 100` turns the improvement on again.

`kinship cycle` runs this loop without you, for functions that already have a card.

### All commands

| Command | What it does |
|---|---|
| `top` | Shows which functions use the most CPU time across a family |
| `propose` | Asks a command, such as an AI model, for faster versions until one passes every check |
| `rollout` | Gives an accepted version to 5, 25, then 100% of the VMs, with checks at every step |
| `spread` | Offers an improvement to other copies of the file, and to other families with the same library |
| `watch` | Keeps judging active improvements, and withdraws one at the first difference. With `--withdraw-after N`, also after N rounds in a row that could not judge it |
| `cycle` | Runs the loop for functions that have a card: `top`, `propose`, `rollout`, and one more check. With `--spread`, it also offers the result to other families |
| `status` | Shows which VMs have which improvement, read from their memory |
| `share`, `withdraw` | Change by hand how many VMs have an improvement, or take it back |
| `apply`, `gate`, `judge`, `capture` | The single steps behind `propose` and `rollout`, by hand |
| `where`, `machines`, `scouts`, `survey` | Inspect functions, VMs, temporary forks, and libraries |

`kinship COMMAND --help` explains every option.

---

## How it works

Virtax keeps the memory of a VM as a stack of layers. VMs that were forked from the same snapshot share the lower layers. Kinship builds two small layers, one with the new code and one with the jump to it. Virtax inserts them into each VM's stack, right above the shared part. A running VM uses the new code from its next call on. A sleeping VM gets the layers when it wakes up, and a new VM starts with them.

![Each VM has a private layer on top. Below it are the two layers that Kinship inserts, the same for all VMs: the jump to the new code, which a withdrawal removes, and the faster function. At the bottom is the shared memory of the snapshot with the old, slow function](assets/layers.png)

### The workflow

These are the steps from a slow function to a faster one:

![The Kinship workflow: top finds the slow function. kinship propose gets a faster version and judges it on live calls. rollout gives it to 5, 25, and 100% of the VMs, and watch keeps judging. A failed check in rollout or watch leads to withdraw](assets/workflow.png)

### The architecture

The `kinship` command decides, and virtax makes the change:

![The architecture: the kinship command samples VMs and stops scouts through virtax-vmm, replays calls in a twin, and creates records. virtax-worker applies the records through the kernel module, which inserts new layers above the shared memory of the VMs](assets/architecture.png)

[docs/how-it-works.md](docs/how-it-works.md) explains each step in detail.

---

## Is it safe?

Kinship assumes that every new version is wrong until live calls show otherwise.

- **Every version passes a static check first.** It may not make system calls, call any function except the original, or keep data between calls.
- **Every version is compared with the original on live calls.** The result, the registers that a function must preserve, and every byte of memory that the program can see must be equal.
- **All running VMs get a version only after 1,000 equal calls.** `rollout`, `spread`, and `cycle` check this before each step, for the VMs of the family on this server. In a family with only one running VM, that is before the first step. `apply` and `share` are for changes by hand, and do not check it.
- **Judging continues after the rollout.** `kinship watch` withdraws an improvement at the first difference. I rolled out a wrong version on purpose, and `watch` removed it in its first round. If a round cannot judge an improvement, `watch` keeps it and warns you from the third such round in a row on. With `--withdraw-after`, it withdraws it instead.
- **Some functions have their own test.** git's SHA-1 must also detect collision attacks, which never appear in normal calls. A version that lost this ability passed every live call, and its own test refused it.

Live calls are evidence, not proof. My hardest wrong version fails on about 1 call in 200, and 1,000 calls would miss it about once in 150 times. [docs/testing.md](docs/testing.md) lists all tests, including the bugs they found.

---

## Build and run

You need Linux on x86-64 with KVM and QEMU, 10 GB of free memory, and 60 GB of disk space. The steps create a VM on your computer and run everything inside it, because Kinship needs a changed kernel module. Your computer also needs `git`, `curl`, `rsync`, `python3`, and an SSH client. The whole setup takes about 40 minutes.

**On your computer**, clone both repositories and start the VM. The path must not contain spaces.

```bash
git clone --branch kinship https://github.com/prawesh-12/virtax.git virtax
git clone https://github.com/prawesh-12/kinship.git virtax/kinship
cd virtax/kinship
demo/vm/start.sh        # creates a VM in ~/kinship/vm, 3 minutes
demo/vm/sync.sh         # copies the source code into the VM
demo/vm/pin.sh          # optional: keeps the VM on the fast cores of a laptop. Repeat after each start
demo/vm/kin             # opens a shell in the VM
```

To use another folder for the VM, set `LAB` for each of these commands. The VM's disk grows to about 25 GB.

**In the VM**, install virtax, build the changed parts, and create the VM families:

```bash
cd ~/virtax
kinship/demo/vm/install.sh                      # installs virtax 0.1.23
./setup; . ~/.cargo/env                         # installs Rust, Zig, Go, and clang, 8 minutes
kinship/demo/vm/build.sh                        # builds the changed worker, vmm, and kernel module, 5 minutes
kinship/demo/vm/build.sh kinship kinship-twin   # builds the kinship command
kinship/demo/vm/swap.sh built                   # installs the changed parts. "swap.sh release" restores the originals
kinship/demo/family.sh 5 agent                  # five VMs that work like coding agents, 2 minutes
kinship/demo/family.sh 3 data                   # three VMs that prepare training text
kinship/demo/family.sh 1 rl                     # the image for RL rollouts
```

**Run the demo.** It has eight parts and waits for Enter between them. With `--auto`, it checks each part by itself and takes about 12 minutes.

```bash
kinship/demo/demo.sh
```

Two messages may look like errors:

- `install.sh` warns that the storage pool is larger than the disk. You can ignore the warning, because the pool uses only the space it needs.
- `./setup` may stop at the Python package `charset-normalizer` with a hash mismatch. Only virtax's own kernel tests need that package. Continue with `./setup --go-modules; . ~/.cargo/env`.

### Use the CLI in the VM

The script `demo/vm/k` runs `kinship` as root with the right settings:

```bash
K=~/virtax/kinship/demo/vm/k
export KINSHIP_FAMILY=agent                     # or data, or rl
$K top
$K propose ~/virtax/kinship/functions/git/at_374dc0/card.json --with 'COMMAND'
$K rollout ~/virtax/kinship/functions/git/at_374dc0/card.json TRY    # TRY is the folder that propose prints
$K status
$K withdraw ID                                  # ID is the name that rollout prints
```

`COMMAND` can be any program that reads the task on stdin and prints C code. To use an AI model, run `demo/vm/brain.py` on your computer. It needs the Claude Code CLI. Then pass `--with 'curl -sf --data-binary @- http://10.0.2.2:8902/'`.

To keep judging in the background, start `watch` as a service:

```bash
sudo systemd-run --unit kinship-watch --collect --property=Restart=on-failure \
	--property=SuccessExitStatus=130 $K watch --every 10m
```

To also withdraw an improvement that cannot be judged any more, add `--withdraw-after 6`. With `--every 10m`, that is after about an hour without a usable result. A family that is idle or asleep for so long loses the improvement too, so choose a number that is longer than its breaks.

An improvement belongs to one copy of a file. After `spread`, `status` lists two for git, because Ubuntu has it at two paths. In a small family, the first rollout step uses the smallest percentage that reaches one VM. That is why the output can say 75% instead of 5%. If only one VM runs, that step already reaches the whole family, so the 1,000 calls come first.

---

## Limits

- Kinship has not run in production. I tested it on one laptop, with up to 10 running VMs in a family, and with a cluster of two servers that were VMs on that laptop.
- Kinship supports x86-64 only, and VMs with up to 3 GiB of memory.
- It can replace functions that take and return integers and pointers. Functions with floating-point arguments or results are not supported.
- New code must fit into the unused bytes at the end of the library's code. That is 1,920 bytes in Ubuntu's zlib and 2,943 bytes in its git.
- At least a quarter of an agent's CPU time goes to the Python interpreter, spread over many functions. Kinship does not speed that up.
- Kinship works on one server. Its checks and its automatic withdrawals do not reach the other servers of a cluster. You must copy the improvement records after each change, and right after each withdrawal. `demo/share-records.sh` copies and compares them. [More than one server](docs/limits.md#more-than-one-server) lists the steps.

[docs/limits.md](docs/limits.md) has the complete list.

---

## Repository layout

| Folder | Contents |
|---|---|
| `tool/` | The `kinship` command |
| `plan/` | The rules for which VM gets which layer, as pure functions |
| `twin/` | Replays one call with the old and the new code, and compares them |
| `functions/` | For each function: its card, the original source, its own test, and correct and wrong versions |
| `demo/` | The demo, the three workloads, the load test, the measurements, and the scripts for the VM |
| `assets/` | The diagrams |
| `docs/` | [The problem](docs/the-problem.md), [the changes to virtax](docs/virtax-changes.md), [how it works](docs/how-it-works.md), [results](docs/results.md), [testing](docs/testing.md), [limits](docs/limits.md) |

The changes to virtax itself are in [my fork](https://github.com/prawesh-12/virtax), on the branch `kinship`. That branch starts at v0.1.23, the release that I tested. [What I changed in virtax](docs/virtax-changes.md) explains them.

---

## How I built this

### The idea

Thousands of VMs that start from one snapshot share the same memory. So one faster function in that memory should speed up all of them, while they work. That is my idea. I explored it step by step, and used Claude as a tool to build it.

- **I looked for the right base.** I tried parts of the idea with plain KVM. Virtax made it practical, because it already keeps VM memory in shared layers.
- **I looked for a gain that matters.** I began with two checksum functions of zlib. They became three times as fast, but a real job hardly notices that. So I built three realistic workloads, and their profiles led me to git's SHA-1.
- **I tried to break it.** I built wrong versions on purpose to see whether Kinship catches them, and ran load tests until something failed. [Testing](docs/testing.md) lists the bugs that I found and fixed.

### What is new

I built some parts while I explored the idea, before 22 December 2026. Everything else is new since then:

| Part | Before 22 December 2026 | Built since then |
|---|---|---|
| Kernel module | `insert` and `take_out`, with seven tests | Moved to virtax v0.1.23, and used on running VMs for the first time |
| Worker | A draft with five tests, never run | The working version, with 14 tests. Withdrawals no longer wait for a slow disk or a full pool |
| VMM | A draft, never run on a VM | The working version. It stops a VM through a breakpoint in the memory page |
| Rules in `plan/` | The first version, with 13 tests | Doors that are safe to remove, doors at the calls to a function, and a new name for each door |
| Twin | A prototype in C (`twin/lab/`) | The twin in Rust, with speed measurements |
| Guest files | `tool/guest/atlas.c` and `flat.ld` | |
| Everything else | | The `kinship` command, all functions in `functions/`, the workloads, the demo, the load tests, the test with two servers, the measurements, and the documentation |

### Where AI is part of the product

`kinship propose` asks an AI model for faster code. The model built each `versions/ai.c` from the original source and the card, and some cards contain hints. I built `versions/good.c` and the wrong versions with Claude, to compare against and to test the judge.

---

## Related work

- [libpulp](https://github.com/SUSE/libpulp) and [Linux live patching](https://docs.kernel.org/livepatch/livepatch.html) change one running program, or one kernel.
- [WFPATCH](https://www.usenix.org/system/files/osdi20-rommel.pdf) changes a running program without stopping all its threads.
- [pMVX](https://xiaoguang.wang/files/agenticos26-pmvx.pdf) runs versions of a program side by side.
- [SuperCoder](https://arxiv.org/abs/2505.11480) has models generate faster assembly.

Kinship differs in two ways. One change reaches a whole family of VMs through the memory they share, and every change is tested on copies of a live VM.

---

## Licences

| Part | Licence |
|---|---|
| `plan/`, `twin/`, `functions/`, `tool/guest/`, `tool/tests/fuzz/`, and the documentation | [Apache-2.0](LICENSE-APACHE) |
| The rest of the tool and the demo. The tool links to virtax's core, so it has the same licence | [PolyForm Noncommercial 1.0.0, with virtax's exception for small companies](LICENSE.md) |
| Code from zlib | [zlib](functions/libz.so.1/LICENSE.txt) |
| Code from git's sha1dc | [MIT](functions/git/at_374dc0/reference/LICENSE.txt) |

My changes to virtax keep the licence of the part they are in, which is GPL-2.0-only for the kernel module. [REUSE.toml](REUSE.toml) lists the licence of each file.
