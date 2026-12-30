# Kinship

**Kinship is a command-line tool for servers that run [virtax](https://github.com/boxd-sh/virtax) microVMs. It speeds up a slow library function in every running copy of a VM at once, without a restart.**

AI platforms often start thousands of sandboxes as copies of one VM. They all run the same git, the same zlib, and the same Python. If one function in those files is slow, every sandbox pays for it. Kinship finds that function, gets a faster version of it from an AI model, tests the version on real calls, and puts it into all the running VMs through the memory they share. One command takes it back.

**In my tests, AI agent sandboxes got 17.9% more work done on the same CPU time.** By calculation, a cluster of 1,000 servers that are busy with such work would need about 150 fewer. [Why this matters for AI clusters](#why-this-matters-for-ai-clusters) shows the calculation and its assumptions.

![How much more work agents, data preparation and RL rollouts get done](demo/results/whole-jobs.svg)

## Use cases

Kinship is for you if you run many VMs that were forked from the same snapshot, and you cannot stop them to install an update.

| You run | Your problem | What Kinship does | More work in the same CPU time |
|---|---|---|---|
| **AI agent sandboxes** | An agent works for hours. A restart loses its session. | Swaps the slow functions while the agent keeps working. | **17.9%** |
| **RL rollouts** | Each VM lives for a few seconds, and millions of them start. | Every new VM starts with the faster functions already in place. | **8.7%** |
| **Data preparation** | Many workers run the same compression code for hours or days. | Speeds up that code in the middle of the job. | **3.3%** |

These numbers are for whole jobs, measured on a laptop. The jobs are scripts that I wrote to imitate each workload, such as cloning a repository and running its tests. No AI model runs in them. [docs/results.md](docs/results.md) has every measurement and explains how to repeat it.

Kinship does not help in these cases:

- **The time goes to the GPU, the network, or the Python interpreter.** Kinship replaces one compiled function at a time.
- **Your VMs do not share a snapshot.** Without a common snapshot, there is no shared memory to change.
- **You do not use virtax.** Kinship depends on how virtax stores VM memory.

## Why this matters for AI clusters

AI agents and RL training run in sandboxes, and in very large numbers. The companies report these figures. They show the size of the field. As far as I know, none of these systems runs on virtax:

| Who | Reported scale |
|---|---|
| Modal | [More than a million sandboxes](https://modal.com/resources/best-code-execution-sandboxes-ai-agents) at the same time, in a demonstration |
| DeepSeek | Support for [more than 380,000 sandboxes](https://arxiv.org/html/2612.11230v1) at the same time |
| Moonshot AI, for Kimi K3 | [More than 50 million sandboxes](https://arxiv.org/html/2612.11230v1) in total, built from over a million images |
| Mistral AI | Handles [spikes of over 30,000 sandboxes](https://cloud.google.com/blog/products/containers-kubernetes/accelerate-agentic-rl-with-gke-agent-sandbox) on one cluster |

Sandboxes run on CPUs, but they can also hold up the GPUs. The authors of SandWeaver, a sandbox service for training coding agents, write that ["insufficient CPU and memory capacity stalls expensive GPU-based model execution"](https://arxiv.org/abs/2612.11230). I also found the DeepSeek and Kimi figures in their paper.

Kinship uses what these sandboxes have in common. **You find, write, and test a faster function once, and every VM of the family gains from it.** Within a family, that work is the same for ten VMs and for ten thousand. Each server stores the new code once and not once per VM: 20 KB for two improvements.

This is what the measured gains would mean for a cluster of 1,000 servers that are fully busy with such work:

| Work | Measured gain | CPU time saved for the same work | Servers freed, out of 1,000 |
|---|---|---|---|
| AI agent sandboxes | 17.9% | 15.2% | about 150 |
| RL rollouts | 8.7% | 8.0% | about 80 |
| Data preparation | 3.3% | 3.2% | about 30 |

The gains are measured on a laptop, with scripts that imitate each kind of work. **The last two columns are calculated, not measured.** They assume that the CPU is the limit and that servers gain as much as my laptop does. The largest setups that I tested are 10 running VMs in one family, and a cluster of two servers.

The gain is easiest to reach when many VMs share few images. With many images, `kinship spread` can reuse a version wherever the library is the same build, and it checks the version again for each family.

Kinship needs VMs that share a snapshot, and this is where virtax matters. The SandWeaver paper says that large RL runs typically turn snapshots off, because resuming them costs time, CPU, and disk traffic. Virtax is [built to run thousands of machines from one template](https://github.com/boxd-sh/virtax#what-is-virtax). Its machines share the snapshot's memory, and [taking a snapshot copies nothing](https://github.com/boxd-sh/virtax#the-four-primitives). In [virtax's own benchmark](https://docs.virtax.dev/internals/performance) on server hardware, a machine started from a snapshot answers after 0.09 s. With Kinship, it has the faster code from the start.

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

**2. Describe the function once.** `kinship top --card 1` writes a draft card for line 1 of the table. You fill in the signature and what the function does, and save its original source next to the card as `old.c`. This repository has finished cards for five functions in git and zlib.

**3. Get a faster version.** `kinship propose` sends the source and the card to a command of your choice, such as an AI model. It checks each answer with a static check, then with the function's own test, and then on live calls. This example replays two recorded versions: a wrong one that I wrote on purpose, and one from Claude (output shortened). The numbers count all tries so far.

```console
$ kinship propose functions/git/at_374dc0/card.json --with 'COMMAND'
try 29
  REFUSED: it was refused by the gate: the function's own test failed: wrong result for shattered-1.
try 30
  2432 bytes   at_374dc0 30                   accepted   200 of 200 calls equal   1.5 times as fast
  ACCEPTED
```

**4. Roll it out.** `kinship rollout` gives the version to 5%, then 25%, then 100% of the VMs. After each step, it checks their health and compares the old and the new code on new calls. If anything goes wrong, it withdraws the version by itself. Only two of the five VMs are awake here, so the first step already reaches one of them (output shortened):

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
| `watch` | Keeps judging active improvements, and withdraws one at the first difference |
| `cycle` | Runs the loop for functions that have a card: `top`, `propose`, `rollout`, and one more check. With `--spread`, it also offers the result to other families |
| `status` | Shows which VMs have which improvement, read from their memory |
| `share`, `withdraw` | Change how many VMs have an improvement, or take it back |
| `apply`, `gate`, `judge`, `capture` | The single steps behind `propose` and `rollout` |
| `where`, `machines`, `scouts`, `survey` | Inspect functions, VMs, temporary forks, and libraries |

`kinship COMMAND --help` explains every option.

## How it works

Virtax keeps the memory of a VM as a stack of layers. VMs that were forked from the same snapshot share the lower layers. Kinship builds one small layer with the new code, and virtax inserts it into each VM's stack, right above the shared part. A running VM uses the new code from its next call on. A sleeping VM gets the layer when it wakes up, and a new VM starts with it.

```mermaid
flowchart LR
    TOP["top<br/>find the slow function"] --> PROPOSE["propose<br/>get a faster version"]
    PROPOSE --> JUDGE["judge<br/>compare on live calls"]
    JUDGE --> ROLLOUT["rollout<br/>5, 25, 100% of the VMs"]
    ROLLOUT --> WATCH["watch<br/>keep judging"]
    WATCH -- "a call differs" --> WITHDRAW["withdraw"]
```

[docs/how-it-works.md](docs/how-it-works.md) explains each step in detail.

## Is it safe?

Kinship assumes that every new version is wrong until live calls show otherwise.

- **Every version passes a static check first.** It may not make system calls, call any function except the original, or keep data between calls.
- **Every version is compared with the original on live calls.** The result, the registers that a function must preserve, and every byte of memory that the program can see must be equal. All VMs get a version only after 1,000 equal calls.
- **Judging continues after the rollout.** `kinship watch` withdraws an improvement at the first difference. I rolled out a wrong version on purpose, and `watch` removed it in its first round.
- **Some functions have their own test.** git's SHA-1 must also detect collision attacks, which never appear in normal calls. A version that lost this ability passed every live call, and its own test refused it.

Live calls are evidence, not proof. My hardest wrong version fails on about 1 call in 200, and 1,000 calls would miss it about once in 150 times. [docs/testing.md](docs/testing.md) lists all tests, including the bugs they found.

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

`COMMAND` can be any program that reads the task on stdin and prints C code. To use Claude, run `demo/vm/brain.py` on your computer, with Claude Code installed. Then pass `--with 'curl -sf --data-binary @- http://10.0.2.2:8902/'`.

To keep judging in the background, start `watch` as a service:

```bash
sudo systemd-run --unit kinship-watch --collect --property=Restart=on-failure \
	--property=SuccessExitStatus=130 $K watch --every 10m
```

An improvement belongs to one copy of a file. After `spread`, `status` lists two for git, because Ubuntu has it at two paths. In a small family, the first rollout step uses the smallest percentage that reaches one VM. That is why the output can say 75% instead of 5%.

## Limits

- Kinship has not run in production. I tested it on one laptop, with up to 10 running VMs in a family, and with a cluster of two servers that were VMs on that laptop.
- Kinship supports x86-64 only, and VMs with up to 3 GiB of memory.
- It can replace functions that take and return integers and pointers. Functions with floating-point arguments or results are not supported.
- New code must fit into the unused bytes at the end of the library's code. That is 1,920 bytes in Ubuntu's zlib and 2,943 bytes in its git.
- At least a quarter of an agent's CPU time goes to the Python interpreter, spread over many functions. Kinship does not speed that up.
- In a cluster, you must copy the improvement records to the other servers after each change. `demo/share-records.sh` does this.

[docs/limits.md](docs/limits.md) has the complete list.

## Repository layout

| Folder | Contents |
|---|---|
| `tool/` | The `kinship` command |
| `plan/` | The rules for which VM gets which layer, as pure functions |
| `twin/` | Replays one call with the old and the new code, and compares them |
| `functions/` | For each function: its card, the original source, its own test, and correct and wrong versions |
| `demo/` | The demo, the three workloads, the load test, the measurements, and the scripts for the VM |
| `docs/` | [How it works](docs/how-it-works.md), [results](docs/results.md), [testing](docs/testing.md), [limits](docs/limits.md) |

Kinship also needs about 2,300 added lines in virtax itself, two fifths of them tests. They are on the branch `kinship` of [my fork](https://github.com/prawesh-12/virtax). That branch starts at v0.1.23, the release that I tested. [See all changes](https://github.com/prawesh-12/virtax/compare/v0.1.23...kinship).

## How this was made

I built Kinship with Claude. Before 22 December 2026, while planning, I wrote the two operations of the kernel module with their tests, the rules in `plan/`, first versions of the changes to the worker and the vmm, `tool/guest/atlas.c`, `flat.ld`, and a prototype of the twin in C (`twin/lab/`). Everything else came later.

Claude Opus 5.6 wrote each `versions/ai.c` through `kinship propose`. The task text contains the original source and the card, and some cards include hints on how to make the function faster. I have clarified the task text since then, and its rules are the same. I wrote `versions/good.c` and the wrong versions by hand, with Claude's help.

## Related work

- [libpulp](https://github.com/SUSE/libpulp) and [Linux live patching](https://docs.kernel.org/livepatch/livepatch.html) change one running program, or one kernel.
- [WFPATCH](https://www.usenix.org/system/files/osdi20-rommel.pdf) changes a running program without stopping all its threads.
- [pMVX](https://xiaoguang.wang/files/agenticos26-pmvx.pdf) runs versions of a program side by side.
- [SuperCoder](https://arxiv.org/abs/2505.11480) has models write faster assembly.

Kinship differs in two ways. One change reaches a whole family of VMs through the memory they share, and every change is tested on copies of a live VM.

## Licences

`plan/`, `twin/`, `functions/`, `tool/guest/`, and the documentation are under Apache-2.0. The tool links to virtax's core, so it has the same licence: PolyForm Noncommercial 1.0.0, with virtax's exception for small companies. Code from zlib keeps the zlib licence, and code from git's sha1dc keeps the MIT licence. My changes to virtax keep the licence of the part they are in, which is GPL-2.0-only for the kernel module. [REUSE.toml](REUSE.toml) lists the licence of each file.
