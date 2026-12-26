import os
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile
from openpyxl import Workbook
from pptx import Presentation
from pptx.util import Inches
from et_dps_io import read
from et_dps_io.legacy import record, text_atoms
from struct import pack


def fixtures(folder):
    w = Workbook()
    s = w.active
    s.title = "销售"
    s.append(["华东", 12, 3, "=B1*C1", True])
    s.merge_cells("A2:C2")
    s["A2"] = "合计"
    w.create_sheet("隐藏").sheet_state = "hidden"
    w.save(folder/"book.xlsx")
    p = Presentation()
    for label in ["第一页", "摘要"]:
        slide = p.slides.add_slide(p.slide_layouts[6])
        slide.shapes.add_textbox(1, 2, Inches(2), Inches(1)).text = label
    slide.notes_slide.notes_text_frame.text = "演讲备注"
    slide.shapes.add_table(2,2,0,0,Inches(3),Inches(2)).table.cell(1,1).text = "中文"
    p.save(folder/"deck.pptx")


class Local(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = TemporaryDirectory()
        cls.root = Path(cls.temp.name)
        fixtures(cls.root)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def test_cells(self):
        a,b = read(self.root/"book.xlsx")["sheets"]
        self.assertEqual(a["cells"]["D1"]["value"], "=B1*C1")
        self.assertIs(a["cells"]["E1"]["value"], True)
        self.assertEqual(a["merges"], ["A2:C2"])
        self.assertEqual(b["state"], "hidden")

    def test_slides(self):
        a,b = read(self.root/"deck.pptx")["slides"]
        self.assertEqual(a["shapes"][0]["text"], "第一页")
        self.assertEqual(b["notes"], "演讲备注")
        self.assertEqual(b["shapes"][1]["table"][1][1], "中文")

    def test_ignore_suffix(self):
        for src,dst in (("book.xlsx","x.dps"), ("deck.pptx","x.et")):
            target = self.root/dst
            target.write_bytes((self.root/src).read_bytes())
            self.assertEqual(read(target)["format"], src.split(".")[1].upper())

    def test_unknown(self):
        p = self.root/"bad.et"
        p.write_bytes(b"unknown")
        with self.assertRaises(ValueError):
            read(p)

    def test_mixed(self):
        p = self.root/"mixed.zip"
        with ZipFile(p,"w") as z:
            for n in ("[Content_Types].xml","xl/workbook.xml","ppt/presentation.xml"):
                z.writestr(n, "")
        with self.assertRaises(ValueError):
            read(p)

    def test_truncated(self):
        for data in (b"", pack("<HHI",0,4000,8)+b"a"):
            with self.assertRaises(ValueError):
                record(data,0)

    def test_unicode(self):
        text = "中文测试"
        self.assertEqual(list(text_atoms(pack("<HHI",0,4000,8)+text.encode("utf-16le"))),[text])


@unittest.skipUnless(os.getenv("POI_DIR"), "external Apache POI cases")
class External(unittest.TestCase):
    def get(self, name):
        return read(Path(os.environ["POI_DIR"])/name)

    def test_simple(self):
        self.assertEqual(self.get("Simple.xls")["sheets"][0]["cells"]["A1"]["value"],"replaceMe")

    def test_date(self):
        self.assertEqual(self.get("DateFormats.xls")["sheets"][0]["cells"]["B1"]["value"],"2007-08-10T00:00:00")

    def test_large(self):
        sheets = self.get("FormulaEvalTestData.xls")["sheets"]
        self.assertEqual(len(sheets),4)
        self.assertEqual(sum(len(s["cells"]) for s in sheets),4519)

    def test_order(self):
        a,b = self.get("basic_test_ppt_file.ppt")["slides"]
        self.assertEqual(a["outline"][0],"This is a test title")
        self.assertIn("page 2",b["outline"][0])

    def test_comment(self):
        self.assertEqual(self.get("WithComments.ppt")["slides"][0]["outline"][0],"Test Slide")

    def test_box(self):
        self.assertIn("Hello, World!!!",self.get("with_textbox.ppt")["slides"][0]["drawing"])

    def test_colour(self):
        self.assertIn("it’s in black",self.get("Single_Coloured_Page.ppt")["slides"][0]["outline"][0])

    def test_chart_presets(self):
        for file in ("case6.et", "case14.et"):
            with self.subTest(file=file):
                sheets = self.get(file)["sheets"]
                self.assertEqual(len(sheets), 25)
                self.assertTrue(all(s["kind"] == "ChartSheet" for s in sheets))
                self.assertEqual(sheets[0]["name"], "水晶饼图二")
                charts = [c for s in sheets for c in s["charts"]]
                self.assertEqual(len(charts), 25)
                self.assertEqual(sum(c["series"] for c in charts), 105)
                self.assertEqual(sum(len(c["numbers"]) for c in charts), 525)
                self.assertEqual([pt[3] for pt in charts[0]["numbers"]], [1,5,4,3,2])

    def test_embedded_chart(self):
        for file in ("case3.et", "case11.et"):
            s, = self.get(file)["sheets"]
            self.assertEqual(s["cells"]["C2"]["value"], "一月" if file=="case3.et" else "Jan")
            self.assertEqual(s["cells"]["C3"]["value"], 48.5)
            self.assertEqual(len(s["cells"]), 19)
            self.assertEqual(s["charts"][0]["series"], 3)

    def test_dps_page_links(self):
        item = self.get("case30.dps")
        slides = item["slides"]
        self.assertEqual(len(item["masters"]), 3)
        self.assertEqual(len(slides), 33)
        self.assertEqual([s["id"] for s in slides[:4]], [284,260,310,265])
        self.assertEqual(slides[-1]["id"], 332)
        self.assertEqual(len(set(s["notes_id"] for s in slides)), 33)
        self.assertEqual(sum(len(s["drawing"]) for s in slides), 49)
        self.assertEqual(sum(len(s["notes"]) for s in slides), 33)

    def test_empty_deck_has_master(self):
        item = self.get("case4.dps")
        self.assertEqual(item["slides"], [])
        self.assertEqual(len(item["masters"]), 1)

    def test_nonsequential(self):
        slides = self.get("incorrect_slide_order.ppt")["slides"]
        self.assertEqual([p["id"] for p in slides], [256,258,257])

    def test_notes_by_id(self):
        a,b = self.get("basic_test_ppt_file.ppt")["slides"]
        self.assertIn("page 1",a["notes"][0])
        self.assertIn("page two",b["notes"][0])

    def test_supplementary_character(self):
        self.assertIn("𠮟", self.get("54880_chinese.ppt")["slides"][0]["drawing"][0])
