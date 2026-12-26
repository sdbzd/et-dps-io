"""Compare the native CLI with the independent Python baseline on pinned fixtures."""
from collections import Counter
from datetime import datetime
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from et_dps_io import read
from fetch_cases import sources
from test_read import fixtures


def require(condition, msg):
    if not condition:
        raise AssertionError(msg)


def equal_value(a,b):
    if isinstance(b,dict):
        if 'error' in b:
            return a == b["error"]
        if isinstance(a,str) and b.get("datetime"):
            return abs((datetime.fromisoformat(a)-datetime.fromisoformat(b["datetime"])).total_seconds()) < 0.001
        b=b.get("serial")
    if isinstance(a,bool) or isinstance(b,bool):
        return type(a)==type(b) and a==b
    if isinstance(a,(float,int)) and isinstance(b,(float,int)):
        return math.isclose(a,b,rel_tol=1e-12,abs_tol=1e-12)
    return a==b


def sheet(a,b,counts):
    for key in ("name","state"):
        require(a[key]==b[key], f"{key}: {a[key]!r} != {b[key]!r}")
    require(a.get("charts",[])==b.get("charts",[]), "chart metadata/cache")
    counts["charts"]+=len(a.get("charts",[]))
    if a.get("kind")=="ChartSheet":
        require(b["kind"]=="ChartSheet" and "cells" not in b, "chart exposed as grid")
        return
    require(sorted(a["merges"])==sorted(b["merges"]), "merged ranges")
    counts["merges"]+=len(a["merges"])
    left,right=a["cells"],b["cells"]
    counts["formula_errors"]+=b["unsupported_formulas"]
    counts["formulas"]+=sum("formula" in c for c in right.values())
    diff=[]
    for pos in sorted(left.keys()|right.keys()):
        x=left.get(pos)
        y=right.get(pos,{})
        if x and x["type"]=="f":
            ok=x["value"]==y.get("formula")
        else:
            ok=x is not None and "value" in y and equal_value(x["value"],y["value"])
        if not ok:
            diff.append((pos,x and x["value"],y.get("value")))
    require(not diff,f"{len(diff)} differing cells: {diff[:3]}")
    counts["cells"]+=len(left)


def presentation(a,b,counts):
    require(a["size_master_units"]==b["size_master_units"],"canvas")
    for key in ("slides","masters"):
        require(len(a[key])==len(b[key]),key)
        counts[key]+=len(a[key])
        for page,native in zip(a[key],b[key]):
            for field in ("id","outline","drawing","master_id","notes_id","notes","layout"):
                require(page.get(field)==native.get(field),f"{key}: {page['id']} {field}")
            counts["shapes"]+=len(native["shapes"])
            counts["text_atoms"]+=len(page["drawing"])+len(page["outline"])+len(page.get("notes",[]))


def native(exe,path):
    run=subprocess.run([exe,path],capture_output=True,timeout=30)
    require(run.returncode==0,repr((run.stdout+run.stderr)[:300]))
    return json.loads(run.stdout)


def compare(exe,path,counts):
    a,b=read(path),native(exe,path)
    require(a["format"]==b["format"],"format")
    if "sheets" in a:
        require(len(a["sheets"])==len(b["sheets"]),"sheet count")
        for x,y in zip(a["sheets"],b["sheets"]):
            sheet(x,y,counts)
        counts["sheets"]+=len(a["sheets"])
    elif a["format"]=="PPT":
        presentation(a,b,counts)
    else:
        require(len(a["slides"])==len(b["slides"]),"slide count")
        for x,y in zip(a["slides"],b["slides"]):
            require(x["id"]==y["id"] and x["notes"]==y["notes"],"slide ID/notes")
            require(len(x["shapes"])==len(y["shapes"]),"shapes")
            for left,right in zip(x["shapes"],y["shapes"]):
                for key in ("text","table","box","name"):
                    require(left.get(key)==right.get(key),key)
    counts[path.suffix]+=1


def main(exe):
    counts=Counter()
    failures=[]
    with tempfile.TemporaryDirectory() as tmp:
        fixtures(Path(tmp))
        paths=[Path(os.getenv("POI_DIR","poi-cases"))/name for name,_,_ in sources()]
        paths.extend(sorted(Path(tmp).iterdir()))
        for path in paths:
            try:
                compare(exe,path,counts)
            except Exception as e:
                print("DIFF",path.name,repr(e)[:400])
                failures.append(path.name)
        print("Compared",len(paths),"failed",len(failures),dict(counts))
        return int(bool(failures))


if __name__=="__main__":
    sys.exit(main(Path(sys.argv[1]).resolve()))
