#!/usr/bin/env python3
"""doc-check.py ROOT [FILE...] - checks documentation/*.md against the tree.

- A code block right after a `path:A-B` reference (within 3 lines): each of
  its lines, except elision lines (`// ...`, `# ...`, `...`, `/* ... */`), must
  appear in the file's lines A..B, in order (whitespace at the ends ignored).
- Relative links [x](y) resolve to files.
- `make TARGET` in examples names a target the Makefile has.
- No merge placeholder (three capital Ns) and no `K?-`/`J?-` names.
"""
import os, re, sys

root = sys.argv[1]
files = sys.argv[2:] or sorted(
    os.path.join(root, "documentation", f) for f in os.listdir(os.path.join(root, "documentation")) if f.endswith(".md"))
make = open(os.path.join(root, "Makefile")).read()
targets = set(re.findall(r"(?m)^([A-Za-z0-9_.%/-]+)\s*:(?!=)", make))
for line in re.findall(r"(?m)^([A-Za-z0-9_. %/-]+):(?!=)", make):
    targets.update(line.split())
pats = set(re.findall(r"(?m)[\s:]([\w.-]*%[\w.-]*)\s*:", make)) | {t for t in targets if "%" in t}
PATTERNS = [re.compile("^" + re.escape(t).replace("%", ".+") + "$") for t in pats]


def known(t):
    return t in targets or any(p.match(t) for p in PATTERNS)


REF = re.compile(r"`((?:[\w.+-]+/)*[\w.+-]+\.[\w]+):(\d+)(?:-(\d+))?`")
ELIDE = re.compile(r"^\s*(//!|///|//|#|/\*|;|--)?\s*(//\s*)?\.\.\.\s*(\*/)?\s*$|^\s*(//!|///|//|#)\s*(//\s*)?\.\.\..*$")
bad = 0
total = 0


def report(f, n, msg):
    global bad
    bad += 1
    print(f"{os.path.relpath(f, root)}:{n}: {msg}")


for f in files:
    lines = open(f).read().split("\n")
    i = 0
    last_ref = None
    in_code = False
    while i < len(lines):
        line = lines[i]
        for m in REF.finditer(line):
            last_ref = (i, m.group(1), int(m.group(2)), int(m.group(3) or m.group(2)))
        if line.startswith("```"):
            j = i + 1
            for b in lines[i + 1:]:
                if b.startswith("```"):
                    break
                for m in re.finditer(r"^\s*(?:\$\s*|.*&&\s*)?make ([a-z0-9][\w.-]*)", b):
                    if not known(m.group(1)):
                        report(f, i + 1, f"no make target {m.group(1)!r} (in a code block)")
            while j < len(lines) and not lines[j].startswith("```"):
                j += 1
            block = lines[i + 1:j]
            if last_ref and i - last_ref[0] <= 3:
                _, path, a, b = last_ref
                total += 1
                full = os.path.join(root, path)
                if not os.path.isfile(full):
                    cands = [p for p in (os.path.join(root, "kernel", path),) if os.path.isfile(p)]
                    full = cands[0] if cands else None
                if not full:
                    report(f, i + 1, f"snippet's file not found: {path}")
                else:
                    src = open(full, errors="replace").read().split("\n")
                    if b > len(src):
                        report(f, i + 1, f"{path} has {len(src)} lines, not {b}")
                    window = [s.strip() for s in src[a - 1:b]]
                    k = 0
                    for want in block:
                        w = want.strip()
                        if not w or ELIDE.match(want):
                            continue
                        while k < len(window) and window[k] != w:
                            k += 1
                        if k == len(window):
                            report(f, i + 1, f"{path}:{a}-{b}: line not found in order: {w[:80]!r}")
                            break
                        k += 1
            last_ref = None
            i = j + 1
            continue
        for m in re.finditer(r"\]\(([^)#\s]+)(#[^)]*)?\)", line):
            target = m.group(1)
            if "://" in target or target.startswith("mailto:"):
                continue
            if not os.path.exists(os.path.normpath(os.path.join(os.path.dirname(f), target))):
                report(f, i + 1, f"link to a missing file: {target}")
        for span in re.findall(r"`([^`]*)`", line):
          for m in re.finditer(r"^(?:.*&&\s*)?make ([a-z0-9][\w.-]*)", span):
            t = m.group(1)
            if not known(t):
                report(f, i + 1, f"no make target {t!r}")
        if "N" * 3 in line or re.search(r"\b[KJ]\?-", line):
            report(f, i + 1, "merge placeholder or a question-mark item name")
        i += 1
print(f"doc-check: {len(files)} files, {total} snippets checked, {bad} problems")
sys.exit(1 if bad else 0)
