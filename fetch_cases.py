"""Fetch the seven external test inputs only when explicitly invoked."""
import hashlib
from pathlib import Path
from urllib.request import urlopen

root = Path("poi-cases")
root.mkdir(exist_ok=True)
for line in Path("poi.sha256").read_text().splitlines():
    digest, name = line.split()
    folder = "spreadsheet" if name.endswith(".xls") else "slideshow"
    url = f"https://raw.githubusercontent.com/apache/poi/trunk/test-data/{folder}/{name}"
    with urlopen(url,timeout=30) as response:
        content = response.read(2**20)
    if hashlib.sha256(content).hexdigest() != digest:
        raise ValueError(f"changed sample: {name}")
    (root/name).write_bytes(content)
