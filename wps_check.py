"""Generate new fixtures via WPS COM and check a small set of invariants."""
import argparse
import json
import tempfile
from pathlib import Path
from test_read import fixtures
from et_dps_io import read


def native_id(app, ext):
    # Discover the installed WPS type library instead of guessing a format number.
    import pythoncom
    lib, _ = app._oleobj_.GetTypeInfo().GetContainingTypeLib()
    hits = {}
    for i in range(lib.GetTypeInfoCount()):
        if lib.GetTypeInfoType(i) != pythoncom.TKIND_ENUM:
            continue
        info = lib.GetTypeInfo(i)
        for j in range(info.GetTypeAttr().cVars):
            var = info.GetVarDesc(j)
            name = info.GetNames(var.memid)[0].lower()
            if name in {"xlet","xlfileformatet","xlwpset","xletworkbook"} and ext == "et":
                hits[name] = var.value
            if name == "ppsaveasdps" and ext == "dps":
                hits[name] = var.value
    if len(set(hits.values())) != 1:
        raise ValueError(f"unknown {ext} enumeration {hits}, specify --{ext}-id")
    return next(iter(hits.values()))


def generate(root, ext, override):
    from win32com.client import DispatchEx
    sheet = ext == "et"
    app = DispatchEx("et.Application" if sheet else "wpp.Application")
    target = root / ("native."+ext)
    fmt = override if override is not None else native_id(app, ext)
    doc = (app.Workbooks.Open(str(root/"book.xlsx")) if sheet else
           app.Presentations.Open(str(root/"deck.pptx"), 0, 0, 0))
    try:
        doc.SaveAs(str(target), fmt)
    finally:
        if sheet:
            doc.Close(False)
        else:
            doc.Close()
    # Avoid quitting an existing shared desktop session.
    return target, fmt, str(app.Version)


def check(doc, ext):
    if ext == "et":
        a,b = doc["sheets"]
        val = lambda addr: a["cells"][addr]["value"]
        return {"names":[a["name"],b["name"]] == ["销售","隐藏"],
                "hidden":b["state"] == "hidden", "merge":a["merges"] == ["A2:C2"],
                "text":val("A1") == "华东" and val("A2") == "合计",
                "numbers":val("B1") == 12 and val("C1") == 3,
                "boolean":val("E1") is True, "formula_or_cache":val("D1") in ("=B1*C1",36)}
    a,b = doc["slides"]
    def texts(page):
        if "outline" in page:
            return page["outline"] + page["drawing"]
        return [s.get("text") for s in page["shapes"]]
    return {"first":"第一页" in texts(a), "second":"摘要" in texts(b)}


def main():
    parser = argparse.ArgumentParser()
    for ext in ("et","dps"):
        parser.add_argument(f"--{ext}-id", type=int)
    args = parser.parse_args()
    root = Path(tempfile.mkdtemp(prefix="wps-",dir=".")).resolve()
    fixtures(root)
    report = {}
    for ext in ("et","dps"):
        result = report[ext] = {"pass":False}
        try:
            path, fmt, version = generate(root, ext, getattr(args, ext+"_id"))
            result.update(format_id=fmt, wps=version, header=path.read_bytes()[:16].hex())
            doc = read(path)
            checks = check(doc, ext)
            result.update(container=doc["format"], checks=checks)
            result["pass"] = all(checks.values())
        except Exception as ex:
            result["error"] = repr(ex)
    text = json.dumps(report, ensure_ascii=False, indent=2)
    (root/"report.json").write_text(text, encoding="utf8")
    print(root, text)
    return int(not all(r["pass"] for r in report.values()))


if __name__ == "__main__":
    raise SystemExit(main())
