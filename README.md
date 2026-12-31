# Kinship

**Kinship makes slow code faster in every running copy of a VM at once, without a restart.** It is a command-line tool for servers that run [virtax](https://github.com/boxd-sh/virtax).

<p align="center">
  <a href="https://youtu.be/rcKgHHp79dA"><img src="assets/demo-video.jpg" alt="Watch the demo video on YouTube" width="800"></a>
</p>

---

## Table of Contents

- [What it does](#what-it-does)
  - [Results](#results)
  - [Who it is for](#who-it-is-for)
- [How to run it](#how-to-run-it)
- [What is new](#what-is-new)
  - [What I built during the hackathon](#what-i-built-during-the-hackathon)
  - [What is different from other tools](#what-is-different-from-other-tools)
  - [Where I used AI](#where-i-used-ai)
- [What I changed in virtax](#what-i-changed-in-virtax)
  - [The hard parts](#the-hard-parts)
- [Is it safe?](#is-it-safe)
- [Limits](#limits)
- [More documentation](#more-documentation)
- [Licences](#licences)

---

## What it does

AI platforms start thousands of VMs as copies of one VM. All copies run the same git and the same zlib. If one function in those files is slow, every VM pays for it.

![One snapshot with Ubuntu, git, zlib, and Python is copied into 10,000 agent VMs. Each of them contains the same slow SHA-1 function](assets/problem.png)

A new image helps only new VMs. If you replace a running VM, an agent that is hours into its task loses its work. If you update inside each VM, you must do it thousands of times.

Kinship makes one change on the server instead:

1. **Find.** `kinship top` shows which function uses the most CPU time across all copies.
2. **Improve.** `kinship propose` asks an AI model for a faster version of that function.
3. **Test.** Kinship runs the old and the new code on real calls, in a temporary copy of a VM. The results must be equal.
4. **Roll out.** `kinship rollout` gives the new code to a few VMs first, then to all of them, while they work.
5. **Take back.** `kinship withdraw` restores the original function in every VM.

### Results

VMs that imitate a coding agent got **17.9% more work done in the same CPU time**.

![How much more work agents, data preparation and RL rollouts get done](demo/results/whole-jobs.svg)

The dot is the typical gain. The line goes from the worst round to the best round, and for RL it is the 95% confidence interval.

I measured this on a laptop, with scripts that imitate each kind of work. About 94% of the agents' gain comes from the two tasks that clone a git repository, so an agent that rarely clones gains less. [Results](docs/results.md) has every number and how to repeat the measurements.

By calculation, 1,000 servers that do only such agent work, and are limited by their CPUs, would need about 150 fewer. [Why this matters for AI clusters](docs/ai-clusters.md) shows the calculation.

### Who it is for

Kinship helps if you run many VMs from the same snapshot, and most of all if they run for hours and you cannot replace them.

It does not help in these cases:

- The time goes to the GPU, the network, or the Python interpreter.
- Your VMs do not share a snapshot, or you do not use virtax.
- You did not prepare the snapshot. The pages of the library must be pinned in memory before you take it.

---

<a id="build-and-run"></a>

## How to run it

You need Linux on x86-64 with KVM and QEMU, 10 GB of free memory, and 60 GB of disk space. You also need `git`, `curl`, `rsync`, `python3`, and an SSH client. The setup takes about 40 minutes. Everything runs inside a VM, because Kinship needs a changed kernel module.

**1. On your computer**, clone both repositories and start the VM. The path must not contain spaces.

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

**2. In the VM**, install virtax, build the changed parts, and create the test VMs:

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

**3. Run the demo.** It has eight parts and waits for Enter between them. With `--auto`, it checks each part by itself and takes about 12 minutes.

```bash
kinship/demo/demo.sh
```

Two messages may look like errors:

- `install.sh` warns that the storage pool is larger than the disk. You can ignore the warning, because the pool uses only the space it needs.
- `./setup` may stop at the Python package `charset-normalizer` with a hash mismatch. Only virtax's own kernel tests need that package. Continue with `./setup --go-modules; . ~/.cargo/env`.

**To run the commands yourself**, read [How to use Kinship](docs/usage.md). It shows each step with real output, and lists all commands.

---

## What is new

This section is about the project. The next one is about [my changes to virtax](#what-i-changed-in-virtax).

### What I built during the hackathon

The hackathon started on 21 December 2026. My first commit in this repository is from 22 December, so I count everything before that day as old.

| Part | What existed before | What I built during the hackathon |
|---|---|---|
| **The `kinship` command** | Two small guest files, `atlas.c` and `flat.ld` | The whole command |
| **Functions, workloads, and demo** | Nothing | Five functions from git and zlib, three workloads, the demo, and all measurements |
| **Load tests** | Nothing | Tests that change VMs while they work, and a test with two servers |
| **Twin**, which replays one call to compare old and new code | A prototype in C | The twin in Rust, with speed measurements |
| **Rules for which VM gets what** (`plan/`) | A first version, with 13 tests | New code that is safe to remove, and a second way to redirect calls |
| **Kernel module** | `insert` and `take_out`, with seven tests | Moved to virtax v0.1.23, and used on running VMs for the first time |
| **Worker** | A draft that never ran, with five tests | The working version, with 14 tests and fast withdrawals |
| **VMM** | A draft that never ran on a VM | The working version, which can stop a VM at a function call |

### What is different from other tools

- [libpulp](https://github.com/SUSE/libpulp), [Linux live patching](https://docs.kernel.org/livepatch/livepatch.html), and [WFPATCH](https://www.usenix.org/system/files/osdi20-rommel.pdf) change one running program, or one kernel.
- [pMVX](https://xiaoguang.wang/files/agenticos26-pmvx.pdf) runs versions of a program side by side.
- [SuperCoder](https://arxiv.org/abs/2505.11480) has models generate faster assembly.

Kinship differs in two ways. One change reaches all copies of a VM through the memory they share, and every change is tested on copies of a live VM.

### Where I used AI

The idea is mine, and I used Claude as a tool to build it. AI is also part of the product: `kinship propose` asks a model for faster code. The model built each `versions/ai.c` from the original source and a description of the function, and some descriptions contain hints. I built `versions/good.c` and the wrong versions with Claude, to compare against and to test the checks.

---

## What I changed in virtax

Virtax keeps the memory of a VM as a stack of layers. VMs from the same snapshot share the lower layers. Virtax had no way to change that shared memory under a running VM, so I added one.

Kinship inserts two small layers above the shared ones. One holds the new code. The other holds a jump that sends calls to it.

![Each VM has a private layer on top. Below it are the two layers that Kinship inserts, the same for all VMs: the jump to the new code, which a withdrawal removes, and the faster function. At the bottom is the shared memory of the snapshot with the old, slow function](assets/layers.png)

I changed three parts of virtax:

| Part of virtax | What it already did | What I added |
|---|---|---|
| **Kernel module** | Stacks the memory of each VM in layers | Inserts a layer into the stack of a running VM, and takes it out again |
| **Worker**, one on each server | Creates, moves, and hibernates VMs | Gives the new layers to running VMs, to VMs that wake up, and to new VMs |
| **VMM**, one for each VM | Runs the VM | Shows where a VM spends its time, and stops a temporary copy of it at a function call |

My changes add about 2,300 lines to virtax v0.1.23, and two fifths of them are tests. They remove only 39 lines. The full test suite of the worker passes with them.

**[See every change in my fork](https://github.com/prawesh-12/virtax/compare/v0.1.23...kinship)**, or read [What I changed in virtax](docs/virtax-changes.md), which explains each part with diagrams.

### The hard parts

- **Change memory while a VM uses it.** The kernel module builds a new list of layers and switches to it with one write. It frees the old list only when no page fault uses it any more. In my longest test, a layer went in and out 162,281 times while threads read and wrote the same pages. No write was lost.
- **Remove code that may be running.** A program can be inside the new function when you withdraw it. Kinship removes only the jump and keeps the code. My first design still crashed a VM after 974 removals, and the load test found it.
- **Find functions that have no name.** Ubuntu removes the names of internal functions. Kinship finds where they start and end in the table that programs contain for unwinding the stack.
- **Test on real calls.** Each program has the library at a different address, and an agent starts a new `git` every second. In the temporary copy, the VMM sets its breakpoint in the memory page and not at an address, so it catches all of them.

[How Kinship works](docs/how-it-works.md) explains the whole path from a slow function to a faster one.

---

## Is it safe?

Kinship assumes that every new version is wrong until real calls show otherwise.

- **A static check comes first.** New code may not make system calls, call other functions, or keep data between calls.
- **Old and new code must do the same.** Kinship compares the result, the registers that a function must preserve, and every byte of memory that the program can see.
- **All running VMs get a version only after 1,000 equal calls.** This holds for `rollout`, `spread`, and `cycle`. `apply` and `share` are for changes by hand, and do not check it.
- **Testing goes on after the rollout.** `kinship watch` withdraws a version at the first difference. I rolled out a wrong version on purpose, and `watch` removed it in its first round.
- **Some functions have their own test.** Git's SHA-1 must also detect known attacks, which never appear in normal calls. One version lost this ability and passed every real call. Its own test refused it.

Real calls are evidence, not proof. My hardest wrong version fails on about 1 call in 200, and 1,000 calls would miss it about once in 150 times. [How Kinship is tested](docs/testing.md) lists all tests and the bugs that they found.

---

## Limits

- Kinship has not run in production. I tested it on one laptop, with up to 10 running copies of a VM, and with two servers that were VMs on that laptop.
- It supports x86-64 only, and VMs with up to 3 GiB of memory.
- It replaces functions that take and return integers and pointers, not floating-point numbers.
- New code must fit into the unused bytes at the end of the library's code. That is 1,920 bytes in Ubuntu's zlib and 2,943 bytes in its git.
- It works on one server. In a cluster, you must copy its records to the other servers after each change and each withdrawal. [More than one server](docs/limits.md#more-than-one-server) lists the steps.

[Limits](docs/limits.md) has the complete list.

---

## More documentation

| Page | What it answers |
|---|---|
| [The problem](docs/the-problem.md) | Why is one slow function hard to fix in thousands of VMs? |
| [How to use Kinship](docs/usage.md) | Which commands are there, and what do they print? |
| [How Kinship works](docs/how-it-works.md) | What happens at each step? |
| [What I changed in virtax](docs/virtax-changes.md) | What did I add to the kernel module, the worker, and the VMM? |
| [Results](docs/results.md) | What did I measure, and how can you repeat it? |
| [Testing](docs/testing.md) | How do I know that it works, and which bugs did I find? |
| [Limits](docs/limits.md) | What can it not do? |
| [AI clusters](docs/ai-clusters.md) | What would the gains mean at a larger scale? |

The code is in these folders:

| Folder | Contents |
|---|---|
| `tool/` | The `kinship` command |
| `plan/` | The rules for which VM gets which layer |
| `twin/` | Replays one call with the old and the new code, and compares them |
| `functions/` | For each function: its description, the original source, its own test, and correct and wrong versions |
| `demo/` | The demo, the workloads, the load test, the measurements, and the scripts for the VM |

## Licences

| Part | Licence |
|---|---|
| `plan/`, `twin/`, `functions/`, `tool/guest/`, `tool/tests/fuzz/`, and the documentation | [Apache-2.0](LICENSE-APACHE) |
| The rest of the tool and the demo. The tool links to virtax's core, so it has the same licence | [PolyForm Noncommercial 1.0.0, with virtax's exception for small companies](LICENSE.md) |
| Code from zlib | [zlib](functions/libz.so.1/LICENSE.txt) |
| Code from git's sha1dc | [MIT](functions/git/at_374dc0/reference/LICENSE.txt) |

My changes to virtax keep the licence of the part they are in, which is GPL-2.0-only for the kernel module. [REUSE.toml](REUSE.toml) lists the licence of each file.
