# Results

I measured everything on 30 December 2026 in a VM with 6 processors, on a laptop with an Intel i5-12450H. VMs inside a VM are slower than VMs on a server.

## Whole jobs

`demo/measure_work.py` measures whole tasks, including all processes that they start. The same VMs run the same tasks four times in each round: with the improvements, twice without them, and with them again. The table shows CPU time over eight rounds, with two VMs at a time. For RL, there are 60 short rounds.

I did not change the workloads after I saw the results. The summary of each task is in [work.json](../demo/results/work.json). The times of the single rounds of that run are not in the repository. Newer versions of `demo/measure_work.py` save them next to the summary, in `rounds-agent.jsonl`, `rounds-data.jsonl`, and `rounds-rl.jsonl`.

| Task | Before | After | More work, median | Worst round | Best round | Original against itself |
|---|---|---|---|---|---|---|
| **AI agent, whole job** | 8.83 s | 7.47 s | +17.9% | +8.3% | +24.8% | 0.6% |
| `git clone`, `checkout`, `fsck` | 2.79 s | 1.96 s | +42.4% | +22.3% | +51.3% | 0.5% |
| Clone and run the tests | 3.00 s | 2.56 s | +17.3% | +12.7% | +24.3% | 1.0% |
| Unpack archives | 0.54 s | 0.49 s | +8.3% | -18.5% | +19.1% | 3.7% |
| `pip install` | 2.49 s | 2.46 s | +1.6% | -8.9% | +6.6% | 1.4% |
| **Data preparation, whole job** (20 files) | 3.88 s | 3.75 s | +3.3% | -4.0% | +7.8% | 0.9% |
| **One RL rollout** | 2.03 s | 1.87 s | +8.7% | | | 1.4% |

- **AI agents** install packages, clone and check a repository, unpack archives, and run a test suite. Each VM does this in its own order, without a network. About 94% of the saved time comes from the two tasks that clone a repository, so an agent that rarely clones gains less. The clones use a repository inside the VM, so the VM also does the work of the sending side. `pip install` hardly gains, because its time goes to the Python interpreter.
- **Data preparation** reads web pages from `.warc.gz` files, extracts the text, drops poor pages and duplicates, and writes `.jsonl.gz` files.
- **An RL rollout** creates a new VM, clones a repository, applies a change, runs the tests, and returns a reward. A single rollout varies by more than the gain. I therefore ran 1,440 of them, and the table shows the mean gain. Its 95% confidence interval is 7.3% to 10.1%. The interval for the original against itself includes zero.

### How to read the chart

![How much more work agents, data preparation and RL rollouts get done](../demo/results/whole-jobs.svg)

Each row is one kind of work. The number on the right is the gain: +17.9% means that a VM finishes 17.9% more tasks in the same CPU time.

- **The dot** is the typical gain, the median of all rounds.
- **The line** goes from the worst round to the best round. A short line means a steady result. If a line crosses 0%, some rounds were slower than before.
- **The thick rows** are whole jobs. The thin rows under "AI agents" show the four tasks of that job. Most of its gain comes from the two tasks that clone a git repository.
- **The RL row** shows the mean of 1,440 short runs and its 95% confidence interval.

## The improved functions

| Function | File | Share of CPU time | Speedup on live calls | Size of the new code |
|---|---|---|---|---|
| `sha1_process` (`at_374dc0`) | git | 18% of the agents' time | 1.2 to 1.7 times | 2,432 bytes |
| `inflate_fast` (`at_34f0`) | zlib | 7% of the agents' time, 5% of the data family's | 1.2 to 1.8 times | 1,392 bytes |
| `longest_match` (`at_3340`) | zlib | 11% of the data family's time | 1.1 to 1.2 times | 402 bytes |
| `crc32_z` and `adler32_z` | zlib | less than 1% in both families | 3.2 and 3.0 times | 784 and 928 bytes |

An AI model built all five versions. The cards for `sha1_process` and `inflate_fast` told it which techniques to use, and I had already built a faster `sha1_process` before that.

`longest_match` is close to the lowest speedup that Kinship accepts, which is 1.1 times. In one run, Kinship measured 1.06 times for the same code and refused it.

The two checksum functions show why `kinship top` matters. I started with them, in a loop that does little else, and each VM decompressed 4.5 GB/s instead of 1.9 GB/s. In a real job, that speedup is not noticeable. The 40 hottest functions of each family are in [top-agent.json](../demo/results/top-agent.json) and [top-data.json](../demo/results/top-data.json).

## Speed of the rollout itself

These numbers come from 10 forks with 512 MB each, which only compress, decompress, and check data. The full table is in [table.md](../demo/results/table.md), and `demo/measure.py` creates it.

| Measurement | Median | Worst |
|---|---|---|
| From the record to the last of 10 running VMs | 0.09 s | 0.15 s |
| Withdraw two improvements from 10 VMs | 1.60 s | 2.60 s |
| For comparison: create 10 new forks of a new snapshot, which loses the work of the old VMs | 1.14 s | 1.24 s |

| Measurement | Value |
|---|---|
| Longest pause of a program within 25 s, with 87 changes | 26 ms |
| Longest pause of a program within 25 s, without changes | 5.2 ms |
| Cost of `kinship top` while it runs, at 100 samples a second | 3 to 5% of the work of five busy VMs. Two runs without it differ by 1.1% |
| Pause of a running VM while a scout is forked from it | 29 ms |
| Create a scout, stop it once, and remove it | 0.48 s |
| Time that a scout is stopped for one judged call | 40 ms |
| Memory for two improvements, shared by the whole family | 20 KB |

![Decompression speed of each running VM over time, rising as the improvement arrives](../demo/results/work-over-time.svg)

This chart shows the checksum loop, so it illustrates the rollout and not the gain of a real job. Some lines drop by a third for a while. I think the reason is the laptop, which has fast and slow cores.

![Seconds until 5 and 10 VMs have the faster function](../demo/results/delivery-against-restart.svg)

## The whole loop without supervision

I ran `kinship cycle --rounds 2 --spread` on the agent family with an AI model, and did not intervene. It took 58 minutes:

1. It found git's SHA-1 function. It refused one version that was correct but hardly faster, and accepted the next one.
2. It found `inflate_fast` and accepted the first version.
3. It rolled out both improvements and offered them to the other families.
4. It judged all of them again.

[cycle-agents.jsonl](../demo/results/cycle-agents.jsonl) is the log of that run. It lists the accepted versions only.

## Repeat the measurements

Create the families as described in the [README](../README.md#how-to-run-it), and run `demo/vm/pin.sh` on your computer. Then run these commands in the VM:

| Command | Measures |
|---|---|
| `demo/measure_work.py OUT agent` | Whole jobs. Use `data` or `rl` for the other families |
| `demo/rollouts.py` | RL rollouts per minute |
| `demo/measure.py OUT` | The rollout itself. Needs the family of `demo/family.sh 10` with `adler32_z` and `crc32_z` at 100% |
