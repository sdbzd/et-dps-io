import argparse
import json
import sys
from pathlib import Path
from . import read


def main():
    parser = argparse.ArgumentParser(description="Inspect local spreadsheets and presentations")
    parser.add_argument("files", nargs="+", type=Path)
    args = parser.parse_args()
    failed = False
    for path in args.files:
        try:
            record = dict(file=str(path), **read(path))
            line = json.dumps(record, ensure_ascii=False, allow_nan=False)
        except Exception as exc:
            failed = True
            line = json.dumps(dict(file=str(path), error=type(exc).__name__, detail=str(exc)))
        sys.stdout.buffer.write((line+"\n").encode("utf8"))
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
