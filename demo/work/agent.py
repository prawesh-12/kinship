#!/usr/bin/env python3
"""The work of a coding agent's machine, in a loop: install packages, clone and check a repository, unpack a source
archive, and run a test suite. Everything is stored in the machine, so no network is needed.

  agent.py               random tasks, without end
  agent.py same TIMES    the same tasks every time, with their CPU time
"""

import csv
import hashlib
import os
import subprocess
import tarfile

from common import SCRATCH, WORK, main, run, scratch

PACKAGES = ["requests", "flask", "rich", "sympy", "pydantic", "numpy"]


def install(chance):
    """Runs `pip install` on some packages. Checks the SHA-256 of every tenth installed file against the package's own
    list."""
    into = scratch("site")
    wanted = chance.sample(PACKAGES, 2)
    run("python3", "-m", "pip", "install", "--quiet", "--disable-pip-version-check", "--no-index",
        "--find-links", WORK / "wheels", "--target", into, *wanted)
    records = list(into.glob("*.dist-info/RECORD"))
    if not records:
        return False
    for record in records:
        with open(record, newline="") as lines:
            for number, (name, digest, _) in enumerate(csv.reader(lines)):
                # With --target, scripts are installed in another folder.
                if number % 10 == 0 and digest.startswith("sha256=") and not name.startswith(".."):
                    found = hashlib.sha256((into / name).read_bytes()).digest()
                    import base64
                    if base64.urlsafe_b64encode(found).rstrip(b"=").decode() != digest[7:]:
                        return False


def clone(chance):
    """Clones a repository as over a network, checks out a random commit, and runs `git fsck`. git must report no
    changes."""
    into = scratch("clone") / "click"
    commit = chance.choice((WORK / "commits").read_text().split())
    run("git", "clone", "--quiet", "--no-local", WORK / "repo.git", into)
    run("git", "-C", into, "checkout", "--quiet", commit)
    run("git", "-C", into, "fsck", "--no-progress")
    return run("git", "-C", into, "rev-parse", "HEAD").strip() == commit and not run("git", "-C", into, "status", "--porcelain")


def unpack(chance):
    """Unpacks a source archive and three wheels with Python, as build tools do. Checks the names and sizes."""
    into = scratch("unpack")
    with tarfile.open(WORK / "source.tar.gz") as archive:
        archive.extractall(into, filter="data")
        if any((into / one.name).stat().st_size != one.size for one in archive.getmembers() if one.isfile()):
            return False
    for wheel in chance.sample(sorted((WORK / "wheels").glob("*.whl")), 3):
        run("python3", "-m", "zipfile", "-e", wheel, into / wheel.stem)


def test(_):
    """Runs the project's own tests. All must pass."""
    into = scratch("test")
    run("git", "clone", "--quiet", "--no-local", WORK / "repo.git", into / "click")
    run("git", "-C", into / "click", "checkout", "--quiet", (WORK / "tested").read_text().strip())
    done = subprocess.run(["python3", "-m", "pytest", "-q", "-x", "-p", "no:cacheprovider", "tests/test_options.py", "tests/test_basic.py"],
                          cwd=into / "click", capture_output=True, text=True,
                          env={**os.environ, "PYTHONPATH": f"{WORK}/tools:src", "PYTHONDONTWRITEBYTECODE": "1"})
    if done.returncode:
        raise RuntimeError(done.stdout[-300:])


TASKS = {"install": install, "clone": clone, "unpack": unpack, "test": test}

if __name__ == "__main__":
    main(TASKS, lambda chance: chance.choice(list(TASKS)), ["/usr/bin/python3", "/usr/bin/git", "/usr/lib/git-core/git"])
