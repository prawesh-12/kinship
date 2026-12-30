# Limits

## Which VMs

- Kinship supports x86-64 only, and VMs with up to 3 GiB of memory.
- The library's pages must be pinned in the parent VM with `mlock`, and Linux must not move pinned pages. `demo/work/common.py` and `demo/work/begin.sh` do both.
- A VM that boots again from its disk leaves the family and uses the original function.

## Which functions

- The function must start with `endbr64`, or the calls to it must be plain `call` or `jmp` instructions. A call that crosses a page boundary cannot be redirected.
- The function must do the same thing when it is called again with the same input.
- It must return an integer or nothing. Floating-point functions are not supported.
- A function without a name is identified by its offset, so its card is valid for one build of the file. Another build needs its own card.
- If the compiler copied a function into other functions, those copies stay as they are.

Few functions meet all conditions. I checked 8,573 exported functions in libz, libc, libcrypto, libzstd, and liblzma:

| Condition | Functions |
|---|---|
| Can have a door | 7,364 |
| Can also be judged | 2,023 |
| Are also long enough to be worth it | 147 |

Internal functions are not included in these numbers.

## How much new code

All improvements of a file share the unused bytes at the end of its code. That is 1,920 bytes in Ubuntu's zlib and 2,943 bytes in its git. The median of the 1,484 libraries that I checked is about 2,100 bytes. An improvement keeps its space after it is withdrawn.

There is no larger place for the code. It must be in memory that every program with the library already has, that is executable, and that a 2 GB jump can reach. The body of the replaced function would be larger, but a thread may be sleeping in the middle of it.

## What Kinship does not speed up

- At least a quarter of an agent's CPU time and a fifth of the data family's goes to the Python interpreter, spread over many functions.
- Kinship has nothing to do with the AI model itself. It does not touch GPU code or tokenizers.
- libcrypto uses 0.1% of the agents' time and already has fast code.

## What the judge does not see

- A twin has one processor. Bugs that need two processors to use the same data are not found.
- The judge compares calls that really happened. [How Kinship is tested](testing.md#what-the-tests-do-not-prove) explains what that means.

## Operation

- A withdrawal takes well under a second with a few VMs. The slowest one in my load tests took 9 s, on a laptop with a nearly full disk.
- If virtax's storage pool is full, every write of every VM blocks, and a running rollout blocks too. This happened to me with four families in a pool of 64 GB, because each sleeping VM stores several layers of its memory there. The demo scripts now check for free space first.
- Records are files on one server. In a cluster, `demo/share-records.sh` copies them to the other servers, and you must run it after every change. If a VM moves to a server without the records, it keeps its improvements, and a withdrawal does not reach it.
- If a program writes into the library's file in place, it also writes the door to its disk. Package managers do not do this. They write a new file.
