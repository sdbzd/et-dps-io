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


def presentation(cfb):
    data = memoryview(cfb.get_named_stream("PowerPoint Document"))
    objects, root = directory(data, cfb.get_named_stream("Current User"))
    document = record(data, objects[root], 1000)[2]
    pages, masters, notes = [], [], {}
    size = None
    seen = set()
    for flags, kind, body in children(document):
        if kind == 1001:
            size = list(unpack_from("<ii", body))
        group = flags >> 4
        if kind != 4080 or group > 2:
            continue
        page = None
        for _, tag, payload in children(body):
            if tag == 1011:
                ref, = unpack_from("<I", payload)
                sid, = unpack_from("<I", payload, 12)
                if (group, sid) in seen:
                    raise ValueError("duplicate slide ID")
                seen.add((group, sid))
                _, typ, slide, _ = record(data, objects[ref])
                if typ not in ((1006,), (1016, 1006), (1008,))[group]:
                    raise ValueError("unexpected slide container")
                page = dict(id=sid, outline=[], drawing=list(text_atoms(slide)))
                if group == 2:
                    atom = next(b for _, t, b in children(slide) if t == 1009)
                    notes[sid] = (unpack_from("<I", atom)[0], page)
                else:
                    atom = next(b for _, t, b in children(slide) if t == 1007)
                    page["layout"], = unpack_from("<I", atom)
                    page["master_id"], page["notes_id"] = unpack_from("<II", atom, 12)
                    (pages if group == 0 else masters).append(page)
            elif tag in (4000, 4008) and page is not None:
                page["outline"].append(bytes(payload).decode(
                    "utf-16le" if tag == 4000 else "latin1"))
    if size is None:
        raise ValueError("missing document atom")
    for page in pages:
        page["notes"] = []
        if page["notes_id"]:
            owner, note = notes[page["notes_id"]]
            if owner != page["id"]:
                raise ValueError("mismatched notes slide")
            page["notes"] = note["outline"] + note["drawing"]
    return dict(slides=pages, masters=masters, size_master_units=size)


def slides(cfb):
    return presentation(cfb)["slides"]
