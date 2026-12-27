"""Read-only checks of rich text, references and formulas in the Windows CLI."""
import json
import os
from pathlib import Path
import subprocess
import unittest


@unittest.skipUnless(os.getenv("NATIVE_EXE") and os.getenv("POI_DIR"),"native samples")
class Rich(unittest.TestCase):
    def read(self,name):
        exe=Path(os.environ["NATIVE_EXE"]).resolve()
        result=subprocess.run([exe,Path(os.environ["POI_DIR"])/name],capture_output=True,timeout=30)
        self.assertEqual(result.returncode,0,result.stdout[:300])
        return json.loads(result.stdout)

    def test_dps_runs(self):
        doc=self.read("case30.dps")
        self.assertEqual(doc["fonts"]["9"]["name"],"微软雅黑")
        blocks=[b for page in doc["slides"] for shape in page["shapes"] for b in shape.get("text_blocks",[])]
        self.assertEqual(len(blocks),153)
        self.assertEqual(sum(bool(b["text"]) for b in blocks),49)
        for b in blocks:
            self.assertNotIn("style_warning",b,b.get("text")[:16])
            for key in ["paragraph_runs","character_runs"]:
                runs=b[key]
                self.assertTrue(runs[-1]["terminal"])
                self.assertEqual(runs[-1]["end"],len(b["text"].encode("utf-16-le"))//2)
                self.assertEqual(runs[0]["start"],0)
                for x,y in zip(runs,runs[1:]):
                    self.assertEqual(x["end"],y["start"])
        run=next(b for b in blocks if b["text"]=="机架式服务器")["character_runs"][0]
        self.assertEqual((run["font"],run["size_pt"],run["shadow"]),(9,24,True))

    def test_utf16_offsets(self):
        items=self.read("bug55902-mixedFontChineseCharacters.ppt")["slides"][0]["shapes"]
        shape=next(s for s in items if s.get("text")=="𠮟Mix")
        block,=shape["text_blocks"]
        self.assertEqual([(r["start"],r["end"]) for r in block["character_runs"]],[(0,2),(2,5)])

    def test_outline_styles(self):
        doc=self.read("Single_Coloured_Page_With_Fonts_and_Alignments.ppt")
        page=doc["slides"][0]
        title,subtitle=page["outline_blocks"]
        by_index={s["outline_index"]:s for s in page["shapes"] if "outline_index" in s}
        self.assertEqual(by_index[0]["text"],title["text"])
        self.assertEqual(by_index[1]["text"],subtitle["text"])
        self.assertEqual(title["paragraph_runs"][0]["alignment"],2)
        a,b,c,d,last=subtitle["character_runs"]
        self.assertTrue(a["bold"])
        self.assertTrue(b["italic"])
        self.assertEqual(b["color"],{"scheme":5})
        self.assertEqual(c["color"],{"rgb":"FF3300"})
        self.assertEqual(doc["fonts"][str(d["font"])]["name"],"Times New Roman")
        self.assertTrue(d["underline"])
        self.assertEqual(d["size_pt"],24)
        self.assertEqual(last["start"],last["end"])

    def test_bullet(self):
        page=self.read("bullets.ppt")["slides"][1]
        block=next(b for s in page["shapes"] for b in s.get("text_blocks",[]) if "user-defined" in b["text"])
        p=block["paragraph_runs"][0]
        self.assertTrue(p["bullet"])
        self.assertEqual(p["bullet_char"],"☺")

    def test_sheet_span(self):
        left=self.read("FormulaSheetRange.xls")["sheets"][0]["cells"]
        right=self.read("FormulaSheetRange.xlsx")["sheets"][0]["cells"]
        for addr,expected in {"D11":"=SUM(Sheet2:Sheet5!A11)","D12":"=SUM(Sheet2:Sheet5!A12:C12)"}.items():
            self.assertEqual(left[addr]["formula"],expected)
            self.assertEqual(left[addr]["formula"],right[addr]["formula"])
            ref,=left[addr]["formula_info"]["sheet_references"]
            self.assertEqual([ref["first"],ref["last"],ref["external"]],["Sheet2","Sheet5",False])

    def test_external_refs(self):
        sheet=self.read("FormulaRefs.xls")["sheets"][0]["cells"]
        self.assertEqual(sheet["B2"]["formula"],"=B1")
        self.assertEqual(sheet["B3"]["formula"],"=Sheet1!B1")
        self.assertEqual(sheet["B4"]["formula"],"='[Formulas2.xls]Sheet1'!B2")
        self.assertEqual(sheet["B5"]["formula"],"='[FormulaRefs.xls]Sheet1'!B1")
        for row in [4,5]:
            ref,=sheet[f"B{row}"]["formula_info"]["sheet_references"]
            self.assertTrue(ref["external"])
        self.assertFalse(sheet["B3"]["formula_info"]["sheet_references"][0]["external"])

    def test_formula_reference_preservation(self):
        cells=self.read("3dFormulas.xls")["sheets"][0]["cells"]
        self.assertEqual(cells["A5"]["formula"],"='S2'!A1")
        self.assertEqual(cells["A7"]["formula"],"=SUM('Sh3'!A1:A4)")
        named=self.read("case20.ett")["sheets"][1]["cells"]["B10"]
        self.assertEqual(named["formula"],"=OFFSET('sales analysis (1)'!$O$4,6*(ROW()-5),0)")
        self.assertEqual(named["formula_info"]["sheet_references"][0]["first"],"sales analysis (1)")
        self.assertEqual(self.read("IfFormulaTest.xls")["sheets"][0]["cells"]["A4"]["formula"],
                         '=IF(A3=A1,"A1","A2")')

    def test_same_text_distinct_fonts(self):
        doc=self.read("duprich2.xls")
        self.assertNotIn("rich_text_warning",doc)
        cells=doc["sheets"][0]["cells"]
        a,b=cells["A1"],cells["A5"]
        self.assertEqual(a["value"],b["value"])
        self.assertEqual(a["value"],"Testing")
        self.assertNotEqual(a["rich_string"],b["rich_string"])
        def spans(c):
            data=doc["rich_strings"][str(c["rich_string"])]
            return [(r["start"],r["end"],r["font"]) for r in data["runs"]]
        self.assertEqual(spans(a),[(4,6,5),(6,7,0)])
        self.assertEqual(spans(b),[(3,7,0)])

    def test_highlight_and_table(self):
        slide=self.read("text-highlight.pptx")["slides"][0]
        runs=[s["rich_text"]["paragraphs"][0]["runs"][0] for s in slide["shapes"] if s.get("text")]
        self.assertEqual(runs[0]["style"]["highlight"]["srgbClr"]["val"],"FF0000")
        self.assertEqual(runs[1]["style"]["highlight"]["schemeClr"]["val"],"accent4")
        doc=self.read("table-with-different-font-colors.pptx")
        table=next(s for s in doc["slides"][0]["shapes"] if "table" in s)
        rich=table["table_rich_text"]
        for row,items in enumerate(table["table"]):
            for col,text in enumerate(items):
                if text=="Text 3":
                    run=rich[row][col]["paragraphs"][0]["runs"][0]
                    self.assertEqual(run["text"],text)
                    self.assertEqual(run["style"]["solidFill"]["srgbClr"]["val"],"00B050")
                    return
        self.fail("missing table text")

    def test_inline_and_shared_strings(self):
        from openpyxl import Workbook
        from tempfile import TemporaryDirectory
        from zipfile import ZipFile
        from xml.etree import ElementTree as ET
        main="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
        content='<r><rPr><b/><color rgb="FF224488"/></rPr><t>字𠮟</t></r><r><t>ABC</t></r>'
        with TemporaryDirectory() as tmp:
            root=Path(tmp)
            book=Workbook()
            book.active.append(["replace","replace"])
            book.save(root/"data.xlsx")
            with ZipFile(root/"data.xlsx") as src,ZipFile(root/"rich.xlsx","w") as out:
                for path in src.namelist():
                    data=src.read(path)
                    if path=="xl/worksheets/sheet1.xml":
                        x=ET.fromstring(data)
                        a,b=x.findall(".//{*}c")
                        a.clear()
                        a.attrib.update(r="A1",t="inlineStr")
                        a.append(ET.fromstring(f'<is xmlns="{main}">{content}</is>'))
                        b.clear()
                        b.attrib.update(r="B1",t="s")
                        ET.SubElement(b,"{"+main+"}v").text="0"
                        data=ET.tostring(x)
                    elif path=="xl/_rels/workbook.xml.rels":
                        rel=b'<Relationship Id="rIdRich" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>'
                        data=data.replace(b"</Relationships>",rel+b"</Relationships>")
                    elif path=="[Content_Types].xml":
                        typ=b'<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>'
                        data=data.replace(b"</Types>",typ+b"</Types>")
                    out.writestr(path,data)
                out.writestr("xl/sharedStrings.xml",f'<sst xmlns="{main}" count="1" uniqueCount="1"><si>{content}</si></sst>')
            doc=self.read(root/"rich.xlsx")
            cells=doc["sheets"][0]["cells"]
            self.assertEqual(cells["A1"]["value"],"字𠮟ABC")
            self.assertEqual(cells["B1"]["value"],cells["A1"]["value"])
            self.assertEqual(cells["B1"]["rich_string"],0)
            data=cells["A1"]["rich_text"]
            self.assertEqual(data,doc["rich_strings"]["0"])
            self.assertEqual([r["start"] for r in data["runs"]],[0,3])
            self.assertIn("b",data["runs"][0]["style"])
