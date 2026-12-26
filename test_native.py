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
