"""Compare BIFF hyperlinks with xlrd, including sheet-local link ownership."""
import json
import os
from pathlib import Path
import subprocess
import unittest

import xlrd
from openpyxl.utils import get_column_letter


@unittest.skipUnless(os.getenv("NATIVE_EXE") and os.getenv("POI_DIR"), "native samples")
class BiffLinks(unittest.TestCase):
    def check_book(self, name):
        exe = Path(os.environ["NATIVE_EXE"]).resolve()
        path = Path(os.environ["POI_DIR"]) / name
        result = subprocess.run([exe, path], capture_output=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stdout[:300])
        sheets = json.loads(result.stdout)["sheets"]
        book = xlrd.open_workbook(str(path))
        self.assertEqual(len(sheets), book.nsheets)
        links = {}
        for tab in sheets:
            actual = links[tab["name"]] = tab["hyperlinks"]
            self.assertNotIn("hyperlink_warnings", tab)
            expected = book.sheet_by_name(tab["name"]).hyperlink_list
            self.assertEqual(len(actual), len(expected))
            for item, src in zip(actual, expected):
                self.assertNotIn("warning", item)
                first = get_column_letter(src.fcolx + 1) + str(src.frowx + 1)
                last = get_column_letter(src.lcolx + 1) + str(src.lrowx + 1)
                self.assertEqual(item["range"], first if first == last else f"{first}:{last}")
                self.assertEqual(item.get("display"), src.desc)
                self.assertEqual(item.get("target"), src.url_or_path)
                self.assertEqual(item.get("location"), src.textmark)
                self.assertEqual(item.get("tooltip"), src.quicktip)
        return links

    def test_biff_url_suffix(self):
        first, = self.check_book("WithHyperlink.xls")["Sheet1"]
        self.assertEqual((first["range"], first["display"], first["target"]),
                         ("A5", "Foo", "http://poi.apache.org/"))
        left, right = self.check_book("WithTwoHyperLinks.xls")["Sheet1"]
        self.assertEqual(left, first)
        self.assertEqual((right["range"], right["display"], right["target"]),
                         ("B9", "Bar", "http://poi.apache.org/hssf/"))

    def test_biff_multiple_sheets(self):
        links = self.check_book("HyperlinksOnManySheets.xls")
        self.assertEqual([v["range"] for v in links["WebLinks"]], ["A5", "A9"])
        email, = links["Emails"]
        self.assertEqual((email["range"], email["target"]), ("A5", "mailto:dev@poi.apache.org"))
        internal, = links["Internal"]
        self.assertEqual((internal["range"], internal["location"]), ("A5", "WebLinks!A1"))
        self.assertNotIn("target", internal)
