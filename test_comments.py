"""Compare worksheet-scoped comments with saved BIFF and OOXML notes."""
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile

import xlrd
from openpyxl import Workbook, load_workbook
from openpyxl.comments import Comment
from openpyxl.utils import get_column_letter


@unittest.skipUnless(os.getenv("NATIVE_EXE") and os.getenv("POI_DIR"), "native samples")
class Notes(unittest.TestCase):
    def read(self, path):
        path = Path(os.environ["POI_DIR"]) / path
        result = subprocess.run([Path(os.environ["NATIVE_EXE"]).resolve(), path],
                                capture_output=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stdout[:300])
        return json.loads(result.stdout)["sheets"]

    def test_binary_notes_by_id_and_sheet(self):
        for name, count in [("DrawingAndComments.xls", 3), ("SimpleWithComments.xls", 3),
                            ("comments.xls", 3), ("FormulaEvalTestData.xls", 1),
                            ("case19.ett", 4), ("case21.ett", 8),
                            ("case26.ett", 4), ("case27.ett", 4)]:
            with self.subTest(name=name):
                sheets = self.read(name)
                book = xlrd.open_workbook(str(Path(os.environ["POI_DIR"]) / name))
                self.assertEqual(sum(len(s.get("comments", {})) for s in sheets), count)
                for sheet in sheets:
                    self.assertNotIn("comment_warnings", sheet)
                    notes = book.sheet_by_name(sheet["name"]).cell_note_map
                    expected = {get_column_letter(c + 1) + str(r + 1): (n.author, n.text)
                                for (r, c), n in notes.items()}
                    self.assertEqual({k: (v["author"], v["text"])
                                      for k, v in sheet.get("comments", {}).items()}, expected)
        drawing = self.read("DrawingAndComments.xls")[0]["comments"]
        self.assertEqual(drawing["B4"]["object_id"], 3)
        self.assertEqual(drawing["B4"]["text"], "evgeniy:\ndbgdfbtgbfdgb")
        self.assertEqual(drawing["F7"]["object_id"], 1)

    def test_binary_and_xml_notes(self):
        for base in ["SimpleWithComments", "comments"]:
            left = self.read(base + ".xls")[0]["comments"]
            right = self.read(base + ".xlsx")[0]["comments"]
            book = load_workbook(Path(os.environ["POI_DIR"]) / (base + ".xlsx"))
            self.assertEqual(set(left), set(right))
            for address, note in right.items():
                expected = book.worksheets[0][address].comment
                self.assertEqual((note["author"], note["text"]), (expected.author, expected.text))
                self.assertEqual(note["text"], left[address]["text"])
                self.assertEqual(note["rich_text"]["runs"][0]["start"], 0)
            book.close()
        notes = self.read("SimpleWithComments.xls")[0]["comments"]
        self.assertEqual([notes[c]["visible"] for c in ["B1", "B2", "B3"]], [False, False, True])

    def test_empty_cell_missing_author_and_damaged_part(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "批注.xlsx"
            wb = Workbook()
            ws = wb.active
            ws["A1"] = 4
            ws["Z42"].comment = Comment("中文𠮟\n第二行", "作者")
            wb.save(path)
            sheet = self.read(path)[0]
            self.assertNotIn("Z42", sheet["cells"])
            self.assertEqual(sheet["comments"]["Z42"]["text"], "中文𠮟\n第二行")
            self.assertEqual(sheet["comments"]["Z42"]["author"], "作者")
            for broken in [False, True]:
                modified = Path(tmp) / "partial.xlsx"
                with ZipFile(path) as src, ZipFile(modified, "w") as out:
                    for name in src.namelist():
                        data = src.read(name)
                        if name.startswith("xl/comments/") and name.endswith(".xml"):
                            data = b"<broken" if broken else data.replace(b'authorId="0"', b'authorId="99"')
                        out.writestr(name, data)
                sheet = self.read(modified)[0]
                self.assertEqual(sheet["cells"]["A1"]["value"], 4)
                self.assertEqual(sheet["comment_warnings"], 1)
                if broken:
                    self.assertIn("comment_error", sheet)
                else:
                    self.assertTrue(sheet["comments"]["Z42"]["partial"])
                    self.assertNotIn("author", sheet["comments"]["Z42"])
