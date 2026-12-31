# The problem that Kinship solves

If a common program has one slow function, every VM that runs the program wastes time in it. A faster version often exists, or an AI model can build it. The hard part is to get it into thousands of VMs that are already working. This page explains that problem with real examples, and why I built the solution on virtax.

## What is a slow function?

A program consists of thousands of small functions. Most of them run rarely, and their speed does not matter. A few run millions of times, and the program spends most of its time there. If such a function wastes time, the whole program is slow. In this project, *slow function* means a function that uses a lot of CPU time and could do the same work in less.

Take `git clone`. Git names everything it stores by a checksum. The algorithm is called SHA-1. To compute the checksum, git calls one function for every 64 bytes of data. For 100 MB, that makes about 1.6 million calls to the same function.

"Slow" does not mean badly built. These two examples show why such functions stay slow for years.

### Example 1: git chose a slower function on purpose

In 2017, researchers published the first practical attack on SHA-1, called SHAttered. Git switched to a version of the function that detects such attacks. The [commit that added it](https://github.com/git/git/commit/8325e43b82dd0bd00c37abed45861bb8c155b022) names the price: "about 1.75x slower than block-sha1, and 2.7x slower than" the OpenSSL version that git used before. One day later, git [made it the default](https://github.com/git/git/commit/e6b07da2780f349c29809bd75d3eca6ad3c35d19), "to be careful against collision attacks".

The commit also says that normal work with git is hardly slower. Commands that check many objects are: checking a downloaded copy of the Linux repository took 4 min 19 s instead of 2 min 19 s.

That was the right decision, and the cost is still there today. In my tests, this one function took 18% of the CPU time of VMs that work like coding agents.

A version with the same protection can be faster, because newer CPUs have instructions for SHA-1. An AI model built one that is 1.2 to 1.7 times as fast on real calls, and it still detects the published attacks. With it and one faster zlib function, `git clone` with its checks got 42% more work done in the same CPU time.

### Example 2: zlib is everywhere, so it hardly changes

zlib compresses and unpacks data in Linux distributions, git, Java, and many other programs. AWS [describes the problem](https://aws.amazon.com/blogs/opensource/improving-zlib-cloudflare-and-comparing-performance-with-other-zlib-forks/): "Because zlib is widely adopted, the maintainer of the original version accepts only bug fixes with significant impact." Faster copies of zlib exist. AWS measured one that unpacks data about 52% faster on Arm and about 44% faster on x86. The Ubuntu VMs in my tests still use the original.

## One slow function, thousands of VMs

AI agents, RL training, and data jobs run in VMs, and thousands of these VMs are copies of one snapshot. Every copy contains the same slow function.

![One snapshot with Ubuntu, git, zlib, and Python is copied into 10,000 agent VMs. Each of them contains the same slow SHA-1 function](../assets/problem.png)

At that scale, small gains matter. Google reports that a better scheduling method, found by an AI, ["continuously recovers, on average, 0.7% of Google's worldwide compute resources"](https://deepmind.google/en/blog/alphaevolve-a-gemini-powered-coding-agent-for-designing-advanced-algorithms/). [The README](../README.md#why-this-matters-for-ai-clusters) shows how many sandboxes AI companies run, and what my measured gains would mean for 1,000 servers.

## Why not just update git?

There are two usual ways to bring a faster function into VMs:

- **A new image.** New VMs start with it. A VM that is already running does not change until you replace it.
- **An update inside each VM.** The next `git` command then uses the new file. With thousands of VMs, you must run the update in each of them and wake the sleeping ones first. Each VM then stores its own copy of files that all VMs shared before. Programs that are already running keep the old library until they restart.

Neither way tells you whether the new code gives the same results as the old code on your real calls.

![Three ways to bring a faster function into VMs. A new image means replacing every VM, and running work is lost. An update inside each VM must run in every VM, and each VM stores its own copy. Kinship tests the function on real calls, makes one change on the server, and work goes on](../assets/options.png)

Two real cases show what an update must avoid:

- **Agents work for a long time.** Anthropic says about one of its models: ["we've observed it maintaining focus for more than 30 hours on complex, multi-step tasks"](https://www.anthropic.com/news/claude-sonnet-4-5). If you replace the VM in the middle of such a task, the running programs and everything in memory are gone.
- **A wrong update is worse than a slow function.** In July 2024, one faulty CrowdStrike update [affected 8.5 million Windows devices](https://blogs.microsoft.com/blog/2024/07/20/helping-our-customers-through-the-crowdstrike-outage/). CrowdStrike then announced that ["updates are gradually deployed to larger portions of the sensor base, starting with a canary deployment"](https://www.crowdstrike.com/falcon-content-update-remediation-and-guidance-hub/).

An update for running VMs therefore needs three things. It must not stop the work, it must be tested before anyone gets it, and you must be able to take it back. Kinship is built around these three.

| Need | What Kinship does |
|---|---|
| Do not stop the work | Changes the memory of a running VM. The longest pauses that I measured were about 30 ms |
| Test before anyone gets it | Compares the old and the new code on real calls, in a copy of a VM. A rollout reaches all running VMs only after 1,000 equal calls |
| Take it back | Starts with a few VMs, keeps testing, and withdraws a version at the first difference |

## Why virtax?

The VMs are copies of one snapshot, so they can share one copy of the slow function in memory. Change that one place, and every VM has the faster function. This needs a platform that shares memory between VMs and that can change what they share while they run.

Virtax provides the first half. It keeps the memory of a VM as a stack of layers, and all VMs from one snapshot share the lower layers. Kinship adds the second half: it inserts new layers above the shared ones. One holds the new code, and one holds the jump to it. To withdraw a version, Kinship removes the jump.

![Each VM has a private layer on top. Below it are the two layers that Kinship inserts, the same for all VMs: the jump to the new code, which a withdrawal removes, and the faster function. At the bottom is the shared memory of the snapshot with the old, slow function](../assets/layers.png)

| Kinship needs | What virtax already has |
|---|---|
| Many VMs that share memory | [Machines started from one snapshot share its memory](https://github.com/boxd-sh/virtax#the-four-primitives) |
| A place to change that memory | Its own kernel module, which stacks the layers. I added two operations to it: insert a layer, and take it out |
| Something that reaches every VM | A worker on each server that knows the layers of each VM. I taught it to apply Kinship's records |
| Copies of a live VM for tests | Forks of a running VM, in a fraction of a second |

The idea is not tied to virtax. On another platform, you would have to build the layers, a way to change them under a running VM, and a service that knows the layers of every VM. I tried parts of this with plain KVM. On virtax, the layers and the service were already there, and the source code is public. I added the way to change the layers under a running VM. [What I changed in virtax](virtax-changes.md) explains how. My changes add about 2,300 lines, and two fifths of them are tests.

## What this does not solve

Kinship speeds up single compiled functions, such as those in git and zlib. It does not speed up Python code, GPU work, or a slow network. If all your VMs live for a few seconds and come from one image, a new image also works, and Kinship only saves you from rebuilding it. [Limits](limits.md) has the full list.

Next: [How Kinship works](how-it-works.md) explains each step, and [Results](results.md) shows the measurements.
