#!/usr/bin/env python3
"""tools/marker-check.py [DIR] - no conflict markers left in the tree.

A merge resolved by hand can leave a marker line behind, and nothing
else notices: the text still builds when the line is in a document or a
table. On 2026-12-11 boot-arch-join's keep-both of the "Now" rows left a
stray `=======` and a `>>>>>>> theirs`, and one row twice
(tools/merge-rows.py's conflict, nested in git's diff3 form). So the night
runner runs this after every merge step, tools/merge-item.py before it
pushes, and tools/ready-check.py (and with it tools/queue-check.sh) by
hand.

A marker line is one that is exactly `=======`, or starts with
`<<<<<<< `, `>>>>>>> ` or `|||||||` (diff3's base): what git and
merge-rows.py write. Every tracked text file of DIR's repository (default:
the one this is run in) and of its checked-out submodules is read, as it
is in the working tree - committed or not, staged or not.

A file that must hold such lines (a document showing a conflict, say) is
named in tools/marker-check.allow, one path or glob a line. Better: quote
the markers indented, which this never counts.

Prints each line found as PATH:LINE: TEXT; exit status 1 if there is
any, 2 if the check itself could not run.
"""
import fnmatch
import os
import subprocess
import sys

# git grep -E: `|` is alternation, so the seven bars are escaped.
PATTERN = r"^(<{7} |={7}$|\|{7}|>{7} )"
SHOWN = 20


def allowed(root):
    path = os.path.join(root, "tools", "marker-check.allow")
    if not os.path.exists(path):
        return []
    globs = []
    for line in open(path):
        line = line.split("#", 1)[0].strip()
        if line:
            globs.append(line)
    return globs


def found(root):
    """The marker lines as (path, line number, text), paths from root."""
    done = subprocess.run(["git", "grep", "--recurse-submodules", "-I", "-n", "-E", PATTERN],
                          cwd=root, capture_output=True, text=True, errors="replace")
    # 1: nothing found. Anything else but 0 is git failing.
    if done.returncode == 1 and not done.stderr.strip():
        return []
    if done.returncode != 0:
        raise RuntimeError(done.stderr.strip() or f"git grep exited {done.returncode}")
    lines = []
    for out in done.stdout.splitlines():
        path, number, text = out.split(":", 2)
        lines.append((path, int(number), text))
    return lines


def main():
    start = sys.argv[1] if len(sys.argv) > 1 else "."
    top = subprocess.run(["git", "rev-parse", "--show-toplevel"], cwd=start, capture_output=True, text=True)
    if top.returncode != 0:
        print(f"marker-check: {start} is not in a git repository", file=sys.stderr)
        return 2
    root = top.stdout.strip()
    try:
        lines = found(root)
    except RuntimeError as why:
        print(f"marker-check: could not search: {why}", file=sys.stderr)
        return 2
    globs = allowed(root)
    left = [l for l in lines if not any(fnmatch.fnmatch(l[0], g) for g in globs)]
    if not left:
        return 0
    for path, number, text in left[:SHOWN]:
        print(f"marker-check: {path}:{number}: {text}")
    files = sorted({l[0] for l in left})
    more = f" ({len(left) - SHOWN} more not shown)" if len(left) > SHOWN else ""
    print(f"marker-check: {len(left)} conflict marker lines left in {len(files)} files{more}: "
          + " ".join(files[:10]) + (" ..." if len(files) > 10 else ""))
    return 1


if __name__ == "__main__":
    sys.exit(main())
