"""Assemble and exercise only the release executable and its user documentation."""
from hashlib import sha256
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-pc-windows-msvc"
EXE = "et-dps-io.exe"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def smoke(dist, version):
    # Use a real copy with a fresh cwd. Hide developer tools and any Office binaries
    # from PATH and check a complete batch of native and OOXML files.
    names = {
        "case3.et": "表格 一.et",
        "case18.ett": "表格模板.ett",
        "case30.dps": "演示 𠮟.dps",
        "case29.dpt": "演示模板.dpt",
        "SimpleWithComments.xls": "批注.xls",
        "SimpleWithComments.xlsx": "批注.xlsx",
        "WithComments.ppt": "批注.ppt",
        "45545_Comment.pptx": "批注.pptx",
    }
    with tempfile.TemporaryDirectory() as tmp:
        stage = Path(tmp) / "便携目录 含空格"
        stage.mkdir()
        exe = stage / EXE
        shutil.copyfile(dist / EXE, exe)
        require(digest(exe) == digest(dist / EXE), "standalone binary checksum mismatch")
        env = dict(os.environ, PATH=str(Path(os.environ["SystemRoot"]) / "System32"))

        def invoke(*args, status=0):
            run = subprocess.run([exe, *args], cwd=stage, env=env, capture_output=True, timeout=90)
            require(run.returncode == status, (run.returncode, run.stderr[:300]))
            return run.stdout

        require(invoke("--version").decode().strip() == f"et-dps-io {version}", "wrong version")
        require("--extract-images" in invoke("--help").decode(), "missing help")
        require(list(stage.iterdir()) == [exe], "expected a standalone executable")
        from fetch_cases import sources
        from test_read import fixtures
        inputs = Path(tmp) / "只读 样本"
        inputs.mkdir()
        fixtures(inputs)
        for name, expected, _ in sources():
            path = inputs / names.get(name, name)
            require(not path.exists(), f"duplicate fixture {path.name}")
            shutil.copyfile(ROOT / "poi-cases" / name, path)
            require(digest(path) == expected, f"modified fixture {name}")
        formats = {"et": "BIFF", "ett": "BIFF", "xls": "BIFF", "xlsx": "XLSX",
                   "dps": "PPT", "dpt": "PPT", "ppt": "PPT", "pptx": "PPTX"}
        paths = sorted(inputs.iterdir())
        require(len(paths) >= 101 and {p.suffix[1:] for p in paths} == formats.keys(), "incomplete corpus")
        input_hashes = {p.name: digest(p) for p in paths}
        before = {p.name: digest(p) for p in stage.iterdir()}
        lines = invoke(*paths).splitlines()
        for path, line in zip(paths, lines, strict=True):
            doc = json.loads(line)
            local, fmt = str(path), formats[path.suffix[1:]]
            require(doc["file"] == local and doc["format"] == fmt, local)
            require(doc["scope"] == "partial" and "error" not in doc, local)
            if fmt in ("BIFF", "XLSX"):
                require(doc["sheets"], local)
            else:
                require(doc["slides"] or doc["masters"], local)
        require({p.name: digest(p) for p in stage.iterdir()} == before, "unexpected writes")
        require({p.name: digest(p) for p in inputs.iterdir()} == input_hashes, "changed input files")
        print(f"Standalone EXE: {len(paths)} documents in order, all input hashes unchanged")
        # Missing and truncated inputs must not suppress the good file after them.
        (stage / "损坏.et").write_bytes(b"PK")
        results = invoke("不存在.dps", "损坏.et", inputs / names["case3.et"], status=1).splitlines()
        bad1, bad2, good = map(json.loads, results)
        require("error" in bad1 and "error" in bad2 and good["format"] == "BIFF", "batch isolation")
        output = json.loads(invoke("--extract-images", "导出图片", inputs / names["case30.dps"]))
        require(output["exported"] == 122, "incomplete image extraction")
        manifest = stage / "导出图片" / "manifest.json"
        saved = digest(manifest)
        invoke("--extract-images", "导出图片", inputs / names["case30.dps"], status=1)
        require(digest(manifest) == saved, "overwrote previous export")
        print("Portable smoke passed: 8 formats, Unicode paths, 2 bad inputs, 122 images, no overwrite")


def imports(source):
    # Check the final PE, not just the linker flags. GitHub runners have
    # the Visual C++ redistributable installed, unlike a clean desktop.
    finder = (Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio" /
              "Installer" / "vswhere.exe")
    lines = subprocess.check_output([
        finder, "-latest", "-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
        "-find", "VC/Tools/MSVC/*/bin/Hostx64/x64/dumpbin.exe", "-utf8"
    ]).decode("utf-8-sig").splitlines()
    require(lines, "Visual Studio dumpbin was not found")
    report = subprocess.check_output([lines[0], "/nologo", "/dependents", source])
    names = sorted({s.lower() for s in re.findall(r"(?im)^\s*([a-z0-9_.-]+\.dll)\s*$",
                                                     report.decode("ascii", "replace"))})
    require("kernel32.dll" in names, "unrecognized PE imports")
    require(not any(s.startswith(("vcruntime", "msvcp", "concrt", "api-ms-win-crt-")) for s in names),
            ("dynamic Visual C++ runtime dependency", names))
    print("Windows imports:", ", ".join(names))
    return names


def main():
    require(os.name == "nt", "Windows package requires a Windows host")
    os.chdir(ROOT)
    version = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    source = Path(os.environ["NATIVE_EXE"])
    data = source.read_bytes()
    off = int.from_bytes(data[60:64], "little")
    require(data[:2] == b"MZ" and data[off:off+6] == b"PE\0\0\x64\x86", "expected a Windows AMD64 binary")
    dist = ROOT / "dist"
    dist.mkdir()
    for file in (source, Path("README.md"), Path("RELEASE.md")):
        shutil.copyfile(file, dist / file.name)
    notices(dist / "THIRD-PARTY.txt")
    require(digest(source) == digest(dist / EXE), "tested executable changed")
    info = {"version": version, "target": TARGET, "imports": imports(source), "commit": os.environ["GITHUB_SHA"],
            "run_id": os.environ["GITHUB_RUN_ID"], "sha256": digest(source),
            "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip()}
    (dist / "BUILD.json").write_text(json.dumps(info, indent=2) + "\n", encoding="utf-8")
    checksums = "".join(f"{digest(p)}  {p.name}\n" for p in sorted(dist.iterdir()))
    (dist / "SHA256SUMS.txt").write_text(checksums, encoding="ascii", newline="\n")
    smoke(dist, version)
    print(EXE, len(data), "bytes", digest(source))
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"name=et-dps-io-{version}-windows-x64", file=output)


def notices(destination):
    """Ship the upstream texts for the target build, including build dependencies."""
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET]))
    blocks = {}
    index = ["Third-party components used in the Windows build", ""]
    count = 0
    for pkg in sorted(metadata["packages"], key=lambda t: (t["name"], t["version"])):
        if pkg["id"] == metadata["resolve"]["root"]:
            continue
        folder = Path(pkg["manifest_path"]).parent
        files = sorted(p for p in folder.iterdir() if p.is_file() and
                       p.name.lower().startswith(("license", "licence", "copying", "notice", "copyright")))
        name = f'{pkg["name"]} {pkg["version"]}'
        require(files, f"missing license text for {name}")
        index.append(f'{name}   {pkg["license"] or pkg["license_file"]}')
        for path in files:
            body = path.read_text(encoding="utf-8-sig").strip()
            require(body, f"empty notice for {name}")
            number = blocks.setdefault(body, len(blocks) + 1)
            index.append(f"  [{number}] {path.name}")
        count += 1
    require(count > 0, "empty component inventory")
    for body, number in blocks.items():
        index.extend(["", f"----- [{number}] -----", body])
    destination.write_text("\n".join(index) + "\n", encoding="utf-8")
    print("Third-party inventory:", count, "components and", len(blocks), "distinct notices")


if __name__ == "__main__":
    main()
