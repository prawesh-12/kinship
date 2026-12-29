#!/usr/bin/env python3
"""What a machine does that prepares text for training: reads web pages from .warc.gz files, takes the text out of the
HTML, drops pages of poor quality and pages it has seen, and writes the rest as .jsonl.gz.

  data.py make           makes the crawl, in the parent
  data.py                for ever, picked by chance
  data.py same TIMES     the same shards every time, and what they took
"""

import gzip
import json
import pathlib
import random
import re
import sys
import zlib

import xxhash
from lxml import etree, html

from common import WORK, main, scratch

SHARDS = 6
PAGES = 60
SKIPPED = {"script", "style", "noscript", "nav", "header", "footer"}
COMMON = set("the of and to a in is that for it as with be on by this are or an from at not you if".split())


def make():
    """Six files of sixty pages. One page in five comes twice, under another address, as crawls have it."""
    pages = sorted(path for root in ("/usr/share/doc/python3.14-doc", "/usr/share/doc/python3-doc", "/usr/share/doc/git-doc", "/usr/share/doc/git")
                   for path in pathlib.Path(root).rglob("*.html") if path.is_file() and 4096 < path.stat().st_size < 400_000)
    pages = sorted({path.resolve() for path in pages})
    chance = random.Random(1)
    chosen = chance.sample(pages, SHARDS * PAGES)
    (WORK / "crawl").mkdir(exist_ok=True)
    expected = {}
    for shard in range(SHARDS):
        mine = chosen[shard * PAGES:(shard + 1) * PAGES]
        mine += chance.sample(mine, PAGES // 5)
        chance.shuffle(mine)
        with open(WORK / "crawl" / f"{shard}.warc.gz", "wb") as out:
            for number, path in enumerate(mine):
                body = path.read_bytes()
                answer = b"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n" + body
                head = (f"WARC/1.0\r\nWARC-Type: response\r\nWARC-Target-URI: https://example.org/{shard}/{number}\r\n"
                        f"Content-Type: application/http; msgtype=response\r\nContent-Length: {len(answer)}\r\n\r\n").encode()
                # Each record is a gzip member of its own, as in Common Crawl.
                out.write(gzip.compress(head + answer + b"\r\n\r\n", 6, mtime=0))
        expected[shard] = prepare(shard)
    (WORK / "expected.json").write_text(json.dumps(expected))
    print(expected, sum(path.stat().st_size for path in (WORK / "crawl").iterdir()))


def records(path):
    """The pages of a .warc.gz file."""
    left = path.read_bytes()
    while left:
        member = zlib.decompressobj(31)
        record = member.decompress(left)
        left = member.unused_data
        head, _, answer = record.partition(b"\r\n\r\n")
        address = re.search(rb"WARC-Target-URI: (\S+)", head)[1].decode()
        yield address, answer.partition(b"\r\n\r\n")[2].removesuffix(b"\r\n\r\n")


def text_of(page):
    tree = html.fromstring(page, parser=html.HTMLParser(encoding="utf-8"))
    parts = []
    for element in tree.iter(etree.Element):
        if element.tag in SKIPPED or any(above.tag in SKIPPED for above in element.iterancestors()):
            continue
        parts.extend(part for part in (element.text, element.tail) if part)
    return re.sub(r"\s+", " ", " ".join(parts)).strip()


def is_good(text):
    """The kind of rules that Gopher and FineWeb use: enough words, of usual length, and some that every text has."""
    words = text.split()
    if len(words) < 50:
        return False
    usual = sum(map(len, words)) / len(words)
    return 3 <= usual <= 10 and sum(word.lower() in COMMON for word in words) / len(words) > 0.06


def prepare(shard):
    """How many pages there were, how many were kept, and a hash of all that was written."""
    seen, kept, pages, all_of_it = set(), 0, 0, xxhash.xxh64()
    out = scratch("out") / f"{shard}.jsonl.gz"
    with gzip.open(out, "wt", compresslevel=6) as written:
        for address, page in records(WORK / "crawl" / f"{shard}.warc.gz"):
            pages += 1
            text = text_of(page)
            key = xxhash.xxh64_hexdigest(text)
            if key in seen or not is_good(text):
                continue
            seen.add(key)
            line = json.dumps({"url": address, "text": text}) + "\n"
            written.write(line)
            all_of_it.update(line)
            kept += 1
    # Read back, as the next step would: gzip checks the CRC of all of it.
    with gzip.open(out, "rt") as again:
        if sum(1 for _ in again) != kept:
            return None
    return [pages, kept, all_of_it.hexdigest()]


def shard(chance):
    """One file. Gives how many pages it had, so that `units` counts pages."""
    number = chance.randrange(SHARDS)
    found = prepare(number)
    return found[0] if found == json.loads((WORK / "expected.json").read_text())[str(number)] else False


if __name__ == "__main__":
    if sys.argv[1:] == ["make"]:
        make()
    else:
        import lxml.etree
        main({"shard": shard}, lambda _: "shard", ["/usr/bin/python3", lxml.etree.__file__, xxhash._xxhash.__file__])
