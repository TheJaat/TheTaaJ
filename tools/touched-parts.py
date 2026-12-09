#!/usr/bin/env python3
"""touched-parts.py [BASE] - the test64 parts a branch touches, so they can
be run before it is queued for the night (tools/queue-check.sh).

    python3 tools/touched-parts.py            against origin/main
    python3 tools/touched-parts.py BASE       against BASE

Prints the parts, one a line; why each was chosen goes to stderr. A part
is chosen when, between BASE and HEAD (TheTaaJ's files, and TheKernel's
between the two kernel pointers):
  - it is new in TEST64_PARTS;
  - a line of its rule in the Makefile changed;
  - a file its rule names changed - by name (speech-test.sh), or through
    a variable set to that file (GROUND_C = .../ground.c);
  - its script types a program the branch changed, at TheTaaJ's prompt
    (`keys 'NAME ...'`, `with programs NAME`): a program's source is
    user/src/bin/NAME.rs (or NAME/), and sh's is libc/src/sh*.rs;
  - and always boot64-test and aarch64-test: a kernel, a library or a
    program change shows there first, on both machines.
Not every part a change can break: the whole test64 is still the night's.
What it is for is the first night of a branch - its own new tests and
scripts, which no night had run yet (the night of 2026-12-06: arch-k205's
page-size boots, desktop-2's speech test, test-day-fixes-2's wake-up line
- each found only by the night test, each costing a full run).
"""
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ALWAYS = ["boot64-test", "aarch64-test"]


def git(*args, cwd=ROOT):
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout


def changed_files(base):
    """TheTaaJ's files changed since BASE, and TheKernel's as kernel/..."""
    files = set(git("diff", "--name-only", f"{base}...HEAD").split())
    old = git("ls-tree", base, "kernel").split()
    new = git("ls-tree", "HEAD", "kernel").split()
    if old and new and old[2] != new[2]:
        kernel = os.path.join(ROOT, "kernel")
        files |= {"kernel/" + f for f in git("diff", "--name-only", old[2], new[2], cwd=kernel).split()}
    files.discard("kernel")
    return files


def makefile_rules(text):
    """{target: (first line, last line, rule text)} for every rule."""
    lines = text.split("\n")
    rules, i = {}, 0
    while i < len(lines):
        m = re.match(r"^([A-Za-z0-9_.-]+(?: [A-Za-z0-9_.-]+)*):(?!=)", lines[i])
        if m and not lines[i].startswith("\t"):
            j = i + 1
            while j < len(lines) and (lines[j].startswith("\t") or lines[j].startswith("ifeq")
                                      or lines[j].startswith("ifneq") or lines[j].startswith("else")
                                      or lines[j].startswith("endif")):
                j += 1
            for target in m.group(1).split():
                rules[target] = (i + 1, j, "\n".join(lines[i:j]))
            i = j
        else:
            i += 1
    return rules


def parts_list(text):
    m = re.search(r"^TEST64_PARTS = \\\n((?:\t.*\n)+)", text, re.M)
    return [p.strip(" \t\\") for p in m.group(1).split("\n") if p.strip(" \t\\")] if m else []


def variables(text):
    """{NAME: file name} for the Makefile's variables set to a file."""
    found = {}
    for m in re.finditer(r"^([A-Z0-9_]+)\s*:?=\s*(\S+)\s*$", text, re.M):
        name = os.path.basename(m.group(2))
        if "." in name and "$" not in name:
            found[m.group(1)] = name
    return found


def programs(files):
    """The programs whose source the branch changed: user/src/bin/NAME.rs
    or user/src/bin/NAME/..., and sh, whose language is libc's (sh.rs,
    sh_system.rs). shell-4b changed sh's & and was queued with only the
    always-parts run; pipe-test.sh, which typed `sh -c 'a &'` and wanted it
    refused, failed in the night test of 2026-12-08."""
    found = set()
    for f in files:
        m = re.match(r"user/src/bin/([A-Za-z0-9_-]+)(?:\.rs$|/)", f)
        if m:
            found.add(m.group(1))
        if re.match(r"libc/src/sh(_[a-z]+)?\.rs$", f):
            found.add("sh")
    return found


def typed_by(rule, program):
    """Whether a script the rule names (kernel/kernel64/scripts/X.sh or
    tools/X.sh) types PROGRAM as a command at TheTaaJ's prompt."""
    typed = re.compile(r"(?:\bkeys\s+[\"']|\bwith programs\s+)" + re.escape(program) + r"(?![\w.-])")
    for script in set(re.findall(r"[A-Za-z0-9_-]+\.sh(?![\w.-])", rule)):
        for where in ("kernel/kernel64/scripts", "tools"):
            path = os.path.join(ROOT, where, script)
            if os.path.isfile(path) and typed.search(open(path, errors="replace").read()):
                return script
    return None


def changed_lines(base):
    """The Makefile's lines (in HEAD's) that the branch added or changed."""
    out = git("diff", "-U0", f"{base}...HEAD", "--", "Makefile")
    lines = set()
    for m in re.finditer(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@", out, re.M):
        start, count = int(m.group(1)), int(m.group(2) or 1)
        lines.update(range(start, start + count))
    return lines


def main():
    base = sys.argv[1] if len(sys.argv) > 1 else "origin/main"
    text = open(os.path.join(ROOT, "Makefile")).read()
    try:
        base_text = git("show", f"{base}:Makefile")
    except subprocess.CalledProcessError:
        base_text = ""
    parts = parts_list(text)
    rules = makefile_rules(text)
    names = variables(text)
    files = changed_files(base)
    basenames = {os.path.basename(f) for f in files}
    lines = changed_lines(base)
    changed_programs = programs(files)
    chosen = {}
    for part in set(parts) - set(parts_list(base_text)):
        chosen.setdefault(part, "new in TEST64_PARTS")
    for part in parts:
        if part not in rules:
            continue
        first, last, rule = rules[part]
        if any(first <= n <= last for n in lines):
            chosen.setdefault(part, "its rule changed")
            continue
        for name in basenames:
            if re.search(r"(?<![\w.-])" + re.escape(name) + r"(?![\w.-])", rule):
                chosen.setdefault(part, f"its rule names {name}")
                break
        else:
            for var, name in names.items():
                if name in basenames and f"$({var})" in rule:
                    chosen.setdefault(part, f"its rule uses $({var}) = {name}")
                    break
            else:
                for program in sorted(changed_programs):
                    script = typed_by(rule, program)
                    if script:
                        chosen.setdefault(part, f"{script} types {program}, which changed")
                        break
    for part in ALWAYS:
        chosen.setdefault(part, "always")
    for part in [p for p in parts if p in chosen] + [p for p in chosen if p not in parts]:
        print(f"touched-parts: {part}: {chosen[part]}", file=sys.stderr)
        print(part)


if __name__ == "__main__":
    main()
