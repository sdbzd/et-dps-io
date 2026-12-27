"""Windows release CLI contract. Use only temporary paths and local fixtures."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib
import unittest

from openpyxl import Workbook


@unittest.skipUnless(os.getenv("NATIVE_EXE"), "native executable")
class CommandLine(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.exe = Path(os.environ["NATIVE_EXE"]).resolve()

    def invoke(self, *args, status=0):
        result = subprocess.run([self.exe, *args], capture_output=True,
                                cwd=self.root, timeout=30)
        self.assertEqual(result.returncode, status, result.stderr[:500])
        return result

    def test_version_and_help(self):
        with Path(__file__).with_name("Cargo.toml").open("rb") as fp:
            version = tomllib.load(fp)["package"]["version"]
        self.assertEqual(self.invoke("--version").stdout.decode().strip(),
                         f"et-dps-io {version}")
        help_text = self.invoke("--help").stdout.decode("utf-8")
        self.assertIn("--extract-images", help_text)
        self.assertIn("UTF-8 JSON", help_text)
        self.assertIn("退出码", help_text)
        self.assertEqual(list(self.root.iterdir()), [])

    def test_usage_errors_have_no_json(self):
        for args in [(), ("--",), ("--version", "file"), ("--extract-images",),
                     ("--extract-images", "dir"), ("--wrong",)]:
            with self.subTest(args=args):
                result = self.invoke(*args, status=2)
                self.assertEqual(result.stdout, b"")
                self.assertIn(b"--help", result.stderr)
        self.assertEqual(list(self.root.iterdir()), [])

    def test_literal_paths_and_json_lines(self):
        book = Workbook()
        book.active["A1"] = '中文𠮟\n"一"\t二'
        book.save(self.root / "--version")
        (self.root / "空 文件.dps").write_bytes(b"PK")
        result = self.invoke("--", "--version", "空 文件.dps", "--version", status=1)
        lines = result.stdout.splitlines()
        self.assertEqual(len(lines), 3)
        first, failure, last = [json.loads(line) for line in lines]
        self.assertEqual(first["file"], "--version")
        self.assertEqual(first["sheets"][0]["cells"]["A1"]["value"], book.active["A1"].value)
        self.assertEqual(failure["file"], "空 文件.dps")
        self.assertIn("error", failure)
        self.assertEqual(first, last)

    def test_oversized_input_and_export(self):
        source = self.root / "too-big.et"
        with source.open("wb") as f:
            f.truncate(64 * 1024 * 1024 + 1)
        item = json.loads(self.invoke(source, status=1).stdout)
        self.assertIn("input limit", item["error"])
        result = self.invoke("--extract-images", "new", source, status=1)
        self.assertIn("input limit", json.loads(result.stdout)["error"])
        self.assertFalse((self.root / "new").exists())

    @unittest.skipUnless(os.getenv("POI_DIR"), "public DPT sample")
    def test_no_overwrite_even_when_target_is_a_file(self):
        source = Path(os.environ["POI_DIR"]).resolve() / "case29.dpt"
        target = self.root / "existing"
        target.write_bytes(b"preserve")
        result = self.invoke("--extract-images", target, source, status=1)
        self.assertIn("new output directory", json.loads(result.stdout)["error"])
        self.assertEqual(target.read_bytes(), b"preserve")
