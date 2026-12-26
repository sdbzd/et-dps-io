"""Inspect BIFF8 chart substreams without treating cache points as cells."""
from struct import unpack_from

TYPES = {0x1017: "bar", 0x1018: "line", 0x1019: "pie", 0x101A: "area",
         0x101B: "scatter", 0x103E: "radar", 0x103F: "surface", 0x1040: "radar_filled"}


def records(data, start):
    pos = start
    while pos + 4 <= len(data):
        tag, length = unpack_from("<HH", data, pos)
        end = pos + 4 + length
        if end > len(data):
            raise ValueError("truncated BIFF record")
        yield pos, tag, data[pos+4:end]
        pos = end
    raise ValueError("missing BIFF EOF")


def scan_sheet(data, offset):
    charts = []
    depth = 0
    active = None
    for pos, tag, body in records(data, offset):
        if tag == 0x809:
            depth += 1
            if unpack_from("<H", body, 2)[0] == 0x20:
                active = depth
                cache = 0
                charts.append(dict(types=[], series=0, numbers=[]))
        elif tag == 10:
            if depth == active:
                active = None
            depth -= 1
            if depth == 0:
                return charts
        elif active is not None:
            chart = charts[-1]
            if tag in TYPES:
                chart["types"].append(TYPES[tag])
            elif tag == 0x1003:
                chart["series"] += 1
            elif tag == 0x1065:
                cache, = unpack_from("<H", body)
            elif tag == 0x203:
                row, col, value = unpack_from("<HH2xd", body)
                chart["numbers"].append([cache, row, col, value])


def read_sheets(cfb, original, loader):
    data = cfb.get_named_stream("Workbook") or cfb.get_named_stream("Book")
    if data[:6] != bytes.fromhex("090810000006"):
        return loader(original)
    fixed = bytearray(data)
    info = []
    seen = set()
    for pos, tag, body in records(data, 0):
        if tag == 10:
            break
        if tag == 0x2F:
            raise ValueError("encrypted BIFF workbook")
        if tag != 0x85:
            continue
        offset, state, declared, length, flags = unpack_from("<IBBBB", body)
        if offset in seen:
            raise ValueError("duplicate sheet offset")
        seen.add(offset)
        width = 2 if flags & 1 else 1
        name = body[8:8+width*length].decode("utf-16le" if width == 2 else "latin1")
        if data[offset:offset+2] != b"\x09\x08":
            raise ValueError("missing BIFF8 sheet BOF")
        typ, = unpack_from("<H", data, offset+6)
        charts = scan_sheet(data, offset)
        if typ == 0x20:
            # Only fix a private copy. xlrd skips actual chart sheets.
            fixed[pos+9] = 2
            info.append(dict(name=name, state=["visible","hidden","veryHidden"][state & 3],
                             kind="ChartSheet", charts=charts))
        elif declared == 0:
            info.append(dict(name=name, kind="WorkSheet", charts=charts))
    regular = {s["name"]:s for s in loader(bytes(fixed) if fixed != data else original)}
    for page in info:
        if page["kind"] == "WorkSheet":
            page.update(regular.pop(page["name"]))
    if regular:
        raise ValueError("unmapped worksheet")
    return info
