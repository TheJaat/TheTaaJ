"""Moves `path:A-B` references in documentation/*.md whose quoted block no
longer matches to the place in the file where the block now is (same
length, shifted), when exactly one such place exists. Prints what it did."""
import os, re, sys
root = sys.argv[1]
only = set(sys.argv[2:])  # paths of source files whose refs may move
REF = re.compile(r"`((?:[\w.+-]+/)*[\w.+-]+\.[\w]+):(\d+)(?:-(\d+))?`")
ELIDE = re.compile(r"^\s*(//!|///|//|#|/\*|;|--)?\s*(//\s*)?\.\.\.\s*(\*/)?\s*$|^\s*(//!|///|//|#)\s*(//\s*)?\.\.\..*$")
def matches(src, a, b, block):
    window = [s.strip() for s in src[a - 1:b]]
    k = 0
    for want in block:
        w = want.strip()
        if not w or ELIDE.match(want):
            continue
        while k < len(window) and window[k] != w:
            k += 1
        if k == len(window):
            return False
        k += 1
    return True
for name in sorted(os.listdir(os.path.join(root, "documentation"))):
    if not name.endswith(".md"):
        continue
    f = os.path.join(root, "documentation", name)
    lines = open(f).read().split("\n")
    changed = False
    last = None
    i = 0
    while i < len(lines):
        for m in REF.finditer(lines[i]):
            last = (i, m)
        if lines[i].startswith("```"):
            j = i + 1
            while j < len(lines) and not lines[j].startswith("```"):
                j += 1
            block = lines[i + 1:j]
            if last and i - last[0] <= 3:
                li, m = last
                path, a = m.group(1), int(m.group(2))
                b = int(m.group(3) or a)
                full = os.path.join(root, path)
                if path in only and os.path.isfile(full):
                    src = open(full, errors="replace").read().split("\n")
                    if not matches(src, a, b, block):
                        n = b - a
                        found = [s for s in range(1, len(src) - n + 1) if matches(src, s, s + n, block)]
                        # the nearest place that matches, ties refused
                        found.sort(key=lambda s: abs(s - a))
                        if found and (len(found) == 1 or abs(found[0] - a) != abs(found[1] - a)):
                            s = found[0]
                            new = f"`{path}:{s}-{s + n}`" if m.group(3) else f"`{path}:{s}`"
                            lines[li] = lines[li].replace(m.group(0), new, 1)
                            print(f"{name}:{li + 1}: {m.group(0)} -> {new}")
                            changed = True
                        else:
                            print(f"{name}:{li + 1}: {m.group(0)}: no single new place ({len(found)})")
            i = j
        i += 1
    if changed:
        open(f, "w").write("\n".join(lines))
