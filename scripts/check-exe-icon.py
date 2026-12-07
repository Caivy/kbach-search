"""Check that an exe's main icon (the lowest-id RT_GROUP_ICON) is the given .ico, image for image.

    python scripts/check-exe-icon.py <exe> <ico>
"""
import struct
import sys

RT_ICON, RT_GROUP_ICON = 3, 14


def resources(pe):
    """{(type, id): bytes} for numeric resources, first language of each."""
    lfanew = struct.unpack_from("<I", pe, 0x3C)[0]
    sections, opt_size = struct.unpack_from("<H12xH", pe, lfanew + 6)
    opt = lfanew + 24
    dirs = opt + (112 if struct.unpack_from("<H", pe, opt)[0] == 0x20B else 96)
    rsrc_rva, _ = struct.unpack_from("<II", pe, dirs + 2 * 8)
    if not rsrc_rva:
        return {}
    # Section header: virtual size, virtual address, raw size, raw offset after the 8-byte name.
    table = [struct.unpack_from("<8xIIII", pe, opt + opt_size + 40 * i) for i in range(sections)]

    def offset(rva):
        for virtual_size, va, raw_size, raw in table:
            if va <= rva < va + max(virtual_size, raw_size):
                return raw + rva - va
        raise ValueError(f"rva {rva:#x} is in no section")

    base = offset(rsrc_rva)

    def entries(at):
        named, ids = struct.unpack_from("<12xHH", pe, base + at)
        for i in range(named + ids):
            name, target = struct.unpack_from("<II", pe, base + at + 16 + 8 * i)
            yield name, target

    found = {}
    for kind, kind_dir in entries(0):
        if kind & 0x80000000 or not kind_dir & 0x80000000:
            continue
        for rid, lang_dir in entries(kind_dir & 0x7FFFFFFF):
            if rid & 0x80000000 or not lang_dir & 0x80000000:
                continue
            _, leaf = next(entries(lang_dir & 0x7FFFFFFF))
            rva, size = struct.unpack_from("<II", pe, base + leaf)
            found[(kind, rid)] = pe[offset(rva):offset(rva) + size]
    return found


def main(exe, ico_path):
    res = resources(open(exe, "rb").read())
    ico = open(ico_path, "rb").read()
    groups = sorted(rid for kind, rid in res if kind == RT_GROUP_ICON)
    if not groups:
        sys.exit(f"{exe}: no icon resource")
    group = res[(RT_GROUP_ICON, groups[0])]
    count = struct.unpack_from("<H", group, 4)[0]
    if count != struct.unpack_from("<H", ico, 4)[0]:
        sys.exit(f"{exe}: icon has {count} images, {ico_path} has {struct.unpack_from('<H', ico, 4)[0]}")
    for n in range(count):
        g, e = 6 + 14 * n, 6 + 16 * n
        size, at = struct.unpack_from("<II", ico, e + 8)
        icon_id = struct.unpack_from("<H", group, g + 12)[0]
        if group[g:g + 12] != ico[e:e + 12] or res.get((RT_ICON, icon_id)) != ico[at:at + size]:
            sys.exit(f"{exe}: icon image {n} ({ico[e] or 256}px) differs from {ico_path}")
    print(f"{exe}: icon matches {ico_path} ({count} images)")


if __name__ == "__main__":
    main(*sys.argv[1:])
