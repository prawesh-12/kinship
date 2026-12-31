# How Kinship is tested

A wrong version of a function would corrupt data in every VM of a family. This page lists what I did to find out whether Kinship prevents that, and which bugs I found on the way.

## Does the judge catch wrong versions?

- **The original against itself:** 0 of 32,500 calls differed. Kinship runs the original twice for every judged call.
- **Three wrong versions, built on purpose:** the judge caught `wrong-late` and `wrong-tail` in every judgement of 300 calls or more. With only 100 calls, it missed `wrong-tail` 8 out of 100 times.
- **The hardest wrong version:** `wrong-final` gives a wrong result in 149 of 30,000 calls, which is about 1 in 200. A judgement of 300 calls missed it 17 out of 90 times. A judgement of 1,000 calls caught it 30 out of 30 times. By calculation, 1,000 calls miss it about once in 150 times.

For this reason, a rollout reaches every running VM of a family only after 1,000 equal calls, and `kinship watch` keeps judging afterwards. The manual commands `apply` and `share` do not check this.

## Does Kinship stop a wrong version that got through?

- I forced `wrong-final` past the judge and gave it to every VM. `kinship watch` found it in its first round and withdrew it.
- A rollout of another wrong version stopped at the first VM.

## Are the new versions correct beyond live calls?

- **git's SHA-1** was correct on more than 11 million random blocks and on four published collision files. A version that no longer detects these attacks passes every live call and fails this test.
- **`inflate_fast`** was correct on 566,000 generated calls that wrote 1.35 GB, including invalid input.
- **`crc32_z` and `adler32_z`** ran in a fuzzer against zlib, with 2.3 and 4.5 million calls. The buffers were next to pages that cannot be read. The fuzzer found no difference.

## Does every VM get and lose an improvement correctly?

`demo/family-check.sh` tests a rollout and a withdrawal for each of these cases:

- a running VM,
- a sleeping VM,
- a new fork of the old snapshot,
- a fork of an improved VM,
- and a VM after a restart of the virtax worker.

`demo/vm/two-servers.sh` creates a cluster of two servers that share one storage pool. A VM on the second server got the improvement 0.1 s after the record was there. A VM that moved between the servers while it worked kept the improvement. I also changed a record so that its code seemed to need AVX-512, which the CPU of the second server does not have. The worker then removed the improvement from every VM on that server.

## Does it hold under load?

`demo/load.sh` applies and withdraws improvements over and over while every VM works, and puts VMs to sleep and wakes them.

| Family | Duration | Changes |
|---|---|---|
| Agents | 30 min | 3,360 |
| Data preparation | 30 min | 7,047 |
| Checksums | 30 min | 8,342 |
| Agents and data at the same time, on the last build | 10 min | 1,458, with 28 sleeps |

No VM gave a wrong result, and no VM restarted. The logs of these runs are not in the repository, so you cannot check the table against them. To repeat a run, use `demo/load.sh`. The slowest door closed 9 s after its withdrawal.

The kernel module has its own test. It inserted and removed a layer 162,281 times while threads read and wrote the same pages. No write was lost, and every read returned either the old byte or the new byte.

## Bugs that these tests found

All of them are fixed.

- **A door that was not safe to remove.** One VM crashed after 974 removals. Kinship now uses stepping stones, which [How Kinship works](how-it-works.md#redirect-the-callers) describes.
- **Slow withdrawals.** One waited for a minute because the storage pool was full, and one waited 37 s for a slow disk. Withdrawals are now noted in memory first.
- **A repair of a healthy VM.** Kinship repairs VMs that have their own copy of a changed page. It once took a healthy VM for one of them and wrote into it. That VM could not see later improvements any more. Kinship now asks the kernel module which pages a VM really owns.
- **Two layers with one name.** A door that was withdrawn and opened again was stored twice in the pool. A VM that used it could not go to sleep. A door now gets a new name each time it opens.
- **Lost layers after a crash.** After a server ran out of memory and restarted, no VM had some of the layers any more. Kinship now rebuilds such layers from their record, which contains every byte.
- **A race with virtax.** Virtax merged the layers of a VM while `kinship spread` read them, so the command skipped that family. Kinship now reads the layers again. I caused this race six times on purpose, and the command succeeded each time.

A code review found the next three, after all the runs on this page. Their fixes have unit tests in `tool/src/`. I have not repeated the demo and the load tests with them yet.

- **A small family without a real first step.** The rule of 1,000 calls applied only to the step to 100%. With one running VM, the first step already reached the whole family. In a recorded demo, that VM had a new version after 100 judged calls. Now the rule applies to each step that would reach every running VM.
- **A delivery that was only partly done.** If some VMs did not get an improvement within a minute, `rollout`, `share`, and `apply` went on as if they had it. This is now an error, and `rollout` withdraws the version.
- **Missing verdicts without a consequence.** If `kinship watch` could not judge an improvement any more, it only warned. It can now withdraw it, with `--withdraw-after`.

## What the tests do not prove

A comparison on real calls says nothing about a call that never happened. It is evidence and not a proof. That is why Kinship keeps judging after a rollout and can withdraw a version from every VM.
