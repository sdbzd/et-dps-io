"""Worksheet print settings from native BIFF8 and SpreadsheetML readers."""
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest


@unittest.skipUnless(os.getenv("NATIVE_EXE") and os.getenv("POI_DIR"), "native samples")
class PrintSettings(unittest.TestCase):
    def read(self, name, index=0):
        source = Path(os.environ["POI_DIR"]) / name
        run = subprocess.run([Path(os.environ["NATIVE_EXE"]).resolve(), source],
                             capture_output=True, timeout=30)
        self.assertEqual(run.returncode, 0, run.stdout[:300])
        return json.loads(run.stdout)["sheets"][index]["print_settings"]

    def test_wps_paper_and_printer_defaults(self):
        blank = self.read("case3.et")
        self.assertTrue(blank["printer_defaults"])
        for key in ("copies", "scale_percent", "paper_size", "orientation",
                    "horizontal_dpi", "vertical_dpi"):
            self.assertNotIn(key, blank)
        self.assertAlmostEqual(blank["margins_inches"]["footer"], 0.512)
        landscape = self.read("case17.ett")
        self.assertEqual(landscape["paper_size"], 9)
        self.assertEqual(landscape["orientation"], "landscape")
        self.assertTrue(landscape["horizontal_centered"])
        self.assertEqual(landscape["horizontal_dpi"], 600)
        portrait = self.read("case20.ett")
        self.assertEqual(portrait["orientation"], "portrait")
        self.assertEqual(portrait["scale_percent"], 68)
        self.assertEqual(portrait["margins_inches"]["bottom"], 1.0625)
        self.assertFalse(portrait["fit_to_page"])
        fitted = self.read("case26.ett")
        self.assertTrue(fitted["fit_to_page"])
        self.assertEqual([fitted["fit_to_width"], fitted["fit_to_height"]], [1, 0])

    def test_binary_area_and_breaks(self):
        area = self.read("SimpleWithPrintArea.xls")
        self.assertEqual(area["area_formula"], "'Sheet1'!$A$1:$C$5")
        self.assertEqual(self.read("case18.ett")["area_formula"],
                         "'Expense Statement'!$B$2:$M$30")
        breaks = self.read("SimpleWithPageBreaks.xls")
        self.assertEqual(breaks["row_breaks"], [
            {"id": 23, "min": 0, "max": 255, "manual": True}])
        self.assertEqual(breaks["column_breaks"], [
            {"id": 5, "min": 0, "max": 65535, "manual": True}])
        bad = self.read("case21.ett")
        self.assertTrue(bad["warnings"]["row_breaks"])
        self.assertEqual(bad["row_breaks"], [])
        self.assertEqual(bad["orientation"], "portrait")

    def test_biff_title_label(self):
        # Change only the fixed-size Lbl payload of the pinned sample. CFB
        # allocation and the BIFF sheet offsets therefore remain unchanged.
        src = (Path(os.environ["POI_DIR"]) / "SimpleWithPrintArea.xls").read_bytes()
        prefix = bytes.fromhex("18001b00 20000001 0b000000 01000000 000000")
        area = prefix + bytes.fromhex("06 3b0000 00000400 00000200")
        self.assertEqual(src.count(area), 1)
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "titles.xls"
            for coords, expected in [("00000200 0000ff00", "$1:$3"),
                                     ("0000ffff 01000200", "$B:$C")]:
                title = prefix + bytes.fromhex("07 3b0000 " + coords)
                path.write_bytes(src.replace(area, title))
                settings = self.read(path)
                self.assertEqual(settings["titles_formula"], "'Sheet1'!" + expected)
                self.assertNotIn("area_formula", settings)
            path.write_bytes(src.replace(area, prefix + bytes([7]) + area[-11:]))
            invalid = self.read(path)
            self.assertTrue(invalid["warnings"]["titles_formula"])
            self.assertNotIn("titles_formula", invalid)

    def test_header_control_codes(self):
        text = self.read("DBCSHeader.xls")
        self.assertEqual(text["odd_header"], "&Lएक&Cहोगा&Rजा")
        self.assertEqual(text["odd_footer"], "&Lजा&Cजा&Rजा")
        old = self.read("AmpersandHeader.xls")
        new = self.read("AmpersandHeader.xlsx")
        self.assertEqual(old["odd_header"], "&Cone && two &&&&")
        for key in ("odd_header", "margins_inches", "orientation"):
            self.assertEqual(old[key], new[key])
        themed = self.read("HeaderFooterComplexFormats.xlsx")
        self.assertIn("&KFF0000RedUnderlined", themed["odd_header"])
        self.assertIn('&"Tahoma,Bold"&K00B050TahomaBoldGreen', themed["odd_footer"])

    def test_xlsx_explicit_print_setup(self):
        from openpyxl import Workbook
        from openpyxl.worksheet.pagebreak import Break

        with TemporaryDirectory() as folder:
            path = Path(folder) / "print.xlsx"
            wb = Workbook()
            ws = wb.active
            ws.title = "数据"
            ws["A1"] = 1
            ws.print_area = "A1:D12"
            ws.print_title_rows = "1:2"
            ws.sheet_properties.pageSetUpPr.fitToPage = True
            ws.page_setup.orientation = "landscape"
            ws.page_setup.paperSize = ws.PAPERSIZE_A4
            ws.page_setup.fitToWidth = 2
            ws.page_setup.fitToHeight = 0
            ws.page_margins.left = 0.375
            ws.print_options.gridLines = True
            ws.HeaderFooter.differentFirst = True
            ws.firstHeader.left.text = "首页"
            ws.row_breaks.append(Break(id=9, min=3, max=10))
            wb.save(path)
            result = self.read(path)
        self.assertIn("$A$1:$D$12", result["area_formula"])
        self.assertIn("$1:$2", result["titles_formula"])
        self.assertTrue(result["fit_to_page"])
        self.assertEqual(result["orientation"], "landscape")
        self.assertEqual(result["paper_size"], 9)
        self.assertEqual(result["fit_to_width"], 2)
        self.assertEqual(result["fit_to_height"], 0)
        self.assertAlmostEqual(result["margins_inches"]["left"], 0.375)
        self.assertTrue(result["grid_lines"])
        self.assertTrue(result["different_first"])
        self.assertEqual(result["first_header"], "&L首页")
        self.assertEqual(result["row_breaks"], [
            {"id": 9, "min": 3, "max": 10, "manual": True}])
