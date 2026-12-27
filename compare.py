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
import xlrd
from xlrd.compdoc import CompDoc
from et_dps_io.legacy import children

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
    require(a.get("charts",[])==[{k:v for k,v in chart.items() if k!="series_data"} for chart in b.get("charts",[])], "chart metadata/cache")
    for chart in b.get("charts",[]):
        require(len(chart["series_data"])==chart["series"],"series count")
        for series in chart["series_data"]:
            counts["series"]+=1
            for role in ("label","values","categories","bubbles"):
                item=series[role]
                require(item["source"]!="unresolved","chart source")
                if item["source"]=="cells":
                    counts["ranges"]+=1
    counts["charts"]+=len(a.get("charts",[]))
    if a.get("kind")=="ChartSheet":
        require(b["kind"]=="ChartSheet" and "cells" not in b, "chart exposed as grid")
        return
    require(sorted(a["merges"])==sorted(b["merges"]), "merged ranges")
    counts["merges"]+=len(a["merges"])
    left,right=a["cells"],b["cells"]
    for c in b["cells"].values():
        if "formula_info" in c and "charts" in a:
            counts["binary_formulas"]+=1
            if "formula_anchor" in c:
                anchor=c["formula_anchor"]
                group=b["formula_groups"][c["array_group"]]
                require(group["kind"]=="array" and group["anchor"]==anchor and
                        group["formula"]==right[anchor]["formula"] and group["formula"].startswith("={"),
                        "array formula reference")
            else:
                require(bool(c.get("formula","")[1:]),"empty formula")
            if c["formula_info"]["shared"]:
                counts["shared"]+=1
    counts["formula_errors"]+=b["unsupported_formulas"]
    counts["formulas"]+=sum("formula" in c or "formula_anchor" in c for c in right.values())
    diff=[]
    for pos in sorted(left.keys()|right.keys()):
        x=left.get(pos)
        y=right.get(pos,{})
        if x and x["type"]=="f":
            ok=x["value"]==y.get("formula")
        else:
            ok=x is not None and "value" in y and equal_value(x["value"],y["value"])
        if x and "style" in x and "charts" in a:
            require(x["style"]==y.get("style"),f"{pos} style index")
            counts["styled_cells"]+=1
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


def biff_styles(path,b,counts):
    if any(x["kind"]=="ChartSheet" for x in b["sheets"]):
        return
    from openpyxl.utils import get_column_letter
    book=xlrd.open_workbook(str(path),formatting_info=True)
    require(len(b["styles"])==len(book.xf_list),"XF count")
    for xf,s in zip(book.xf_list,b["styles"]):
        require((xf.font_index,xf.format_key,xf.alignment.hor_align,xf.alignment.vert_align)==
                (s["font"],s["number_format"],s["horizontal"],s["vertical"]),"XF fields")
        require(bool(xf.is_style)==s["is_style"],"XF kind")
        mask=sum(getattr(xf,"_"+name+"_flag")<<i for i,name in enumerate(
                ("format","font","alignment","border","background","protection")))
        require(mask==s["attribute_mask"],"XF attribute flags")
        require([getattr(xf.border,side+"_colour_index") for side in ("left","right","top","bottom")]==
                s["border_colors"],"XF border colors")
        counts["xf"]+=1
    for i,f in enumerate(book.font_list):
        if i==4:
            continue
        s=b["fonts"][i]
        require((f.name,f.height,f.weight)==(s["name"],s["height_twips"],s["weight"]),"font")
        counts["fonts"]+=1
    for sheet,tab in zip(book.sheets(),b["sheets"]):
        require(len(sheet.hyperlink_list) == len(tab["hyperlinks"]), "BIFF hyperlink count")
        for src, link in zip(sheet.hyperlink_list, tab["hyperlinks"]):
            start = get_column_letter(src.fcolx + 1) + str(src.frowx + 1)
            end = get_column_letter(src.lcolx + 1) + str(src.lrowx + 1)
            area = start if start == end else f"{start}:{end}"
            require(link["range"] == area, "BIFF hyperlink range")
            require((link.get("target"), link.get("location"), link.get("tooltip"), link.get("display"))
                    == (src.url_or_path, src.textmark, src.quicktip, src.desc),
                    f"BIFF hyperlink destination or label at {area}")
            counts["biff_links"] += 1
        for (r,c),expected in sheet.rich_text_runlist_map.items():
            cell=tab["cells"][get_column_letter(c+1)+str(r+1)]
            rich=b["rich_strings"][str(cell["rich_string"])]
            require([(run["start"],run["font"]) for run in rich["runs"]]==expected,"rich tag runs")
            counts["rich_cells"]+=1
        for row in tab["rows"]:
            ref=sheet.rowinfo_map[row["row"]]
            require((bool(ref.hidden),ref.height)==(row["hidden"],row["height_twips"]),"row layout")
            counts["rows"]+=1


def pictures(path,b,counts):
    raw=CompDoc(path.read_bytes()).get_named_stream("Pictures") or b""
    images=b["pictures"]
    offset=0
    for image,(_,_,body) in zip(images,children(raw),strict=True):
        require(image["record_offset"]==offset and image["record_size"]==len(body)+8,"picture bounds")
        offset+=len(body)+8
        if image["encoding"] in ("png","jpeg","gif"):
            start=image["payload_offset"]
            require(start+image["payload_size"]==offset, "raster length")
            require(raw[start:].startswith({"png":bytes.fromhex("89504e47"),"gif":b"GIF","jpeg":bytes.fromhex("ffd8ff")}[image["encoding"]]),"raster magic")
        counts["pictures"]+=1
    require(b["unresolved_pictures"]==0,"unresolved picture link")
    counts["image_links"]+=b["picture_references"]
    if path.name=="case30.dps":
        require(Counter(x["encoding"] for x in images)=={"png":116,"gif":1,"jpeg":5},"DPS pictures")


def compare(exe,path,counts):
    a,b=read(path),native(exe,path)
    require(a["format"]==b["format"],"format")
    if "sheets" in a:
        require("rich_text_warning" not in b,b.get("rich_text_warning"))
        require(len(a["sheets"])==len(b["sheets"]),"sheet count")
        for x,y in zip(a["sheets"],b["sheets"]):
            sheet(x,y,counts)
        counts["sheets"]+=len(a["sheets"])
        if a["format"]=="BIFF":
            biff_styles(path,b,counts)
    elif a["format"]=="PPT":
        presentation(a,b,counts)
        pictures(path,b,counts)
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
        return int(bool(failures) or counts["formula_errors"]!=0)


if __name__=="__main__":
    sys.exit(main(Path(sys.argv[1]).resolve()))
