#!/usr/bin/env python3
"""One rollout of a coding task: clone a repository, apply the model's change, and run the tests. The result is the
reward, 1 or 0. Half of the changes are wrong on purpose and must get 0.

  rl.py                   waits, because this machine is only the image that rollouts are forked from
  rl.py rollout NUMBER    runs one rollout and prints its reward
"""

import os
import subprocess
import sys
import time

from common import WORK, pin, run, scratch


def rollout(number):
    into = scratch("rollout") / "click"
    run("git", "clone", "--quiet", "--no-local", WORK / "repo.git", into)
    run("git", "-C", into, "checkout", "--quiet", (WORK / "tested").read_text().strip())
    run("python3", "-m", "pip", "install", "--quiet", "--disable-pip-version-check", "--no-index",
        "--find-links", WORK / "wheels", "--target", into / "site", "requests")
    wrong = number % 2 == 1
    source = into / "src/click/types.py"
    before = source.read_text()
    after = before.replace('"1", "true", "t", "yes", "y", "on"', '"1", "true", "t", "yes", "y"' if wrong else '"1", "true", "t", "yes", "y", "on"')
    assert before != after or not wrong, "the change has no place"
    source.write_text(after)
    done = subprocess.run(["python3", "-m", "pytest", "-q", "-x", "-p", "no:cacheprovider", "tests/test_basic.py"], cwd=into,
                          capture_output=True, text=True, env={**os.environ, "PYTHONPATH": f"{WORK}/tools:src", "PYTHONDONTWRITEBYTECODE": "1"})
    return int(done.returncode == 0), int(not wrong)


if __name__ == "__main__":
    if sys.argv[1:2] == ["rollout"]:
        reward, expected = rollout(int(sys.argv[2]))
        print(f"reward={reward} {'right' if reward == expected else 'WRONG'}")
    else:
        pin(["/usr/bin/python3", "/usr/bin/git", "/usr/lib/git-core/git"])
        with open("/progress", "w") as out:
            out.write("total=1 ready wrong=0\n")
        while True:
            time.sleep(3600)
