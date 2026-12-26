"""Read the current slide chain, including incremental saves (MS-PPT)."""
from struct import unpack_from


def record(data, pos, expected=None):
    if pos + 8 > len(data):
        raise ValueError("truncated record header")
    flags, kind, size = unpack_from("<HHI", data, pos)
    end = pos + 8 + size
    if end > len(data) or (expected is not None and kind != expected):
        raise ValueError(f"invalid record {kind} at {pos}")
    return flags, kind, data[pos+8:end], end


def children(data):
    pos = 0
    while pos < len(data):
        flags, kind, body, pos = record(data, pos)
        yield flags, kind, body


def text_atoms(data, depth=0):
    if depth > 40:
        raise ValueError("nesting limit")
    for flags, kind, body in children(data):
        if kind in (4000, 4008):
            yield bytes(body).decode("utf-16le" if kind == 4000 else "latin1")
        elif flags & 15 == 15 or kind == 0xf00d:  # OfficeArtClientTextbox
            yield from text_atoms(body, depth+1)


def directory(data, current):
    user = record(current, 0, 4086)[2]
    token, pos = unpack_from("<II", user, 4)
    if token != 0xe391c05f:
        raise ValueError("encrypted or unknown Current User")
    objects, seen = {}, set()
    root = None
    while True:
        if pos in seen or len(seen) >= 4096:
            raise ValueError("invalid edit chain")
        seen.add(pos)
        edit = record(data, pos, 4085)[2]
        prev, offset, doc = unpack_from("<III", edit, 8)
        if root is None:
            root = doc
        entries = record(data, offset, 6002)[2]
        i = 0
        while i < len(entries):
            word, = unpack_from("<I", entries, i)
            i += 4
            for j in range(word >> 20):
                objects.setdefault((word & 0xfffff)+j, unpack_from("<I", entries, i)[0])
                i += 4
        if prev == 0:
            return objects, root
        pos = prev


def slides(cfb):
    data = memoryview(cfb.get_named_stream("PowerPoint Document"))
    objects, root = directory(data, cfb.get_named_stream("Current User"))
    document = record(data, objects[root], 1000)[2]
    pages = []
    for flags, kind, body in children(document):
        if kind != 4080 or flags >> 4 != 0:
            continue
        page = None
        for _, tag, payload in children(body):
            if tag == 1011:
                ref, = unpack_from("<I", payload)
                slide = record(data, objects[ref], 1006)[2]
                page = dict(id=unpack_from("<I", payload, 12)[0],
                            outline=[], drawing=list(text_atoms(slide)))
                pages.append(page)
            elif tag in (4000, 4008) and page is not None:
                page["outline"].append(bytes(payload).decode(
                    "utf-16le" if tag == 4000 else "latin1"))
    return pages
