#!/usr/bin/env python3
"""merge-item.py "README ROW" - merges the item on this branch (rules 2, 5
and 12; start-here.md section 6, steps 6 to 8).

Run it from the session's tree, on the item's branch (and TheKernel on a
branch of the same name, if the item changed TheKernel), once the item is
tested with main merged in and the user has said yes. "README ROW" is the
row's text for docs/journal/README.md: what the entry did, in a sentence or
three, as the rows above it.

It does, stopping at the first thing that fails:

  1. checks: both trees clean; one journal entry named NNN-*.md; each
     branch has its main merged in (if not: merge, test, run again);
  2. the next free entry number N (from main's README), and the next free
     K and J numbers for new items (K?-word, J?-word);
  3. TheKernel: `NNN` becomes N on the lines this branch added; that
     committed and merged into TheKernel's main - here only, not pushed;
  4. TheTaaJ: the entry renamed and numbered, `NNN` on its added lines, the
     new items numbered, the README row, the testing notes, the lanes
     check; `kernel` pointed at TheKernel's main as just made; committed.
     A check failing undoes both repositories' work and stops, with
     nothing pushed (merge-stop-2: until then TheKernel's main was pushed
     in step 3, and a failure here left it pushed and TheTaaJ's not, as
     full-1217's merge was left, 2026-12-17). The README row's commits are
     the item's own last commit (and TheKernel's main): known before the
     merge, so the row is written in the merge's own commit - one commit
     per merge, not two (entry 131);
  5. the pushes, TheKernel's main then TheTaaJ's. TheKernel's refused - a
     session merged first - undoes both and stops, nothing pushed (entry
     124 is why). TheTaaJ's refused - after TheKernel's went through -
     undoes TheTaaJ's numbering, and points the branch at TheKernel's new
     main, for the next run;
  6. the branches deleted, here and on the server.

Only lines this branch added are renumbered: the rules in
who-does-what.md and start-here.md say "entry `NNN`" as instructions, and
stay as they are.

merge-item.py --batch [--row-file FILE] - the same for a batch: a branch
that brings several unnumbered entries (the night's integration branch:
main and several plan lines merged in order, one make test64 for all).

  - The entries are numbered N, N+1, ... in the order of each entry's
    first commit (the commit that added its file; git rev-list
    --topo-order). Each `NNN` on an added line - in TheTaaJ and TheKernel
    - takes the number of the entry that line belongs to: the line's
    commit (git blame) belongs to the first entry whose first commit
    has it in its history (an item's work comes before or with its
    entry), else to the last entry it has in its own (a fix after the
    entry). A TheKernel commit belongs to the first TheTaaJ commit whose
    `kernel` pointer has it. A link to an entry, `NNN-slug.md`, becomes
    `N-slug.md` on the added lines.
  - One README row per entry: its title (its first line), or the line
    `slug: ROW` of FILE (slug: the file's name without `NNN-` and `.md`),
    with the entry's own last commit.
  - New K?/J? items are numbered as for one entry. One commit and one
    push for the whole batch, undone the same way if refused; both
    commits made and checked before either push, as for one entry.
  - Before anything changes: tools/marker-check.py and
    tools/journal-check.py (no stray marker line; no entry whose name is
    another's, no entry holding two, none without its `## Testing note`,
    which testing-notes.py would find only after TheKernel's push -
    merge-stop-1). The one-entry form runs both too.

With one entry, use the first form: it is unchanged.
"""
import os
import re
import subprocess
import sys

ROOT = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True).stdout.strip()
KERNEL = os.path.join(ROOT, "kernel")


def git(*args, cwd=ROOT, check=True):
    # (Bytes that are not UTF-8 - a file git takes for text - replaced, not
    # fatal: a diff is read for what lines a branch added.)
    done = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True, errors="replace")
    if check and done.returncode != 0:
        stop(f"git {' '.join(args)} failed:\n{done.stderr.strip()}")
    return done.stdout.strip()


def is_ancestor(older, newer, cwd=ROOT):
    return subprocess.run(["git", "merge-base", "--is-ancestor", older, newer], cwd=cwd).returncode == 0


# `NNN` as a number to give - not where it names the convention, as in
# `NNN-name.md` (in backticks, or followed by a hyphen).
# (Spelled in two pieces here: this file is merged by itself, and its own
# pattern must not be numbered.)
MARK = "NN" + "N"
PLACEHOLDER = re.compile(r"(?<![`\w])" + MARK + r"(?![-\w`])")


def stop(why):
    sys.exit(f"merge-item: {why}")


def say(what):
    print(f"merge-item: {what}")


def added_lines(cwd, base):
    """{file: [lines this branch added]} against `base`."""
    out = git("diff", "-U0", f"{base}...HEAD", cwd=cwd)
    files, current = {}, None
    for line in out.splitlines():
        if line.startswith("+++ "):
            current = None if line == "+++ /dev/null" else line[6:]
            if current:
                files.setdefault(current, [])
        elif line.startswith("+") and current:
            files[current].append(line[1:])
    return files


# Code from elsewhere is never numbered: LLVM names a field with the
# placeholder's three letters (utils/TableGen/X86ModRMFilters.h), and
# numbering it broke ports/rustc/llvm-taaj.patch at rustc-1's merge - the
# patch no longer applied and rustc64-test failed on main (boot-4's night
# test, 2026-12-06); llvm-23b's merge had changed ports/llvm's copy the
# same way. A port's own files (ports/*/UPSTREAM, its journal) are
# written in TheTaaJ, but say nothing that is numbered at a merge.
def undo_local(branch, start, kernel_changed, kernel_renumbered):
    """Takes back everything this run made locally, before any push
    (merge-stop-2): TheTaaJ's branch back at `start`, its numbering and
    rows gone; TheKernel's main back at origin/main and its branch without
    the numbering commit. Nothing was pushed, so neither main moved."""
    git("switch", "-q", "-f", branch)
    git("reset", "-q", "--hard", start)
    if kernel_changed:
        git("switch", "-q", "-f", "main", cwd=KERNEL)
        git("reset", "-q", "--hard", "origin/main", cwd=KERNEL)
        git("switch", "-q", branch, cwd=KERNEL)
        if kernel_renumbered:
            git("reset", "-q", "--hard", "HEAD~1", cwd=KERNEL)
    else:
        git("submodule", "update", "-q", "kernel")


def checks_after_numbering(undo):
    """testing-notes.py and lanes-check.py on the numbered tree - before
    either push (merge-stop-2). A failure undoes the run (`undo`) and
    stops: until merge-stop-2 they ran after TheKernel's push, and
    full-1217's merge stopped there with TheKernel's main pushed and
    TheTaaJ's not (testing-notes.py, 2026-12-17)."""
    for tool in ("tools/testing-notes.py", "tools/lanes-check.py"):
        done = subprocess.run(["python3", tool], cwd=ROOT, capture_output=True, text=True)
        if done.returncode != 0:
            say(done.stdout + done.stderr)
            undo()
            stop(f"{tool} failed on the numbered tree (above). Nothing was pushed and the numbering is undone - "
                 "fix it in the branch, and run this again")


def push_kernel(undo):
    """TheKernel's main pushed, after TheTaaJ's commit is made and checked
    (merge-stop-2). Refused: everything undone - nothing was pushed."""
    pushed = subprocess.run(["git", "push", "-q", "origin", "main"], cwd=KERNEL, capture_output=True, text=True)
    if pushed.returncode != 0:
        undo()
        stop("TheKernel's push was refused - another session merged first. Nothing was pushed, and the numbering "
             "is undone in both. Merge TheKernel's main into the branch, test again, and run this again")


def upstream(name):
    return name.startswith("ports/") or name.endswith((".patch", ".diff"))


def renumber(cwd, base, number, also=()):
    """`NNN` becomes `number`, and each (old, new) pair of `also` is replaced,
    on the lines this branch added - nowhere else: the rules name `K?-hubs`
    and say "entry `NNN`" as examples. The files changed."""
    changed = []
    for name, lines in added_lines(cwd, base).items():
        if upstream(name):
            continue
        path = os.path.join(cwd, name)
        if not os.path.isfile(path):
            continue
        try:
            text = open(path).read()
        except UnicodeDecodeError:
            continue
        new = text
        for line in set(lines):
            numbered = PLACEHOLDER.sub(str(number), line)
            for old, replacement in also:
                numbered = numbered.replace(old, replacement)
            if numbered != line:
                new = new.replace(line, numbered)
        if new != text:
            open(path, "w").write(new)
            changed.append(name)
    return changed


def main():
    if sys.argv[1:2] == ["--batch"]:
        return batch_main(sys.argv[2:])
    if len(sys.argv) != 2 or not sys.argv[1].strip():
        stop('usage: merge-item.py "README ROW" (the row\'s text)')
    row_text = sys.argv[1].strip()
    branch = git("branch", "--show-current")
    if not branch or branch == "main":
        stop("not on an item's branch")

    # ---- 1. checks --------------------------------------------------------
    for cwd in (ROOT, KERNEL):
        dirty = [l for l in git("status", "--porcelain", cwd=cwd).splitlines() if not l.endswith(" bootloader")]
        if dirty:
            stop(f"{cwd} has changes not committed:\n" + "\n".join(dirty))
    entries = [f for f in os.listdir(os.path.join(ROOT, "docs/journal")) if f.startswith(MARK + "-") and f.endswith(".md")]
    if len(entries) != 1:
        stop(f"want one docs/journal/NNN-*.md, found {entries or 'none'}"
             + (" - several: merge-item.py --batch" if len(entries) > 1 else ""))
    entry = entries[0]
    git("fetch", "-q", "origin")
    git("fetch", "-q", "origin", cwd=KERNEL)
    if not is_ancestor("origin/main", "HEAD"):
        stop("TheTaaJ's main has moved: merge it into the branch, test again (rule 15), and run this again")
    pointer_main = git("ls-tree", "origin/main", "kernel").split()[2]
    kernel_head = git("rev-parse", "HEAD", cwd=KERNEL)
    # To be pushed: TheKernel commits not on its main yet. To be pointed
    # at: whatever the branch has that main's pointer has not - after a
    # run that pushed TheKernel and then found TheTaaJ refused, the first
    # without the second.
    kernel_changed = not is_ancestor(kernel_head, "origin/main", KERNEL)
    kernel_moved = kernel_head != pointer_main
    if kernel_changed:
        if git("branch", "--show-current", cwd=KERNEL) != branch:
            stop(f"TheKernel has changes, but is not on a branch named {branch}")
        if not is_ancestor("origin/main", "HEAD", KERNEL):
            stop("TheKernel's main has moved: merge it into the branch, test again, and run this again")
    # No conflict marker left by a hand merge, in TheTaaJ or TheKernel
    # (tools/marker-check.py): a stray `=======` in a table builds and
    # tests as well as any line, so only this finds it before main has it.
    markers = subprocess.run(["python3", "tools/marker-check.py"], cwd=ROOT, capture_output=True, text=True)
    if markers.returncode != 0:
        say(markers.stdout + markers.stderr)
        stop("conflict markers left (above) - resolve them in the branch, and run this again")
    # The entry whole - its testing note above all, which testing-notes.py
    # asks for only after TheKernel is pushed (tools/journal-check.py;
    # merge-stop-1): refused here, nothing has changed.
    entry_check = subprocess.run(["python3", "tools/journal-check.py"], cwd=ROOT, capture_output=True, text=True)
    if entry_check.returncode != 0:
        say(entry_check.stdout + entry_check.stderr)
        stop("tools/journal-check.py found problems (above) - fix them in the branch, and run this again")

    # ---- 2. numbers -------------------------------------------------------
    readme_main = git("show", "origin/main:docs/journal/README.md")
    number = max(int(n) for n in re.findall(r"^\| (\d+) \|", readme_main, re.M)) + 1
    # The work list: who-does-what.md and the item files (entry 132).
    listed = ["docs/who-does-what.md"] + [f for f in git("ls-tree", "--name-only", "origin/main", "docs/items/").split()
                                          if f.endswith(".md")]
    work_main = "\n".join(git("show", f"origin/main:{f}") for f in listed)
    next_k = max([int(n) for n in re.findall(r"^\| K(\d+) \|", work_main, re.M)] or [0]) + 1
    next_j = max([int(n) for n in re.findall(r"^\| J(\d+) \|", work_main, re.M)] or [0]) + 1
    # New items: rows this branch added to the work list's tables that
    # begin `| K?-word |` or `| J?-word |`. Not every K?-word on an added
    # line - an entry or a script that explains the convention names some.
    items = []
    added = added_lines(ROOT, "origin/main")
    for line in [l for f, ls in added.items() if f == "docs/who-does-what.md" or f.startswith("docs/items/") for l in ls]:
        found = re.match(r"^\| ([KJ])\?-([a-z0-9-]+) \|", line)
        # Only items main does not list yet: a row moved from one file of
        # the list to another (entry 132's split) is not new, and keeps
        # its name until its own branch numbers it.
        if found and re.search(rf"^\| {found.group(1)}\?-{re.escape(found.group(2))} \|", work_main, re.M):
            continue
        if found and found.groups() not in items:
            items.append(found.groups())
    renames = []
    for kind, word in items:
        if kind == "K":
            renames.append((f"`K?-{word}`", f"K{next_k}"))
            renames.append((f"K?-{word}", f"K{next_k}"))
            next_k += 1
        else:
            renames.append((f"`J?-{word}`", f"J{next_j}"))
            renames.append((f"J?-{word}", f"J{next_j}"))
            next_j += 1
    say(f"entry {number}" + (f"; new items: {', '.join(n for _, n in renames[1::2])}" if renames else ""))

    # The lanes checked before anything is pushed: found only after
    # TheKernel's push, a refusal left TheKernel's main with an item whose
    # TheTaaJ half was not merged (found rehearsing MaK-WSL's branches,
    # entry 141). Checked again after the numbering, below.
    lanes = subprocess.run(["python3", "tools/lanes-check.py"], cwd=ROOT, capture_output=True, text=True)
    if lanes.returncode != 0:
        say(lanes.stdout + lanes.stderr)
        stop("lanes-check failed (above), before anything was changed - fix the lanes in the branch, and run this again")

    # ---- 3. TheKernel, made here, not yet pushed ---------------------------
    # merge-stop-2: both repositories' merges are made and checked here
    # first; the pushes come after (step 5), TheKernel's then TheTaaJ's.
    start = git("rev-parse", "HEAD")
    kernel_commit = kernel_head
    changed = []
    if kernel_changed:
        changed = renumber(KERNEL, "origin/main", number)
        if changed:
            git("add", *changed, cwd=KERNEL)
            git("commit", "-q", "-m", f"{branch}: TheTaaJ's journal entry is {number}", cwd=KERNEL)
        git("switch", "-q", "main", cwd=KERNEL)
        git("merge", "-q", "--ff-only", "origin/main", cwd=KERNEL)
        git("merge", "-q", "--ff-only", branch, cwd=KERNEL)
        kernel_commit = git("rev-parse", "HEAD", cwd=KERNEL)
    undo = lambda: undo_local(branch, start, kernel_changed, bool(changed))

    # ---- 4. TheTaaJ, made and checked here --------------------------------
    numbered = entry.replace(MARK + "-", f"{number}-", 1)
    git("mv", f"docs/journal/{entry}", f"docs/journal/{numbered}")
    path = os.path.join(ROOT, "docs/journal", numbered)
    text = PLACEHOLDER.sub(str(number), open(path).read())
    for old, new in renames:
        text = text.replace(old, new)
    open(path, "w").write(text)
    # Every file whose added lines it numbered - a script's comment saying
    # "journal entry 131" too, not only docs/ (until entry 131, those were
    # numbered but left out of the commit).
    numbered_files = renumber(ROOT, "origin/main", number, renames)
    readme = os.path.join(ROOT, "docs/journal/README.md")
    lines = open(readme).read().split("\n")
    last = max(i for i, l in enumerate(lines) if re.match(r"^\| \d+ \|", l))
    # The item's own last commit: in main's history once this is pushed,
    # and known now - the numbering commit's own name is not.
    said = f"`{git('rev-parse', 'HEAD')[:8]}`" + (f" (TheKernel `{kernel_commit[:7]}`)" if kernel_moved else "")
    lines.insert(last + 1, f"| {number} | [{row_text}]({numbered}) | written | {said} |")
    open(readme, "w").write("\n".join(lines))
    checks_after_numbering(undo)
    if kernel_moved:
        git("checkout", "-q", kernel_commit, cwd=KERNEL)
        git("add", "kernel")
    git("add", "-A", "docs")
    if numbered_files:
        git("add", *numbered_files)
    git("commit", "-q", "-m", f"{branch}, entry {number}: the journal number given at merge; README row; testing notes rebuilt"
        + (f"; the kernel at TheKernel's main ({kernel_commit[:7]})" if kernel_moved else ""))
    git("switch", "-q", "--detach", "HEAD")
    head = git("rev-parse", "HEAD")
    if not is_ancestor("origin/main", head):
        undo()
        stop("TheTaaJ's main moved while this ran. Nothing was pushed, and the numbering is undone")

    # ---- 5. the pushes: TheKernel's, then TheTaaJ's -------------------------
    if kernel_changed:
        push_kernel(undo)
        say(f"TheKernel's main is {kernel_commit[:7]}")
    pushed = subprocess.run(["git", "push", "-q", "origin", f"{head}:refs/heads/main"], cwd=ROOT, capture_output=True, text=True)
    if pushed.returncode != 0:
        git("switch", "-q", branch)
        git("reset", "-q", "--hard", "HEAD~1")
        git("submodule", "update", "-q", "kernel")
        if kernel_changed:
            # TheKernel's half is on its main now: the branch says so, and
            # the next run points TheTaaJ at it.
            git("switch", "-q", branch, cwd=KERNEL)
            git("add", "kernel")
            git("commit", "-q", "-m", f"{branch}: the kernel at TheKernel's main ({kernel_commit[:7]}), merged there before TheTaaJ's push was refused")
        stop(f"TheTaaJ's push was refused - another session merged first. Its numbering is undone"
             + (f"; TheKernel's main already has this item ({kernel_commit[:7]}), its comments saying entry {number} - "
                f"if that number goes to the other session, correct them with the next merge; this run will point at it"
                if kernel_changed else "")
             + ". Merge TheTaaJ's main into the branch, test again, and run this again")
    say(f"TheTaaJ's main is {head[:8]}")

    # ---- 6. the branches --------------------------------------------------
    for cwd in (ROOT, KERNEL) if kernel_moved else (ROOT,):
        subprocess.run(["git", "push", "-q", "origin", "--delete", branch], cwd=cwd, capture_output=True)
        subprocess.run(["git", "branch", "-q", "-D", branch], cwd=cwd, capture_output=True)
    git("submodule", "update", "-q", "kernel")
    say(f"entry {number} merged: {said}")


# ---- a batch (--batch) ---------------------------------------------------

def slug_of(entry):
    return entry[len(MARK) + 1:-len(".md")]


def rev_list(cwd, base="origin/main"):
    """The commits since `base`, oldest first (topological)."""
    return git("rev-list", "--topo-order", "--reverse", f"{base}..HEAD", cwd=cwd).split()


def entry_order(entries, commits):
    """The entries in the order of their first commits, and that commit of
    each: the oldest in `commits` that added its file."""
    position = {c: n for n, c in enumerate(commits)}
    first = {}
    for entry in entries:
        added = git("log", "--format=%H", "--diff-filter=A", "origin/main..HEAD", "--", f"docs/journal/{entry}").split()
        added = [c for c in added if c in position]
        if not added:
            # Written while a merge was being resolved (docs-ch15-quotes,
            # debug-kernel-2-j57: night-b2, 2026-12-12): only a merge
            # commit adds it, which git log leaves out. `-m` shows each
            # merge against each parent - so later merges that only bring
            # the file along too, but the oldest is the one that wrote it.
            added = git("log", "-m", "--full-history", "--format=%H", "--diff-filter=A", "origin/main..HEAD", "--", f"docs/journal/{entry}").split()
            added = [c for c in added if c in position]
        if not added:
            stop(f"{entry}: no commit since main added it - is it main's own?")
        first[entry] = min(added, key=position.get)
    return sorted(entries, key=lambda e: (position[first[e]], e)), first


class Owners:
    """Which entry a commit belongs to (see the docstring: before or with
    its entry, else after it)."""

    def __init__(self, order, first):
        self.order, self.first, self.known = order, first, {}

    def of(self, commit, cwd=ROOT):
        if commit not in self.known:
            before = [e for e in self.order if is_ancestor(commit, self.first[e], cwd)]
            after = [e for e in self.order if is_ancestor(self.first[e], commit, cwd)]
            self.known[commit] = before[0] if before else (after[-1] if after else None)
        return self.known[commit]


def kernel_owners(taaj_commits, owners):
    """A function: TheKernel commit -> entry, through the first TheTaaJ
    commit (oldest first) whose `kernel` pointer has it."""
    pointers = []
    for commit in taaj_commits:
        found = git("ls-tree", commit, "kernel").split()
        if len(found) >= 3 and (not pointers or pointers[-1][0] != found[2]):
            pointers.append((found[2], commit))
    known = {}

    def of(kernel_commit):
        if kernel_commit not in known:
            known[kernel_commit] = next((owners.of(t) for k, t in pointers
                                         if subprocess.run(["git", "cat-file", "-e", k], cwd=KERNEL).returncode == 0
                                         and is_ancestor(kernel_commit, k, KERNEL)), None)
        return known[kernel_commit]
    return of


def blamed(cwd, name):
    """[(commit, line)] of `name` as HEAD has it (git blame)."""
    # Not through git(): it strips the output, and with it the tab of a
    # last line that is empty - blame then has one line fewer than the
    # file (docs/items/era-20.md at night-b3's merge, 2026-12-12).
    out = subprocess.run(["git", "blame", "--line-porcelain", "HEAD", "--", name], cwd=cwd,
                         capture_output=True, text=True, errors="replace", check=True).stdout
    lines, commit = [], None
    for line in out.split("\n"):
        if line.startswith("\t"):
            lines.append((commit, line[1:]))
        elif re.match(r"^[0-9a-f]{40} ", line):
            commit = line[:40]
    return lines


def renumber_batch(cwd, commits, owner_of, numbers, also, skip=()):
    """Every line a commit of `commits` brought (git blame): `NNN` becomes
    the number of the entry its commit belongs to, and each pair of `also`
    is replaced. The files changed."""
    in_range = set(commits)
    changed = []
    # Blamed only where an added line has something to change: blame is
    # slow on a long file, and a batch changes hundreds.
    wanted = [MARK] + [old for old, _ in also]
    for name, lines in added_lines(cwd, "origin/main").items():
        if upstream(name) or name in skip or not any(w in l for l in lines for w in wanted):
            continue
        path = os.path.join(cwd, name)
        if not os.path.isfile(path) or os.path.islink(path):
            continue
        try:
            text = open(path).read()
        except UnicodeDecodeError:
            continue
        if text.endswith("\n"):
            body, end = text[:-1].split("\n"), "\n"
        else:
            body, end = text.split("\n"), ""
        lines = blamed(cwd, name)
        if len(lines) != len(body):
            stop(f"{name}: git blame and the file disagree - is the tree clean?")
        new = []
        for (commit, line), here in zip(lines, body):
            if commit in in_range:
                if PLACEHOLDER.search(here):
                    owner = owner_of(commit)
                    if owner is None:
                        stop(f"{name}: a line `{here.strip()[:60]}` brought by {commit[:8]} belongs to no entry")
                    here = PLACEHOLDER.sub(str(numbers[owner]), here)
                for old, replacement in also:
                    here = here.replace(old, replacement)
            new.append(here)
        new_text = "\n".join(new) + end
        if new_text != text:
            open(path, "w").write(new_text)
            changed.append(name)
    return changed


def title_of(path):
    for line in open(path):
        if line.startswith("# "):
            return line[2:].strip()
    return os.path.basename(path)


def batch_main(args):
    rows = {}
    if args[:1] == ["--row-file"] and len(args) == 2:
        for line in open(args[1]):
            if line.strip() and not line.startswith("#"):
                slug, _, text = line.partition(":")
                if not text.strip():
                    stop(f"--row-file: want `slug: ROW`, found {line.strip()!r}")
                rows[slug.strip()] = text.strip()
    elif args:
        stop("usage: merge-item.py --batch [--row-file FILE]")
    branch = git("branch", "--show-current")
    if not branch or branch == "main":
        stop("not on an item's branch")

    # ---- 1. checks --------------------------------------------------------
    for cwd in (ROOT, KERNEL):
        dirty = [l for l in git("status", "--porcelain", cwd=cwd).splitlines() if not l.endswith(" bootloader")]
        if dirty:
            stop(f"{cwd} has changes not committed:\n" + "\n".join(dirty))
    entries = [f for f in os.listdir(os.path.join(ROOT, "docs/journal")) if f.startswith(MARK + "-") and f.endswith(".md")]
    if not entries:
        stop("no docs/journal/NNN-*.md")
    unknown = sorted(set(rows) - {slug_of(e) for e in entries})
    if unknown:
        stop(f"--row-file names no entry here: {', '.join(unknown)}")
    git("fetch", "-q", "origin")
    git("fetch", "-q", "origin", cwd=KERNEL)
    if not is_ancestor("origin/main", "HEAD"):
        stop("TheTaaJ's main has moved: merge it into the branch, test again (rule 15), and run this again")
    pointer_main = git("ls-tree", "origin/main", "kernel").split()[2]
    kernel_head = git("rev-parse", "HEAD", cwd=KERNEL)
    kernel_changed = not is_ancestor(kernel_head, "origin/main", KERNEL)
    kernel_moved = kernel_head != pointer_main
    if kernel_changed:
        if git("branch", "--show-current", cwd=KERNEL) != branch:
            stop(f"TheKernel has changes, but is not on a branch named {branch}")
        if not is_ancestor("origin/main", "HEAD", KERNEL):
            stop("TheKernel's main has moved: merge it into the branch, test again, and run this again")
    for tool in ("tools/marker-check.py", "tools/journal-check.py"):
        done = subprocess.run(["python3", tool], cwd=ROOT, capture_output=True, text=True)
        if done.returncode != 0:
            say(done.stdout + done.stderr)
            stop(f"{tool} found problems (above) - fix them in the branch, and run this again")

    # ---- 2. numbers -------------------------------------------------------
    commits = rev_list(ROOT)
    order, first = entry_order(entries, commits)
    readme_main = git("show", "origin/main:docs/journal/README.md")
    number = max(int(n) for n in re.findall(r"^\| (\d+) \|", readme_main, re.M)) + 1
    numbers = {entry: number + n for n, entry in enumerate(order)}
    owners = Owners(order, first)
    listed = ["docs/who-does-what.md"] + [f for f in git("ls-tree", "--name-only", "origin/main", "docs/items/").split()
                                          if f.endswith(".md")]
    work_main = "\n".join(git("show", f"origin/main:{f}") for f in listed)
    next_k = max([int(n) for n in re.findall(r"^\| K(\d+) \|", work_main, re.M)] or [0]) + 1
    next_j = max([int(n) for n in re.findall(r"^\| J(\d+) \|", work_main, re.M)] or [0]) + 1
    items = []
    added = added_lines(ROOT, "origin/main")
    for line in [l for f, ls in added.items() if f == "docs/who-does-what.md" or f.startswith("docs/items/") for l in ls]:
        found = re.match(r"^\| ([KJ])\?-([a-z0-9-]+) \|", line)
        if found and re.search(rf"^\| {found.group(1)}\?-{re.escape(found.group(2))} \|", work_main, re.M):
            continue
        if found and found.groups() not in items:
            items.append(found.groups())
    renames = []
    for kind, word in items:
        if kind == "K":
            renames += [(f"`K?-{word}`", f"K{next_k}"), (f"K?-{word}", f"K{next_k}")]
            next_k += 1
        else:
            renames += [(f"`J?-{word}`", f"J{next_j}"), (f"J?-{word}", f"J{next_j}")]
            next_j += 1
    links = [(f"{MARK}-{slug_of(e)}.md", f"{numbers[e]}-{slug_of(e)}.md") for e in order]
    span = f"{number}-{number + len(order) - 1}" if len(order) > 1 else str(number)
    say(f"entries {span}: " + ", ".join(f"{numbers[e]} {slug_of(e)}" for e in order)
        + (f"; new items: {', '.join(n for _, n in renames[1::2])}" if renames else ""))
    lanes = subprocess.run(["python3", "tools/lanes-check.py"], cwd=ROOT, capture_output=True, text=True)
    if lanes.returncode != 0:
        say(lanes.stdout + lanes.stderr)
        stop("lanes-check failed (above), before anything was changed - fix the lanes in the branch, and run this again")

    # ---- 3. TheKernel, made here, not yet pushed ---------------------------
    # merge-stop-2: both merges made and checked first, the pushes after.
    start = git("rev-parse", "HEAD")
    kernel_commit = kernel_head
    changed = []
    if kernel_changed:
        of_kernel = kernel_owners(commits, owners)
        changed = renumber_batch(KERNEL, rev_list(KERNEL), of_kernel, numbers, ())
        if changed:
            git("add", *changed, cwd=KERNEL)
            git("commit", "-q", "-m", f"{branch}: TheTaaJ's journal entries are {span}", cwd=KERNEL)
        git("switch", "-q", "main", cwd=KERNEL)
        git("merge", "-q", "--ff-only", "origin/main", cwd=KERNEL)
        git("merge", "-q", "--ff-only", branch, cwd=KERNEL)
        kernel_commit = git("rev-parse", "HEAD", cwd=KERNEL)
    undo = lambda: undo_local(branch, start, kernel_changed, bool(changed))

    # ---- 4. TheTaaJ, made and checked here --------------------------------
    # Each entry's own last commit, for its row: the newest that belongs
    # to it (known before the merge, as for one entry).
    last = {}
    for commit in commits:
        owner = owners.of(commit)
        if owner:
            last[owner] = commit
    journal = [f"docs/journal/{e}" for e in order]
    numbered_files = renumber_batch(ROOT, commits, owners.of, numbers, renames + links, skip=journal)
    readme = os.path.join(ROOT, "docs/journal/README.md")
    lines = open(readme).read().split("\n")
    at = max(i for i, l in enumerate(lines) if re.match(r"^\| \d+ \|", l)) + 1
    for entry in order:
        numbered = entry.replace(MARK + "-", f"{numbers[entry]}-", 1)
        path = os.path.join(ROOT, "docs/journal", entry)
        row_text = rows.get(slug_of(entry)) or title_of(path)
        git("mv", f"docs/journal/{entry}", f"docs/journal/{numbered}")
        path = os.path.join(ROOT, "docs/journal", numbered)
        text = PLACEHOLDER.sub(str(numbers[entry]), open(path).read())
        for old, new in renames + links:
            text = text.replace(old, new)
        open(path, "w").write(text)
        said = f"`{last.get(entry, git('rev-parse', 'HEAD'))[:8]}`" + (f" (TheKernel `{kernel_commit[:7]}`)" if kernel_moved else "")
        lines.insert(at, f"| {numbers[entry]} | [{row_text}]({numbered}) | written | {said} |")
        at += 1
    open(readme, "w").write("\n".join(lines))
    checks_after_numbering(undo)
    if kernel_moved:
        git("checkout", "-q", kernel_commit, cwd=KERNEL)
        git("add", "kernel")
    git("add", "-A", "docs")
    if numbered_files:
        git("add", *numbered_files)
    git("commit", "-q", "-m", f"{branch}, entries {span}: the journal numbers given at merge ("
        + ", ".join(f"{numbers[e]} {slug_of(e)}" for e in order) + "); README rows; testing notes rebuilt"
        + (f"; the kernel at TheKernel's main ({kernel_commit[:7]})" if kernel_moved else ""))
    git("switch", "-q", "--detach", "HEAD")
    head = git("rev-parse", "HEAD")
    if not is_ancestor("origin/main", head):
        undo()
        stop("TheTaaJ's main moved while this ran. Nothing was pushed, and the numbering is undone")

    # ---- 5. the pushes: TheKernel's, then TheTaaJ's -------------------------
    if kernel_changed:
        push_kernel(undo)
        say(f"TheKernel's main is {kernel_commit[:7]}")
    pushed = subprocess.run(["git", "push", "-q", "origin", f"{head}:refs/heads/main"], cwd=ROOT, capture_output=True, text=True)
    if pushed.returncode != 0:
        git("switch", "-q", branch)
        git("reset", "-q", "--hard", "HEAD~1")
        git("submodule", "update", "-q", "kernel")
        if kernel_changed:
            git("switch", "-q", branch, cwd=KERNEL)
            git("add", "kernel")
            git("commit", "-q", "-m", f"{branch}: the kernel at TheKernel's main ({kernel_commit[:7]}), merged there before TheTaaJ's push was refused")
        stop(f"TheTaaJ's push was refused - another session merged first. Its numbering is undone"
             + (f"; TheKernel's main already has this batch ({kernel_commit[:7]}), its comments saying entries {span} - "
                f"if those numbers go to the other session, correct them with the next merge; this run will point at it"
                if kernel_changed else "")
             + ". Merge TheTaaJ's main into the branch, test again, and run this again")
    say(f"TheTaaJ's main is {head[:8]}")

    # ---- 6. the branches --------------------------------------------------
    for cwd in (ROOT, KERNEL) if kernel_moved else (ROOT,):
        subprocess.run(["git", "push", "-q", "origin", "--delete", branch], cwd=cwd, capture_output=True)
        subprocess.run(["git", "branch", "-q", "-D", branch], cwd=cwd, capture_output=True)
    git("submodule", "update", "-q", "kernel")
    say(f"entries {span} merged: TheTaaJ {head[:8]}" + (f", TheKernel {kernel_commit[:7]}" if kernel_moved else ""))


main()
