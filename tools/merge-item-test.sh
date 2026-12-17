#!/bin/sh
# merge-item-test.sh - tests tools/merge-item.py without touching the
# server (journal entry 125).
#
#   sh tools/merge-item-test.sh SCRATCH
#
# Makes local bare copies of TheTaaJ and TheKernel at today's mains (from
# this tree's objects), a tree cloned from them, and an item branch in
# both (a new entry, an `NNN` comment in TheKernel, a new K item). Then four
# runs, each on a fresh copy: a clean merge; TheKernel's push refused;
# TheTaaJ's push refused (a pre-push hook pushes a rival commit to main
# first); and the run after that, with main merged in. Then a batch
# (merge-item.py --batch, the night's integration branches): E, three
# entries stacked, each with its own `NNN` lines in TheKernel and
# TheTaaJ, numbered in commit order, not by name; F, the same with
# TheTaaJ's push refused; G, an entry named as one already numbered,
# refused before anything changes; H (a batch) and I (one entry), an
# entry without its `## Testing note` line, refused before anything
# changes - TheKernel's main too (merge-stop-1); J (one entry) and K (a
# batch), a check failing only on the numbered tree, the item left out
# of every lane: nothing pushed, both branches back (merge-stop-2).
# SCRATCH is any directory to work in;
# nothing outside it is written. Each check prints yes, or NO.
set -u
S=$(cd "$1" && pwd)
CI=$(cd "$(dirname "$0")/.." && pwd)

# The marker, in two pieces: merge-item.py numbers it on the lines a
# branch adds, and this file's own lines must keep it when it is merged.
M=NN; M="${M}N"; export M

# No automatic gc: one left running in the background by a merge kept the
# next case's `rm -rf` from emptying the copy (found 2026-12-11).
export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=gc.auto GIT_CONFIG_VALUE_0=0

setup() (
set -eu
TM=$(git -C "$CI" rev-parse "${MT_BASE:-origin/main}")  # MT_BASE: a branch to try as main
# TheKernel's main as TheTaaJ's main points at it, not TheKernel's own
# origin/main: the two differ between a merge's TheKernel push and its
# TheTaaJ push (full-1217's, 2026-12-17, stopped between them), and the
# items' test edits then met that kernel's own changes (merge-stop-1).
KM=$(git -C "$CI" ls-tree "$TM" kernel | awk '{print $3}')
KGIT=$(cd "$CI/kernel" && cd "$(git rev-parse --git-dir)" && pwd)
# (set -e does not stop a function run in an && list: checked by hand.)
rm -rf "$S/mt" || { sleep 3; rm -rf "$S/mt"; } || exit 1
mkdir -p "$S/mt"; cd "$S/mt"
git clone -q --bare "$(git -C "$CI" rev-parse --git-common-dir)" taaj.git
git -C taaj.git update-ref refs/heads/main "$TM"
git clone -q --bare "$KGIT" kernel.git
git -C kernel.git update-ref refs/heads/main "$KM"
git clone -q -b main "$S/mt/taaj.git" work
cd work
git config user.name The-Jat; git config user.email t@example.invalid
git config submodule.kernel.url "$S/mt/kernel.git"
git -c protocol.file.allow=always submodule update -q --init kernel
git -C kernel config user.name The-Jat; git -C kernel config user.email t@example.invalid
git -C kernel checkout -q -B mt-test
echo "# a test comment (journal entry $M)" >> kernel/kernel64/scripts/fuzz-test.sh
echo "# a test comment (journal entry $M)" >> tools/lanes-check.py
git -C kernel commit -qam "test change, entry $M"
git -C kernel push -q origin mt-test
git switch -q -c mt-test
# The versions being tested (main may not have the checkers yet).
cp "$CI/tools/merge-item.py" "$CI/tools/marker-check.py" "$CI/tools/journal-check.py" tools/
[ -e "$CI/tools/marker-check.allow" ] && cp "$CI/tools/marker-check.allow" tools/
printf '# A test entry\n\n*Journal entry #%s · a test. It keeps `%s-name.md` as it is.*\n\nSee K?-mt.\n\n## Testing note\n\nNothing.\n' "$M" "$M" > "docs/journal/$M-mt.md"
python3 - <<'PY'
import glob
p=[f for f in ['docs/who-does-what.md']+glob.glob('docs/items/*.md') if '| K189 |' in open(f).read()][0]; s=open(p).read()
i=s.index('| K189 |'); j=s.index('\n',i)
s=s[:j+1]+"| K?-mt | **A test item** | S | for merge-item's test (entry "+__import__("os").environ["M"]+") |\n"+s[j+1:]
open(p,'w').write(s)
p='docs/lanes.md'; s=open(p).read()
# After the "Not in a lane" list's line that starts so, whatever it says
# today (its text changed with the items it names, and this broke).
i=s.index("\n- E6-E8")+1; j=s.index("\n",i)+1
s=s[:j]+"- K?-mt, a test.\n"+s[j:]; open(p,'w').write(s)
PY
git add -A kernel docs tools
git commit -qm "test item, entry $M"
git push -q origin mt-test
echo "set up in $S/mt/work: TheTaaJ $(git rev-parse --short HEAD), TheKernel $(git -C kernel rev-parse --short HEAD)"
)

rival_hook() { # rival_hook GITDIR BARE: a hook that makes BARE's main move once
    cat > "$1/hooks/pre-push" <<HOOK
#!/bin/sh
[ -e "$1/rival-done" ] && exit 0
touch "$1/rival-done"
grep -q "refs/heads/main" || exit 0
# -b main: the bare copy's HEAD is whatever branch this tree had checked
# out (none, when detached) - a rival on it was no rival, the push went
# through, and C tested nothing (found 2026-12-11, night-batch-tools).
# The clone in SCRATCH, and gone after: in /tmp (mktemp -d) and never
# removed, each refused push left a 554 MB copy of TheTaaJ there, and a
# night's runs filled /tmp, a tmpfs (merge-stop-2, 2026-12-17).
d=\$(mktemp -d "$S/mt/rival.XXXXXX")
(git clone -q -b main "$2" "\$d/r" && cd "\$d/r" && git -c user.name=Rival -c user.email=r@x.invalid commit -q --allow-empty -m "a rival merge" && git push -q origin HEAD:main)
rm -rf "\$d"
exit 0
HOOK
    chmod +x "$1/hooks/pre-push"
}
fresh() { (setup) > /dev/null && cd "$S/mt/work" && git config protocol.file.allow always && git -C kernel config protocol.file.allow always \
    && git -C kernel fetch -q origin && git -C kernel merge -q --no-edit origin/main && git -C kernel push -q origin mt-test \
    && git add kernel && { git diff --cached --quiet || git commit -qm "test item: TheKernel main merged in"; } && git push -q origin mt-test; }
row="A test row: the merge script's own test"

echo "== A: clean"
fresh || exit 1
python3 tools/merge-item.py "$row"; echo "exit $?"
T=$S/mt/taaj.git; K=$S/mt/kernel.git
work() { git -C "$1" show main:docs/who-does-what.md; for f in $(git -C "$1" ls-tree --name-only main docs/items/); do git -C "$1" show "main:$f"; done; }
echo "items: $(work $T | grep -cE '^\| K[0-9]+ \| \*\*A test item')  rules untouched: $(git -C $T show main:docs/who-does-what.md | grep -c 'K?-hubs')"
echo "pointer $(git -C $T ls-tree main kernel | awk '{print substr($3,1,7)}') = kernel main $(git -C $K rev-parse --short main)"
echo "a script's comment numbered too: $(git -C $T show main:tools/lanes-check.py | grep -c "journal entry $M") left unnumbered; tree clean after: $(git status --porcelain | grep -vc bootloader)"
echo "row: $(git -C $T show main:docs/journal/README.md | grep "^| [0-9]* |" | tail -1 | grep -o "| written | .*")  second commits: $(git -C $T log --format=%s "$(git -C "$CI" rev-parse "${MT_BASE:-origin/main}")..main" | grep -c '^journal: entry')  last on main: $(git -C $T log -1 --format=%s main | cut -c1-60)"

echo "== B: TheKernel's push refused"
fresh || exit 1
before=$(git -C $S/mt/taaj.git rev-parse main); kb=$(git -C kernel rev-parse HEAD)
rival_hook "$(git -C kernel rev-parse --absolute-git-dir)" "$S/mt/kernel.git"
python3 tools/merge-item.py "$row"; echo "exit $?"
echo "TheTaaJ main unchanged: $([ "$(git -C $S/mt/taaj.git rev-parse main)" = "$before" ] && echo yes || echo NO)"
echo "TheKernel main is the rival's: $(git -C $S/mt/kernel.git log -1 --format=%s main)"
echo "kernel branch back as it was: $([ "$(git -C kernel rev-parse HEAD)" = "$kb" ] && echo yes || echo NO) on $(git -C kernel branch --show-current)"
echo "entry still unnumbered: $(ls docs/journal | grep -c '^NNN-mt.md')  tree clean: $(git status --porcelain | grep -vc bootloader)"

echo "== C: TheTaaJ's push refused"
fresh || exit 1
tb=$(git rev-parse HEAD)
rival_hook "$(git rev-parse --absolute-git-dir)" "$S/mt/taaj.git"
python3 tools/merge-item.py "$row"; echo "exit $?"
echo "TheTaaJ main is the rival's: $(git -C $S/mt/taaj.git log -1 --format=%s main)"
echo "TheKernel main has the item: $(git -C $S/mt/kernel.git log -1 --format=%s main)"
# One commit more: TheKernel's half is on its main, and the branch points
# at it (merge-item.py since entry 141; this check was older).
echo "branch back as it was, one commit more (the pointer): $([ "$(git rev-parse HEAD~1)" = "$tb" ] && echo yes || echo NO) on $(git branch --show-current)  entry still unnumbered: $(ls docs/journal | grep -c '^NNN-mt.md')  clean: $(git status --porcelain | grep -vc bootloader)"

echo "== D: after C, TheTaaJ's main merged in, and run again"
rm -f "$(git rev-parse --absolute-git-dir)/hooks/pre-push"
git fetch -q origin && git merge -q --no-edit origin/main && git push -q origin mt-test
kc=$(git -C kernel rev-parse HEAD)
python3 tools/merge-item.py "$row"; echo "exit $?"
echo "pointer $(git -C $S/mt/taaj.git ls-tree main kernel | awk '{print substr($3,1,7)}') = the item's TheKernel commit $(echo $kc | cut -c1-7)"
git -C $S/mt/taaj.git show main:docs/journal/README.md | grep "^| [0-9]* |" | tail -1 | grep -o "| written | .*"
c=$(git -C $S/mt/taaj.git show main:docs/journal/README.md | grep "^| [0-9]* |" | tail -1 | sed -n 's/.*| written | .\([0-9a-f]*\).*/\1/p')
echo "the row's commit $c is in main: $(git -C $S/mt/taaj.git merge-base --is-ancestor "$c" main && echo yes || echo NO)"
echo "second commits (journal: entry N's commits): $(git -C $S/mt/taaj.git log --format=%s "$(git -C "$CI" rev-parse "${MT_BASE:-origin/main}")..main" | grep -c '^journal: entry')"
echo "items: $(work $S/mt/taaj.git | grep -cE '^\| K[0-9]+ \| \*\*A test item')"

# ---- batches (merge-item.py --batch) -------------------------------------
yes() { if [ "$1" = "$2" ]; then echo yes; else echo "NO ($1, want $2)"; fi; }

batch() { # the item of `fresh` (mt), then two more entries stacked: aa, mm
    fresh || return 1
    # aa: an `NNN` comment in TheKernel and one in TheTaaJ; a new item
    echo "# aa's comment (journal entry $M)" >> kernel/kernel64/scripts/fuzz-test.sh
    git -C kernel commit -qam "aa, entry $M" && git -C kernel push -q origin mt-test
    echo "# aa's comment (journal entry $M)" >> tools/lanes-check.py
    printf '# The aa entry\n\nEntry %s, after mt.\n\n## Bugs\n\nNone.\n\n## Testing note\n\nNothing.\n' "$M" > "docs/journal/$M-aa.md"
    git add -A kernel docs tools && git commit -qm "aa, entry $M"
    # mm: a link to mt's entry, an `NNN` comment; its row from a row file
    echo "# mm's comment (journal entry $M)" >> tools/lanes-check.py
    printf '# The mm entry\n\nEntry %s; see [mt](%s-mt.md).\n\n## Bugs\n\nNone.\n\n## Testing note\n\nNothing.\n' "$M" "$M" > "docs/journal/$M-mm.md"
    git add -A docs tools && git commit -qm "mm, entry $M"
    git push -q origin mt-test
    printf 'mm: the mm row, from the row file\n' > "$S/mt/rows.txt"
}
readme_rows() { git -C "$S/mt/taaj.git" show main:docs/journal/README.md | grep "^| [0-9]* |" | tail -"$1"; }

echo "== E: a batch of three, TheKernel and TheTaaJ"
batch || exit 1
N=$(( $(git show origin/main:docs/journal/README.md | grep -o '^| [0-9]* |' | tr -dc '0-9\n' | sort -n | tail -1) + 1 ))
before=$(git -C $S/mt/taaj.git rev-parse main)
python3 tools/merge-item.py --batch --row-file "$S/mt/rows.txt"; echo "exit $?"
T=$S/mt/taaj.git; K=$S/mt/kernel.git
echo "numbered in commit order (mt $N, aa $((N+1)), mm $((N+2))): $(yes "$(git -C $T ls-tree --name-only main docs/journal/ | grep -E "/($N-mt|$((N+1))-aa|$((N+2))-mm)\.md$" | wc -l)" 3)"
echo "none left unnumbered: $(yes "$(git -C $T ls-tree --name-only main docs/journal/ | grep -c "/$M-")" 0)"
echo "TheKernel's lines, each its entry's: $(yes "$(git -C $K show main:kernel64/scripts/fuzz-test.sh | grep -E "^# (a test|aa's) comment" | tr -dc '0-9\n' | paste -sd,)" "$N,$((N+1))")"
echo "TheTaaJ's lines, each its entry's: $(yes "$(git -C $T show main:tools/lanes-check.py | grep -E "^# (a test|aa's|mm's) comment" | tr -dc '0-9\n' | paste -sd,)" "$N,$((N+1)),$((N+2))")"
echo "the link to mt's entry: $(yes "$(git -C $T show main:docs/journal/$((N+2))-mm.md | grep -o "($N-mt.md)")" "($N-mt.md)")"
echo "each entry its own number inside: $(yes "$(git -C $T show main:docs/journal/$((N+1))-aa.md | grep -c "Entry $((N+1)),")" 1)"
echo "three rows: $(yes "$(readme_rows 3 | cut -d'|' -f2 | tr -dc '0-9\n' | paste -sd,)" "$N,$((N+1)),$((N+2))")  titles: $(yes "$(readme_rows 2 | head -1 | grep -c '\[The aa entry\]')" 1)  row file: $(yes "$(readme_rows 1 | grep -c '\[the mm row, from the row file\]')" 1)"
echo "the item numbered: $(yes "$(work $T | grep -cE '^\| K[0-9]+ \| \*\*A test item')" 1)"
echo "pointer is TheKernel's main: $(yes "$(git -C $T ls-tree main kernel | awk '{print $3}')" "$(git -C $K rev-parse main)")"
echo "one numbering commit for the batch: $(yes "$(git -C $T log --format=%s "$before..main" | grep -c '^mt-test, entr')" 1)  clean: $(yes "$(git status --porcelain | grep -vc bootloader)" 0)"

echo "== F: a batch, TheTaaJ's push refused"
batch || exit 1
tb=$(git rev-parse HEAD)
rival_hook "$(git rev-parse --absolute-git-dir)" "$S/mt/taaj.git"
python3 tools/merge-item.py --batch; echo "exit $? (want 1)"
echo "TheTaaJ main is the rival's: $(yes "$(git -C $S/mt/taaj.git log -1 --format=%s main)" "a rival merge")"
echo "TheKernel main has the batch: $(git -C $S/mt/kernel.git log -1 --format=%s main | cut -c1-60)"
echo "branch back, one commit more (the pointer): $(yes "$(git rev-parse HEAD~1)" "$tb") on $(git branch --show-current)"
echo "entries still unnumbered: $(yes "$(ls docs/journal | grep -c "^$M-")" 3)  clean: $(yes "$(git status --porcelain | grep -vc bootloader)" 0)"
rm -f "$(git rev-parse --absolute-git-dir)/hooks/pre-push"
git fetch -q origin && git merge -q --no-edit origin/main && git push -q origin mt-test
python3 tools/merge-item.py --batch > /dev/null; echo "run again after main merged in: exit $? (want 0); rows: $(readme_rows 3 | grep -c 'entry\]')"

echo "== G: an entry named as one already numbered"
fresh || exit 1
taken=$(git ls-tree --name-only origin/main docs/journal/ | grep -E '/[0-9]+-[a-z0-9-]+\.md$' | tail -1 | sed -E 's#.*/[0-9]+-##')
printf '# Again\n\n## Bugs\n\n## Testing note\n\nx\n' > "docs/journal/$M-$taken"
git add docs && git commit -qm again && git push -q origin mt-test
before=$(git -C $S/mt/taaj.git rev-parse main)
python3 tools/merge-item.py --batch; echo "exit $? (want 1)"
echo "main unchanged: $(yes "$(git -C $S/mt/taaj.git rev-parse main)" "$before")  single path points to --batch: $(python3 tools/merge-item.py "$row" 2>&1 | grep -c -- '--batch')"

# H and I (merge-stop-1): an entry without its `## Testing note` line.
# testing-notes.py, which merge-item.py runs after numbering, stopped
# full-1217's merge there with TheKernel's main pushed and TheTaaJ's not
# (2026-12-17). Both forms must refuse before anything changes: neither
# main moves, though each branch has TheKernel commits to push.
echo "== H: a batch, one entry without its testing note"
batch || exit 1
printf '# No note\n\nEntry %s.\n\n## Tests\n\nSaid so, not as testing-notes.py reads it.\n' "$M" > "docs/journal/$M-nn.md"
git add docs && git commit -qm "nn, entry $M" && git push -q origin mt-test
tm=$(git -C $S/mt/taaj.git rev-parse main); km=$(git -C $S/mt/kernel.git rev-parse main)
python3 tools/merge-item.py --batch > "$S/mt/h.out" 2>&1; echo "exit $? (want 1)"
echo "names the entry: $(yes "$(grep -c "$M-nn.md: no '## Testing note' line" "$S/mt/h.out")" 1)"
echo "TheTaaJ main unchanged: $(yes "$(git -C $S/mt/taaj.git rev-parse main)" "$tm")  TheKernel main unchanged: $(yes "$(git -C $S/mt/kernel.git rev-parse main)" "$km")"
echo "nothing numbered: $(yes "$(ls docs/journal | grep -c "^$M-")" 4)  clean: $(yes "$(git status --porcelain | grep -vc bootloader)" 0)"

echo "== I: one entry, without its testing note"
fresh || exit 1
printf '# A test entry\n\n*Journal entry #%s · a test.*\n\n## Tests\n\nNothing.\n' "$M" > "docs/journal/$M-mt.md"
git add docs && git commit -qm "mt's note named otherwise" && git push -q origin mt-test
tm=$(git -C $S/mt/taaj.git rev-parse main); km=$(git -C $S/mt/kernel.git rev-parse main)
python3 tools/merge-item.py "$row" > "$S/mt/i.out" 2>&1; echo "exit $? (want 1)"
echo "names the entry: $(yes "$(grep -c "$M-mt.md: no '## Testing note' line" "$S/mt/i.out")" 1)"
echo "TheTaaJ main unchanged: $(yes "$(git -C $S/mt/taaj.git rev-parse main)" "$tm")  TheKernel main unchanged: $(yes "$(git -C $S/mt/kernel.git rev-parse main)" "$km")"
echo "still unnumbered: $(yes "$(ls docs/journal | grep -c "^$M-mt.md")" 1)  clean: $(yes "$(git status --porcelain | grep -vc bootloader)" 0)"

# J (one entry) and K (a batch), merge-stop-2: a check that can only run
# on the numbered tree - lanes-check.py here, the item left out of every
# lane - fails. Until merge-stop-2 TheKernel's main was pushed before
# TheTaaJ's commit was made and checked, so a failure there left the two
# mains apart, as full-1217's merge was left (2026-12-17). Now both
# commits are made and checked first: neither main moves, and both
# branches are back as they were.
drop_lane() { python3 -c "p='docs/lanes.md'; s=open(p).read(); assert '- K?-mt, a test.\n' in s; open(p,'w').write(s.replace('- K?-mt, a test.\n',''))" \
    && git add docs && git commit -qm "K?-mt left out of the lanes" && git push -q origin mt-test; }
echo "== J: one entry, a check failing only once numbered"
fresh || exit 1
drop_lane || exit 1
tb=$(git rev-parse HEAD); kb=$(git -C kernel rev-parse HEAD)
tm=$(git -C $S/mt/taaj.git rev-parse main); km=$(git -C $S/mt/kernel.git rev-parse main)
python3 tools/merge-item.py "$row" > "$S/mt/j.out" 2>&1; echo "exit $? (want 1)"
echo "says nothing was pushed: $(yes "$(grep -c 'Nothing was pushed' "$S/mt/j.out")" 1)"
echo "TheTaaJ main unchanged: $(yes "$(git -C $S/mt/taaj.git rev-parse main)" "$tm")  TheKernel main unchanged: $(yes "$(git -C $S/mt/kernel.git rev-parse main)" "$km")"
echo "branch back: $(yes "$(git rev-parse HEAD)" "$tb") on $(git branch --show-current)  kernel branch back: $(yes "$(git -C kernel rev-parse HEAD)" "$kb") on $(git -C kernel branch --show-current)"
echo "kernel's local main is origin's: $(yes "$(git -C kernel rev-parse main)" "$(git -C kernel rev-parse origin/main)")  still unnumbered: $(yes "$(ls docs/journal | grep -c "^$M-mt.md")" 1)  clean: $(yes "$(git status --porcelain | grep -vc bootloader)" 0)"

echo "== K: a batch, a check failing only once numbered"
batch || exit 1
drop_lane || exit 1
tb=$(git rev-parse HEAD); kb=$(git -C kernel rev-parse HEAD)
tm=$(git -C $S/mt/taaj.git rev-parse main); km=$(git -C $S/mt/kernel.git rev-parse main)
python3 tools/merge-item.py --batch > "$S/mt/k.out" 2>&1; echo "exit $? (want 1)"
echo "says nothing was pushed: $(yes "$(grep -c 'Nothing was pushed' "$S/mt/k.out")" 1)"
echo "TheTaaJ main unchanged: $(yes "$(git -C $S/mt/taaj.git rev-parse main)" "$tm")  TheKernel main unchanged: $(yes "$(git -C $S/mt/kernel.git rev-parse main)" "$km")"
echo "branch back: $(yes "$(git rev-parse HEAD)" "$tb") on $(git branch --show-current)  kernel branch back: $(yes "$(git -C kernel rev-parse HEAD)" "$kb") on $(git -C kernel branch --show-current)"
echo "still unnumbered: $(yes "$(ls docs/journal | grep -c "^$M-")" 3)  clean: $(yes "$(git status --porcelain | grep -vc bootloader)" 0)"
echo "no rival clone left behind: $(yes "$(ls -d "$S"/mt/rival.* 2>/dev/null | wc -l)" 0)"
