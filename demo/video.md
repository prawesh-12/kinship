# The video: three minutes at most

Every picture is the lab as it is: no cuts within a command but where the text says so. The numbers are those of the README.

| Time | Picture | Said, or shown as text |
|---|---|---|
| 0:00 | Title. Then `demo/progress.sh`: agents' machines, each counting its tasks | Coding agents run in machines of their own, thousands of them, all copies of one. They all run the same git, the same zlib, the same Python. |
| 0:15 | `kinship top`, the first lines | Where does all their time go? A fifth of it into one function: git's SHA-1. Nobody can stop these machines to install a faster one: the agents would lose their work. |
| 0:35 | The task text, then a version by Claude, scrolling. Cut | So we ask a model for a faster one. And we do not trust the answer. |
| 0:50 | `kinship propose`: first version REFUSED, second ACCEPTED | This one is faster, and right on every call the agents make. But it no longer sees SHA-1 attacks. Its own check catches that. The next passes the check, and then runs beside the original, on real calls, in copies of a live machine. Every byte must be the same. |
| 1:20 | `kinship rollout`: 1 of 3, then 3 of 3. The counts go on | Now it goes into the memory that all machines share. First under one machine, then under all, while they work. Nothing restarts. |
| 1:45 | A sleeping machine wakes. A new fork. `kinship spread` | One that slept wakes with it. New ones are born with it. And another family, for RL training, gets it after a check of its own. |
| 2:05 | `kinship withdraw`: 0.2 s. `kinship share 100` | One command takes it back everywhere, in a fifth of a second. |
| 2:20 | The picture `whole-jobs.svg` | Whole jobs, measured on and off by turns: agents do @AGENTS@% more work on the same machines. RL rollouts @RL@%. Preparing data @DATA@%. |
| 2:40 | The flowchart of the README | Virtax keeps a machine's memory in layers. Kinship adds one operation: put a layer in below a machine that runs, and take it out again. |
| 2:55 | The repository's address | Kinship. One faster function for every relative at once. |

## How to record

1. `demo/vm/start.sh`, then the three families as the README says, and `demo/vm/pin.sh`.
2. In the VM: `demo.sh`, without `--auto`. It stops for Enter between its parts, in the order above.
3. A terminal of 110 by 30 characters, dark on light, 18 points.
