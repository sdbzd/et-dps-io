"""Offline, read-only content inspection. Never execute macros or formulas."""
import io
from pathlib import Path
from zipfile import ZipFile
import xlrd
from xlrd.compdoc import CompDoc
from openpyxl import load_workbook
from openpyxl.utils import get_column_letter
from pptx import Presentation
from pptx.enum.shapes import MSO_SHAPE_TYPE
from .legacy import presentation
from .charts import read_sheets


def binary_sheets(data):
    book = xlrd.open_workbook(file_contents=data, formatting_info=True,
                              ragged_rows=True, logfile=io.StringIO())
    sheets = []
    for sheet in book.sheets():
        cells = {}
        for row in range(sheet.nrows):
            for col, cell in enumerate(sheet.row(row)):
                if cell.ctype in (xlrd.XL_CELL_EMPTY, xlrd.XL_CELL_BLANK):
                    continue
                value = cell.value
                if cell.ctype == xlrd.XL_CELL_DATE:
                    value = xlrd.xldate_as_datetime(value, book.datemode).isoformat()
                elif cell.ctype == xlrd.XL_CELL_BOOLEAN:
                    value = bool(value)
                elif cell.ctype == xlrd.XL_CELL_ERROR:
                    value = xlrd.error_text_from_code.get(value, "#UNKNOWN!")
                style = book.xf_list[cell.xf_index]
                fmt = book.format_map.get(style.format_key)
                cells[f"{get_column_letter(col+1)}{row+1}"] = dict(
                    value=value, type=xlrd.sheet.ctype_text[cell.ctype],
                    style=cell.xf_index, format=fmt.format_str if fmt else None)
        merges = [f"{get_column_letter(c+1)}{a+1}:{get_column_letter(d)}{b}"
                  for a,b,c,d in sheet.merged_cells]
        sheets.append(dict(name=sheet.name, cells=cells, merges=sorted(merges),
                           state=["visible","hidden","veryHidden"][sheet.visibility]))
    return sheets


def xml_sheets(data):
    book = load_workbook(io.BytesIO(data), keep_links=False)
    result = []
    for sheet in book.worksheets:
        cells = {}
        # Avoid materializing a full grid for sparse worksheets.
        for cell in sheet._cells.values():
            v = cell.value
            if v is None:
                continue
            if hasattr(v, "isoformat"):
                v = v.isoformat()
            elif hasattr(v, "text"):
                v = v.text
            elif not isinstance(v, (str, int, float, bool)):
                raise ValueError(f"unsupported value at {cell.coordinate}")
            cells[cell.coordinate] = dict(value=v, type=cell.data_type,
                                          style=cell.style_id, format=cell.number_format)
        result.append(dict(name=sheet.title, cells=cells, state=sheet.sheet_state,
                           merges=sorted(map(str, sheet.merged_cells.ranges))))
    return result


def shapes(items):
    for obj in items:
        item = dict(name=obj.name, kind=obj.shape_type.name,
                    box=[obj.left, obj.top, obj.width, obj.height])
        if obj.has_text_frame:
            item["text"] = obj.text
        if obj.has_table:
            item["table"] = [[c.text for c in row.cells] for row in obj.table.rows]
        if obj.shape_type == MSO_SHAPE_TYPE.GROUP:
            item["children"] = list(shapes(obj.shapes))
        if obj.shape_type == MSO_SHAPE_TYPE.PICTURE:
            item["image"] = obj.image.content_type
        yield item


def xml_slides(data):
    deck = Presentation(io.BytesIO(data))
    result = []
    for slide in deck.slides:
        notes = slide.notes_slide.notes_text_frame if slide.has_notes_slide else None
        result.append(dict(id=slide.slide_id, shapes=list(shapes(slide.shapes)),
                           notes=notes.text if notes is not None else None))
    return result


def read(path):
    path = Path(path)
    if path.stat().st_size > 64 * 1024**2:
        raise ValueError("input exceeds 64 MiB")
    data = path.read_bytes()
    out = dict(scope="partial", suffix=path.suffix.lower())
    if data.startswith(bytes.fromhex("d0cf11e0a1b11ae1")):
        cfb = CompDoc(data, logfile=io.StringIO())
        names = {d.name.lower() for d in cfb.dirlist if d.etype == 2}
        if "encryptedpackage" in names:
            raise ValueError("encrypted package")
        sheet = bool(names & {"workbook", "book"})
        deck = "powerpoint document" in names
        if sheet == deck:
            raise ValueError("ambiguous or unknown CFB streams")
        if sheet:
            return dict(out, format="BIFF", sheets=read_sheets(cfb, data, binary_sheets),
                        warning="formula results only")
        return dict(out, format="PPT", **presentation(cfb))
    if data.startswith(b"PK"):
        with ZipFile(io.BytesIO(data)) as z:
            names = z.namelist()
            if len(names) != len(set(names)) or len(names) > 10000 or sum(
                    x.file_size for x in z.infolist()) > 128 * 1024**2:
                raise ValueError("duplicate parts or package limit")
            sheet = "xl/workbook.xml" in names
            deck = "ppt/presentation.xml" in names
            if sheet == deck or "[Content_Types].xml" not in names:
                raise ValueError("ambiguous or unknown package")
        if sheet:
            return dict(out, format="XLSX", sheets=xml_sheets(data))
        return dict(out, format="PPTX", slides=xml_slides(data))
    raise ValueError("unknown container")
