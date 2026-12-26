"""Fetch only pinned public test files. Do not package the documents."""
from concurrent.futures import ThreadPoolExecutor
import hashlib
from pathlib import Path
import time
from urllib.parse import quote
from urllib.request import urlopen

POI = "6776fd3a34045d7cb1b2f9539b34ef9dccddbc59"


def sources():
    for line in Path("poi.sha256").read_text().splitlines():
        digest, name = line.split()
        folder = "spreadsheet" if name.endswith(".xls") else "slideshow"
        yield name, digest, f"apache/poi/{POI}/test-data/{folder}/{name}"
    for line in Path("wps-cases.tsv").read_text(encoding="utf8").splitlines():
        name, digest, repo, rev, path = line.split("\t")
        yield name, digest, f"{repo}/{rev}/{path}"


def fetch(case):
    name, digest, source = case
    if Path(name).name != name:
        raise ValueError("unexpected path")
    dest = Path("poi-cases") / name
    if dest.is_file() and hashlib.sha256(dest.read_bytes()).hexdigest() == digest:
        return
    for attempt in range(3):
        try:
            with urlopen("https://raw.githubusercontent.com/" + quote(source), timeout=30) as response:
                content = response.read(4 * 1024**2)
            break
        except OSError:
            if attempt == 2:
                raise
            time.sleep(2**attempt)
    if hashlib.sha256(content).hexdigest() != digest:
        raise ValueError(f"changed sample: {name}")
    dest.write_bytes(content)


if __name__ == "__main__":
    Path("poi-cases").mkdir(exist_ok=True)
    with ThreadPoolExecutor(max_workers=4) as pool:
        print(len(list(pool.map(fetch, sources()))), "verified fixtures")
