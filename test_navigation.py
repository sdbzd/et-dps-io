"""Check saved OOXML targets without opening any of them."""
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from xml.etree import ElementTree as ET
from zipfile import ZipFile

from openpyxl import Workbook
from openpyxl.worksheet.hyperlink import Hyperlink
from pptx import Presentation
from pptx.util import Inches

REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
DRAW = "http://schemas.openxmlformats.org/drawingml/2006/main"


@unittest.skipUnless(os.getenv("NATIVE_EXE"), "native executable")
class Navigation(unittest.TestCase):
    def read(self, path):
        result = subprocess.run([Path(os.environ["NATIVE_EXE"]).resolve(), path],
                                capture_output=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stdout[:400])
        return json.loads(result.stdout)

    @unittest.skipUnless(os.getenv("POI_DIR"), "public POI samples")
    def test_range_is_one_link(self):
        path = Path(os.environ["POI_DIR"]) / "sharedhyperlink.xlsx"
        a, b = self.read(path)["sheets"][0]["hyperlinks"]
        self.assertEqual((a["range"], b["range"]), ("A1", "A3:A5"))
        self.assertEqual(a["target"], "http://www.apache.org/")
        self.assertEqual(a["target"], b["target"])
        self.assertEqual(b["display"], "http://www.apache.org")
        self.assertNotEqual(a["relationship"], b["relationship"])

    def test_sheet_scoped_relationships_and_locations(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "链接.xlsx"
            wb = Workbook()
            ws = wb.active
            ws.title = "目录"
            other = wb.create_sheet("A B")
            ws["A1"].hyperlink = Hyperlink(ref="A1", target="https://example.invalid/?a=1&b=2",
                                          location="section", tooltip="提示", display="外部")
            ws["B9"].hyperlink = Hyperlink(ref="B9", location="'A B'!C5", display="跳转")
            other["A1"].hyperlink = "mailto:reader@example.invalid"
            wb.save(path)
            first, second = self.read(path)["sheets"]
        a, b = first["hyperlinks"]
        c, = second["hyperlinks"]
        self.assertEqual((a["target"], a["location"], a["tooltip"]),
                         ("https://example.invalid/?a=1&b=2", "section", "提示"))
        self.assertEqual(b, {"range": "B9", "location": "'A B'!C5", "display": "跳转",
                             "kind": "internal"})
        self.assertEqual(c["relationship"], a["relationship"])
        self.assertEqual(c["target"], "mailto:reader@example.invalid")

    def test_reordered_slide_click_hover_notes_and_table(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "linked.pptx"
            changed = Path(tmp) / "reordered.pptx"
            pres = Presentation()
            page, other = (pres.slides.add_slide(pres.slide_layouts[6]) for _ in range(2))
            box = page.shapes.add_textbox(0, 0, Inches(3), Inches(1))
            box.click_action.target_slide = other
            p = box.text_frame.paragraphs[0]
            p.add_run().text = "𠮟"
            run = p.add_run()
            run.text = "资料"
            run.hyperlink.address = "https://example.invalid/report"
            table = page.shapes.add_table(1, 1, 0, 0, Inches(2), Inches(2)).table
            cell = table.cell(0, 0).text_frame.paragraphs[0].add_run()
            cell.text = "表格"
            cell.hyperlink.address = "https://example.invalid/table"
            note = page.notes_slide.notes_text_frame.paragraphs[0].add_run()
            note.text = "备注"
            note.hyperlink.address = "https://example.invalid/notes"
            pres.save(path)
            with ZipFile(path) as src, ZipFile(changed, "w") as out:
                for part in src.namelist():
                    data = src.read(part)
                    if part == "ppt/presentation.xml":
                        root = ET.fromstring(data)
                        order = root.find("{*}sldIdLst")
                        order[:] = list(reversed(order))
                        data = ET.tostring(root)
                    elif part == "ppt/slides/slide1.xml":
                        root = ET.fromstring(data)
                        info = root.find(".//{*}sp/{*}nvSpPr/{*}cNvPr")
                        old = info.find("{*}hlinkClick").get(f"{{{REL}}}id")
                        ET.SubElement(info, f"{{{DRAW}}}hlinkHover", {f"{{{REL}}}id": old}, tooltip="向后",
                                      action="ppaction://hlinkshowjump?jump=nextslide")
                        style = root.find(".//{*}rPr/{*}hlinkClick/..")
                        ET.SubElement(style, f"{{{DRAW}}}hlinkMouseOver", {f"{{{REL}}}id": "missing"})
                        data = ET.tostring(root)
                    out.writestr(part, data)
            destination, source = self.read(changed)["slides"]
        box, table = source["shapes"]
        click, hover = box["hyperlinks"]
        self.assertEqual((click["kind"], click["slide_number"], click["slide_id"]),
                         ("slide", 1, destination["id"]))
        self.assertEqual(click["target"], "ppt/slides/slide2.xml")
        self.assertEqual((hover["trigger"], hover["tooltip"], hover["jump"]),
                         ("hover", "向后", "nextslide"))
        self.assertEqual(hover["kind"], "action")
        self.assertEqual(hover["relationship"], click["relationship"])
        self.assertNotIn("slide_id", hover)
        self.assertNotIn("target", hover)
        runs = box["rich_text"]["paragraphs"][0]["runs"]
        self.assertNotIn("hyperlinks", runs[0])
        self.assertEqual((runs[1]["start"], runs[1]["end"]), (2, 4))
        click, hover = runs[1]["hyperlinks"]
        self.assertEqual(click["target"], "https://example.invalid/report")
        self.assertEqual(hover["warning"], "unresolved relationship")
        self.assertNotIn("target", hover)
        for body, suffix in [(table["table_rich_text"][0][0], "table"),
                             (source["notes_rich_text"], "notes")]:
            link, = body["paragraphs"][0]["runs"][0]["hyperlinks"]
            self.assertEqual(link["target"], "https://example.invalid/" + suffix)

    def test_drawing_link_without_chart(self):
        # Both the sheet and the drawing use rId1. Only the drawing's
        # relationship should be used to resolve the button.
        with TemporaryDirectory() as tmp:
            original = Path(tmp) / "base.xlsx"
            path = Path(tmp) / "button.xlsx"
            wb = Workbook()
            wb.active["A1"] = "正文"
            wb.save(original)
            package = "http://schemas.openxmlformats.org/package/2006/relationships"
            drawing = f"""<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"
                xmlns:a="{DRAW}" xmlns:r="{REL}">
                <xdr:absoluteAnchor><xdr:pos x="0" y="0"/><xdr:ext cx="90000" cy="70000"/>
                <xdr:sp><xdr:nvSpPr>
                <xdr:cNvPr id="9" name="资料">
                    <a:hlinkClick r:id="rId1" tooltip="详情"/>
                </xdr:cNvPr><xdr:cNvSpPr/></xdr:nvSpPr>
                <xdr:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></xdr:spPr>
                </xdr:sp><xdr:clientData/></xdr:absoluteAnchor></xdr:wsDr>"""
            with ZipFile(original) as src, ZipFile(path, "w") as out:
                for part in src.namelist():
                    data = src.read(part)
                    if part == "xl/worksheets/sheet1.xml":
                        drawing_ref = f'<drawing xmlns:r="{REL}" r:id="rId1"/></worksheet>'
                        data = data.replace(b"</worksheet>", drawing_ref.encode())
                    elif part == "[Content_Types].xml":
                        tag = (b'<Override PartName="/xl/drawings/drawing1.xml" '
                               b'ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/></Types>')
                        data = data.replace(b"</Types>", tag)
                    out.writestr(part, data)
                out.writestr("xl/worksheets/_rels/sheet1.xml.rels",
                             f'<Relationships xmlns="{package}"><Relationship Id="rId1" '
                             f'Type="{REL}/drawing" Target="../drawings/drawing1.xml"/></Relationships>')
                out.writestr("xl/drawings/drawing1.xml", drawing)
                out.writestr("xl/drawings/_rels/drawing1.xml.rels",
                             f'<Relationships xmlns="{package}"><Relationship Id="rId1" '
                             f'Type="{REL}/hyperlink" TargetMode="External" '
                             'Target="https://example.invalid/button"/></Relationships>')
            sheet, = self.read(path)["sheets"]
        self.assertEqual(sheet["hyperlinks"], [])
        self.assertEqual(sheet["cells"]["A1"]["value"], "正文")
        obj, = sheet["drawing_hyperlinks"]
        self.assertEqual((obj["shape_id"], obj["name"]), ("9", "资料"))
        link, = obj["hyperlinks"]
        self.assertEqual((link["target"], link["tooltip"]), ("https://example.invalid/button", "详情"))
