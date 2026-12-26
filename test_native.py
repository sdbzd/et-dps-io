"""Black-box checks of the actual executable, including failure isolation."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from zipfile import ZipFile

from test_read import fixtures


@unittest.skipUnless(os.environ.get("NATIVE_EXE"), "set NATIVE_EXE to the built CLI")
class Native(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        fixtures(self.root)
        self.exe = Path(os.environ["NATIVE_EXE"]).resolve()

    def invoke(self, *paths, status=0):
        result = subprocess.run([self.exe, *paths], capture_output=True, timeout=20)
        self.assertEqual(result.returncode, status, result.stderr[:500])
        lines = [json.loads(line) for line in result.stdout.splitlines()]
        self.assertEqual(len(lines), len(paths))
        return lines

    def test_failure_isolation(self):
        good = self.root/"book.xlsx"
        bad = self.root/"破损文件.et"
        bad.write_bytes(bytes.fromhex("d0cf11e0a1b11ae1"))
        missing = self.root/"missing.dps"
        a,b,c = self.invoke(bad, missing, good, status=1)
        self.assertIn("error", a)
        self.assertIn("error", b)
        self.assertEqual(c["sheets"][0]["cells"]["D1"]["formula"], "=B1*C1")

    def test_ignore_extension(self):
        destination = self.root/"不是表格.et"
        destination.write_bytes((self.root/"deck.pptx").read_bytes())
        item, = self.invoke(destination)
        self.assertEqual(item["format"], "PPTX")
        self.assertEqual(item["scope"], "partial")

    def test_ambiguous_zip(self):
        p = self.root/"ambiguous.zip"
        with ZipFile(p,"w") as z:
            for name in ["[Content_Types].xml","ppt/presentation.xml","xl/workbook.xml"]:
                z.writestr(name, "")
        item, = self.invoke(p,status=1)
        self.assertIn("ambiguous", item["error"])

    def test_presentation_relationship_order(self):
        from xml.etree import ElementTree as ET
        p = self.root/"reordered.pptx"
        with ZipFile(self.root/"deck.pptx") as src, ZipFile(p,"w") as dest:
            for part in src.namelist():
                value = src.read(part)
                if part=="ppt/presentation.xml":
                    xml = ET.fromstring(value)
                    order = xml.find("{*}sldIdLst")
                    order[:] = list(reversed(list(order)))
                    value = ET.tostring(xml)
                dest.writestr(part,value)
        item, = self.invoke(p)
        self.assertEqual(item["slides"][0]["shapes"][0]["text"], "摘要")
        self.assertEqual(item["slides"][0]["notes"], "演讲备注")
        self.assertEqual(item["slides"][1]["shapes"][0]["text"], "第一页")

    def test_invalid_target(self):
        p = self.root/"escape.pptx"
        with ZipFile(self.root/"deck.pptx") as src, ZipFile(p,"w") as dest:
            for part in src.namelist():
                value = src.read(part)
                if part=="ppt/_rels/presentation.xml.rels":
                    value = value.replace(b"slides/slide1.xml", b"../../outside.xml")
                dest.writestr(part,value)
        item, = self.invoke(p,status=1)
        self.assertIn("outside package", item["error"])

    @unittest.skipUnless(os.getenv("POI_DIR"), "public DPS fixtures")
    def test_extract_current_images(self):
        from collections import Counter
        from xlrd.compdoc import CompDoc
        from et_dps_io.legacy import children
        deck=Path(os.environ["POI_DIR"])/"case30.dps"
        out=self.root/"演示图片"
        doc,=self.invoke(deck)
        self.assertEqual(doc["picture_references"],177)
        self.assertEqual(doc["unresolved_pictures"],0)
        self.assertEqual(next(s for s in doc["slides"][0]["shapes"] if s["id"]==5121)["picture_refs"][0]["slot"],2)
        run=subprocess.run([self.exe,"--extract-images",out,deck],capture_output=True,timeout=30)
        self.assertEqual(run.returncode,0,run.stdout[:100])
        report=json.loads((out/"manifest.json").read_bytes())
        self.assertEqual(report["exported"],122)
        self.assertEqual(report["unresolved"],[])
        self.assertEqual(sum(len(x["uses"]) for x in report["images"]),177)
        self.assertEqual(Counter(p.suffix for p in out.iterdir()),{".json":1,".png":116,".gif":1,".jpg":5})
        ref=list(children(CompDoc(deck.read_bytes()).get_named_stream("Pictures")))
        for i,entry in enumerate(report["images"]):
            self.assertEqual(entry["picture_index"],i)
            self.assertEqual((out/entry["file"]).read_bytes(),ref[i][2][17:])
        again=subprocess.run([self.exe,"--extract-images",out,deck],capture_output=True,timeout=30)
        self.assertEqual(again.returncode,1)
        self.assertEqual(json.loads((out/"manifest.json").read_bytes()),report)

    @unittest.skipUnless(os.getenv("POI_DIR"), "public DPT fixture")
    def test_master_image_reuse(self):
        item,=self.invoke(Path(os.environ["POI_DIR"])/"case29.dpt")
        refs=[r for m in item["masters"] for s in m["shapes"] for r in s.get("picture_refs",[])]
        self.assertEqual([(r["role"],r["picture_index"]) for r in refs],[("fill",0),("fill",0)])

    @unittest.skipUnless(os.getenv("POI_DIR"), "public ET fixtures")
    def test_chart_references(self):
        path=Path(os.environ["POI_DIR"])
        for filename,label in [("case3.et","アジア"),("case11.et","Asia")]:
            book,=self.invoke(path/filename)
            sheet,=book["sheets"]
            chart,=sheet["charts"]
            series=chart["series_data"]
            self.assertEqual(len(series),3)
            self.assertEqual(series[0]["label"]["text"],label)
            for i,item in enumerate(series,3):
                self.assertEqual(item["label"]["range"],f"B{i}")
                self.assertEqual(item["values"],{"source":"cells","sheet":"Sheet1","range":f"C{i}:F{i}"})
                self.assertEqual(item["categories"]["range"],"C2:F2")
                self.assertEqual(item["value_count"],4)
        book,=self.invoke(path/"case20.ett")
        source=book["sheets"][1]["charts"][0]["series_data"][0]
        self.assertEqual(source["values"]["sheet"],"sales analysis (2)")
        self.assertEqual(source["categories"]["range"],"A5:A27")
        self.assertEqual(source["values"]["range"],"B5:B27")

    @unittest.skipUnless(os.getenv("POI_DIR"), "public XLS fixture")
    def test_shared_formula_groups(self):
        book,=self.invoke(Path(os.environ["POI_DIR"])/"FormulaEvalTestData.xls")
        pages=book["sheets"]
        self.assertEqual(sum(len(s["formula_groups"]) for s in pages),9)
        self.assertEqual(sum(c.get("formula_info",{}).get("shared",False) for s in pages for c in s["cells"].values()),62)
        self.assertEqual(pages[1]["formula_groups"],[{"kind":"shared","range":"H4:H14","uses":11}])
        for i in range(4,15):
            c=pages[1]["cells"][f"H{i}"]
            self.assertEqual(c["formula_info"]["anchor"],"H4")
            self.assertEqual(c["formula"].replace(" ",""),f"=FV(B{i},C{i},D{i},E{i},F{i})")
