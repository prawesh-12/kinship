# Why this matters for AI clusters

AI agents and RL training run in sandboxes, and in very large numbers. These reported figures show the size of the field. As far as I know, none of these systems runs on virtax:

| Who | Reported scale |
|---|---|
| Modal | [More than a million sandboxes](https://modal.com/resources/best-code-execution-sandboxes-ai-agents) at the same time, in a demonstration |
| DeepSeek | Support for [more than 380,000 sandboxes](https://arxiv.org/html/2612.11230v1) at the same time |
| Moonshot AI, for Kimi K3 | [More than 50 million sandboxes](https://arxiv.org/html/2612.11230v1) in total, built from over a million images |
| Mistral AI | Handles [spikes of over 30,000 sandboxes](https://cloud.google.com/blog/products/containers-kubernetes/accelerate-agentic-rl-with-gke-agent-sandbox) on one cluster |

Sandboxes run on CPUs, but they can also hold up the GPUs. The authors of SandWeaver, a sandbox service for training coding agents, say that ["insufficient CPU and memory capacity stalls expensive GPU-based model execution"](https://arxiv.org/abs/2612.11230). I also found the DeepSeek and Kimi figures in their paper.

Kinship uses what these sandboxes have in common. **You find, build, and test a faster function once, and every VM of the family gains from it.** Within a family, that work is the same for ten VMs and for ten thousand. Each server stores the new code once and not once per VM: 20 KB for two improvements.

## What the gains would mean for 1,000 servers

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
