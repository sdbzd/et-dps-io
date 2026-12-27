"""Check presentation comments against their own slide and author tables."""
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from xml.etree import ElementTree as ET
from zipfile import ZipFile


@unittest.skipUnless(os.getenv("NATIVE_EXE") and os.getenv("POI_DIR"), "native samples")
class SlideComments(unittest.TestCase):
    def read(self, path):
        result = subprocess.run([Path(os.environ["NATIVE_EXE"]).resolve(),
                                 Path(os.environ["POI_DIR"]) / path],
                                capture_output=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stdout[:300])
        return json.loads(result.stdout)["slides"]

    def test_binary_pp10_comment(self):
        page, = self.read("WithComments.ppt")
        item, = page["comments"]
        self.assertEqual(item["format"], "binary")
        self.assertEqual(item["author"], "Administrator")
        self.assertEqual(item["initials"], "A")
        self.assertEqual(item["index"], 1)
        self.assertEqual(item["created"], "2008-08-04T23:27:14.875")
        self.assertEqual(item["position"], [10, 10])
        self.assertEqual(item["text"], "This is a test comment\r\n\r\nIt is on the first, only slide")
        self.assertNotIn(item["text"], page["drawing"])

    def test_classic_ownership(self):
        first, second, *others = self.read("45545_Comment.pptx")
        a, = first["comments"]
        b, = second["comments"]
        self.assertFalse(any(page["comments"] for page in others))
        self.assertEqual((a["author"], b["author"]), ("XPVMWARE01", "XPVMWARE01"))
        self.assertEqual((a["index"], a["text"], a["position"]), (1, "testdoc", [3472, 1558]))
        self.assertEqual((b["index"], b["text"], b["position"]), (2, "test phrase", [2718, 1679]))
        self.assertEqual(b["created"], "2007-10-23T09:17:10.968")

    def test_separate_thread_authors_and_missing_classic_parts(self):
        modern = "http://schemas.microsoft.com/office/powerpoint/2018/8/main"
        rels = "http://schemas.microsoft.com/office/2018/10/relationships"
        rel_id = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
        drawing = "http://schemas.openxmlformats.org/drawingml/2006/main"
        package = "{http://schemas.openxmlformats.org/package/2006/relationships}"
        user = "{00000000-0000-0000-0000-000000000001}"
        with TemporaryDirectory() as temp:
            path = Path(temp) / "threads.pptx"
            sample = Path(os.environ["POI_DIR"]) / "45545_Comment.pptx"
            with ZipFile(sample) as src, ZipFile(path, "w") as dest:
                for name in src.namelist():
                    if name in ("ppt/commentAuthors.xml", "ppt/comments/comment1.xml"):
                        continue
                    data = src.read(name)
                    if name in ("ppt/_rels/presentation.xml.rels", "ppt/slides/_rels/slide1.xml.rels"):
                        root = ET.fromstring(data)
                        kind, target = (("authors", "authors.xml") if "presentation" in name
                                        else ("comments", "../comments/thread.xml"))
                        ET.SubElement(root, package + "Relationship", Id="rThread",
                                      Type=f"{rels}/{kind}", Target=target)
                        data = ET.tostring(root)
                    elif name == "ppt/slides/slide1.xml":
                        root = ET.fromstring(data)
                        ET.SubElement(root, f"{{{modern}}}commentRel", {f"{{{rel_id}}}id": "rThread"})
                        data = ET.tostring(root)
                    dest.writestr(name, data)
                dest.writestr("ppt/authors.xml",
                              f'<authorLst xmlns="{modern}"><author id="{user}" name="甲" '
                              'initials="甲" userId="private" providerId="local"/></authorLst>')
                dest.writestr("ppt/comments/thread.xml", f"""
                  <cmLst xmlns="{modern}" xmlns:a="{drawing}">
                    <cm id="one" authorId="{user}" status="resolved" created="2025-11-10T10:33:20Z">
                      <unknownAnchor/><pos x="-1" y="23"/>
                      <replyLst>
                        <reply id="two" authorId="missing" created="2025-11-10T10:35:21Z">
                          <txBody><a:p><a:r><a:t>收到</a:t></a:r></a:p></txBody>
                        </reply>
                      </replyLst>
                      <txBody><a:p><a:r><a:t>中文</a:t></a:r><a:br/><a:r><a:t>𠮟</a:t></a:r></a:p></txBody>
                    </cm>
                  </cmLst>""")
            first, second, *_ = self.read(path)
        self.assertIn("unreadable legacy comments", first["comment_warnings"])
        thread, = first["comments"]
        self.assertEqual(thread["format"], "modern")
        self.assertEqual(thread["author"], "甲")
        self.assertNotIn("private", json.dumps(thread))
        self.assertEqual((thread["text"], thread["status"]), ("中文\v𠮟", "resolved"))
        reply, = thread["replies"]
        self.assertEqual(reply["text"], "收到")
        self.assertTrue(reply["unresolved_author"])
        classic, = second["comments"]
        self.assertEqual(classic["text"], "test phrase")
        self.assertTrue(classic["unresolved_author"])
