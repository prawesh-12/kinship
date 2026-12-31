# How to use Kinship

This page shows every step with real output, all commands, and the words that Kinship uses. To set up a test server first, follow [How to run it](../README.md#how-to-run-it).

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

## Each step, with real output

You run `kinship` as root on the virtax server. Kinship installs nothing in your running VMs, and you do not change your programs. The VM that you take the snapshot of needs one preparation: it must pin the library's pages in memory ([details](limits.md#which-vms)). The server needs [my fork of virtax](https://github.com/prawesh-12/virtax), which adds the operations that Kinship uses.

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

## All commands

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

## Run the commands in the demo VM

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
