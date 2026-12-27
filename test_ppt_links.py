"""Inspect binary text, outline and speaker-note hyperlink actions offline."""
import json
import os
from pathlib import Path
import subprocess
import unittest


@unittest.skipUnless(os.getenv("NATIVE_EXE") and os.getenv("POI_DIR"), "native samples")
class PresentationLinks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        exe = Path(os.environ["NATIVE_EXE"]).resolve()
        sample = Path(os.environ["POI_DIR"]) / "WithLinks.ppt"
        result = subprocess.run([exe, sample], capture_output=True, timeout=30, check=True)
        cls.doc = json.loads(result.stdout)

    def test_destinations_and_outline(self):
        self.assertEqual(self.doc["hyperlink_warnings"], 0)
        targets = self.doc["hyperlinks"]
        self.assertEqual(len(targets), 4)
        self.assertEqual(targets["1"]["target"], "http://jakarta.apache.org/poi/")
        self.assertEqual(targets["2"]["target"], "http://slashdot.org/")
        self.assertEqual(targets["3"]["display"], "Open Jakarta POI HSSF module test  ")
        self.assertEqual(targets["3"]["target"], "http://jakarta.apache.org/poi/hssf/")
        first, second = self.doc["slides"]
        shape, = [s for s in first["shapes"] if s.get("outline_index") == 1]
        body = first["outline_blocks"][shape["outline_index"]]
        self.assertEqual(shape["text"], body["text"])
        self.assertEqual([(h["id"], h["start"], h["end"]) for h in body["hyperlinks"]],
                         [(1, 25, 56), (2, 57, 78)])
        for h in body["hyperlinks"]:
            self.assertEqual((h["trigger"], h["action"], h["link_type"]), ("click", "hyperlink", 8))
            self.assertEqual(body["text"][h["start"]:h["end"]].rstrip("\r"),
                             targets[str(h["id"])]["target"])
        subtitle = second["outline_blocks"][1]
        h, = subtitle["hyperlinks"]
        self.assertEqual((h["id"], h["start"], h["end"], h["terminal"]), (3, 21, 33, True))
        self.assertEqual(subtitle["text"][h["start"]:h["end"]], "Jakarta HSSF")

    def test_notes_link_stays_on_its_own_slide(self):
        first, second = self.doc["slides"]
        self.assertNotIn("notes_hyperlinks", second)
        note, = first["notes_hyperlinks"]
        self.assertEqual(note["shape_id"], 5122)
        self.assertIn(note["text"], first["notes"])
        h, = note["hyperlinks"]
        self.assertEqual((h["id"], h["start"], h["end"]), (4, 26, 58))
        self.assertEqual(self.doc["hyperlinks"]["4"]["target"], "http://jakarta.apache.org/hslf/")
        self.assertEqual(note["text"][h["start"]:h["end"]].rstrip("\r"),
                         self.doc["hyperlinks"]["4"]["target"])
