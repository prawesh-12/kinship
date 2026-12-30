# Video script: three minutes at most

The video shows the lab as it is. A command is cut only where the table says so. All numbers come from [docs/results.md](../docs/results.md).

| Time | Picture | Spoken, or shown as text |
|---|---|---|
| 0:00 | Title. Then `demo/progress.sh`: the agents' VMs, each counting its tasks | AI coding agents run in their own VMs. There are thousands of them, and all are copies of one. They all run the same git, the same zlib, and the same Python. |
| 0:15 | `kinship top`, the first lines | Kinship is a command-line tool. Its first command shows where all these VMs spend their time. Almost a fifth goes into one function: git's SHA-1. I can't stop the VMs to install a faster one, because the agents would lose their work. |
| 0:35 | The task text, then the AI model's version, scrolling. Cut | So I ask an AI model for a faster version. And I don't trust the answer. |
| 0:50 | `kinship propose`: the first version REFUSED, the second ACCEPTED | This version is faster, and it is right on every call the agents make. But it no longer detects SHA-1 attacks, and the function's own test catches that. The next version passes. Then it runs next to the original, on real calls, in a copy of a live VM. Every byte must be the same. |
| 1:20 | `kinship rollout`: one VM, then all. The task counts keep rising | Now it goes into the memory that all these VMs share. First one VM gets it, then all of them, while they work. Nothing restarts. |
| 1:45 | A sleeping VM wakes up. A new fork. `kinship spread` | A sleeping VM has it when it wakes up. A new VM starts with it. Another family, for RL training, gets it after its own checks. |
| 2:05 | `kinship withdraw`: 0.2 s. `kinship share 100` | One command takes it back everywhere, in a fifth of a second. |
| 2:20 | The chart `whole-jobs.svg` | I measured whole jobs, with and without the new code, in turns. Agents get 18% more work done on the same machines. RL rollouts get 9% more, and data preparation 3%. |
| 2:40 | The flowchart from `docs/how-it-works.md` | Virtax keeps a VM's memory in layers. Kinship adds one operation: insert a layer below a running VM, and remove it again. |
| 2:55 | The address of the repository | Kinship. One faster function, for every copy at once. |

## How to record

1. Run `demo/vm/start.sh`, create the three families as the [README](../README.md#build-and-run) describes, and run `demo/vm/pin.sh`.
2. In the VM, run `demo.sh` without `--auto`. It waits for Enter between its parts, which are in the same order as the table.
3. Use a terminal of 110 by 30 characters, dark text on a light background, 18 points.
