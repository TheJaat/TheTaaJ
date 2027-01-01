#!/usr/bin/env python3
"""tools/quick-test.py [RANGE] [--run] - a branch's own quick test: the
checks, host tests and test64 parts its changes can break, with what
they will take; and with --run, run them (quick-tests-1).

    python3 tools/quick-test.py                      origin/main...HEAD
    python3 tools/quick-test.py origin/k180-hib-1    origin/main...that
    python3 tools/quick-test.py BASE..BRANCH         (.. or ...: both mean
                                                      since their merge base)
    python3 tools/quick-test.py RANGE --run [--keep-going] [--wide]
                                        [--outside] [--tree=DIR]
    python3 tools/quick-test.py --check-map          the map's coverage guard
    python3 tools/quick-test.py --self-test SCRATCH  its own tests, in SCRATCH

Why: test64 is about 334 parts, a day or more on a shared machine, and a
batch of branches that fails costs more days finding which branch broke
it. A branch's quick test catches a bad branch before it joins a batch.
It is not the whole test64: that is still each batch's.

What it reads. The changed files: TheTaaJ's between the merge base and
BRANCH, the kernel's between its pointers (from the merge base of the
two kernels, as TheTaaJ's), and the bootloader's pointer as the one path
`bootloader`. The Makefile and the test scripts as BRANCH has them; the
map (tools/test-map.txt) and the times as this tree has them.

Why a part is chosen - each said with the part:
  direct  - a line of tools/test-map.txt matches the file;
          - the part is new in TEST64_PARTS, or a line of its rule changed;
          - its rule names the file, or a variable set to it
            (tools/touched-parts.py's reasons, taken from it);
          - its script types, or its rule names, a program the branch
            changed (user/src/bin/NAME, libc/programs/NAME.c, sh);
          - the part is named after the kernel file or program (numa.rs:
            numa64-test, aarch64-numa-test);
  via     - a script that runs the changed script or helper;
          - a Makefile target or variable the part's build needs;
          - a program or crate that uses a changed crate (its Cargo.toml
            path dependency, and `CRATE::` in its files), or a shared
            module (user/src/bin/common/X.rs).
A changed file nothing chose a part for gets @default, and is listed as
unmapped: the map wants a line for it.

The plan runs every direct part, and the via parts when there are at
most WIDE (40) of them; past that they are listed, not run (--wide runs
them too): a change to a helper under every boot is the whole test64's.
Parts outside test64 (other CPUs' boots) are listed; --outside runs them.

Host tests: the lines of the Makefile's kernel64-test for each crate
changed or using a changed crate, the libc-test when libc changed, and
tools/coverage.py for those crates with a floor. Checks: ready-check.py
(the journal, lanes, conflict markers, Cargo.lock files, toolchains),
and idl-check when idl/, protocols/ or the idl tool changed.

--run (with BRANCH checked out in the tree, --tree=DIR or this one): the
checks, the host tests under the build lock, one build of every part's
prerequisites under the build lock, then each part alone under the
test64 and build locks - the shared machine's rules:
    flock /tmp/taaj-build.lock systemd-run --user --scope -q -p CPUQuota=400%
        -p IOWeight=50 -p MemoryMax=4G nice -n 15 make -j4 ...
    flock /tmp/taaj-test64.lock flock /tmp/taaj-build.lock nice -n 19 make PART
It stops at the first failure (--keep-going: not), and writes
build/quick-test/summary.txt and each step's log beside it, and each
part's seconds to build/quick-test/times, which later plans read first.

The estimate: each part's seconds from build/quick-test/times, then the
tree's build/test64-times (the last make test64's), then
tools/test-times.txt (a full test64, 12 parts at a time: alone, a part
is quicker). A time over an hour is a stalled record and is not used.
"""
import fnmatch
import os
import re
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
WIDE = 40
DEFAULT_PART_SECONDS = 300
DEFAULT_HOST_SECONDS = 60
STALE_SECONDS = 3600
BUILD_LOCK = ["flock", "/tmp/taaj-build.lock", "systemd-run", "--user", "--scope", "-q",
              "-p", "CPUQuota=400%", "-p", "IOWeight=50", "-p", "MemoryMax=4G", "nice", "-n", "15"]
# Every step runs in a memory-capped scope, so that no one step can take
# the shared machine down (2027-01-01: WSL went down to the OOM killer,
# set off by a 5.4 GB python3 - this tool's own planner, in a bug since
# fixed; quick-tests-1's Bugs, 7). A boot's QEMU gets 6 GB: test64's
# largest guest is bigmem's 4 GB (i686-test's 8 GB is outside test64).
BOOT_LOCK = ["flock", "/tmp/taaj-test64.lock", "flock", "/tmp/taaj-build.lock", "systemd-run", "--user", "--scope", "-q",
             "-p", "MemoryMax=6G", "-p", "IOWeight=50", "nice", "-n", "19"]
CHECK_SCOPE = ["systemd-run", "--user", "--scope", "-q", "-p", "MemoryMax=2G", "nice", "-n", "15"]
# The planner's own heap: a Makefile's expansion running away fails here,
# alone, with a MemoryError, not in the OOM killer.
PLANNER_DATA_MAX = 3 << 30


def limit_self():
    import resource
    soft, hard = resource.getrlimit(resource.RLIMIT_DATA)
    if soft == resource.RLIM_INFINITY or soft > PLANNER_DATA_MAX:
        resource.setrlimit(resource.RLIMIT_DATA, (PLANNER_DATA_MAX, hard))


def unlimit_child():
    """For the programs run: the planner's own cap is not theirs (their
    scopes cap them)."""
    import resource
    resource.setrlimit(resource.RLIMIT_DATA, (resource.getrlimit(resource.RLIMIT_DATA)[1],) * 2)
# A file's stem that names nothing in particular.
STEM_STOP = {"mod", "lib", "main", "test", "tests", "boot", "common", "user", "util", "arch", "config",
             "build", "entry", "context", "spec", "smp", "mmu", "timer", "traps", "controller", "energy"}


# ---- git ---------------------------------------------------------------------

class Git:
    """One repository (TheTaaJ, or the kernel module) read at revisions."""

    def __init__(self, path):
        self.path = path

    def run(self, *args, check=True):
        done = subprocess.run(["git", *args], cwd=self.path, capture_output=True, text=True, preexec_fn=unlimit_child)
        if check and done.returncode != 0:
            raise RuntimeError(f"git {' '.join(args)} (in {self.path}): {done.stderr.strip()}")
        return done.stdout if done.returncode == 0 else None

    def has(self, rev):
        return rev and self.run("cat-file", "-e", rev + "^{commit}", check=False) is not None

    def rev(self, name):
        return self.run("rev-parse", "--verify", "-q", name + "^{commit}").strip()

    def show(self, rev, path):
        return self.run("show", f"{rev}:{path}", check=False)

    def read_many(self, rev, paths):
        """{path: text} of PATHS at REV, in one git cat-file."""
        if not paths:
            return {}
        done = subprocess.run(["git", "cat-file", "--batch"], cwd=self.path, capture_output=True,
                              input="".join(f"{rev}:{p}\n" for p in paths).encode(), preexec_fn=unlimit_child)
        if done.returncode != 0:
            raise RuntimeError(f"git cat-file --batch at {rev} (in {self.path}): {done.stderr.decode(errors='replace').strip()}")
        out, data, i = {}, done.stdout, 0
        for p in paths:
            end = data.index(b"\n", i)
            head = data[i:end].split()
            i = end + 1
            if len(head) == 3:   # any object has a body; only a blob's is kept
                size = int(head[2])
                if head[1] == b"blob":
                    out[p] = data[i:i + size].decode("utf-8", "replace")
                i += size + 1
        return out

    def files(self, rev):
        return self.run("ls-tree", "-r", "--name-only", rev).split("\n")[:-1]

    def pointer(self, rev, path):
        out = self.run("ls-tree", rev, path).split()
        return out[2] if len(out) >= 3 and out[1] == "commit" else None

    def merge_base(self, a, b):
        out = self.run("merge-base", a, b, check=False)
        return out.strip() if out else None

    def grep(self, rev, word, paths, regex=None):
        """Files at REV under PATHS holding WORD (a whole word), or REGEX."""
        args = ["grep", "-l"]
        args += ["-E", "-e", regex] if regex else ["-w", "-F", "-e", word]
        out = self.run(*args, rev, "--", *paths, check=False) or ""
        return [line.split(":", 1)[1] for line in out.split("\n") if ":" in line]


# ---- the Makefile ------------------------------------------------------------

class Makefile:
    """The rules, variables and test64 parts of one Makefile's text.

    Every place a name is set or a target's rule is, is kept: a variable
    set again (`+=`, an `else` branch) or a target with two rules (the
    `ifneq (HAVE_LLDB)` pattern: a FAIL rule, then the real one) is
    claimed by each of its lines, and a variable's value is every
    branch's joined. A `define` is a variable (used by `$(call NAME,...)`),
    a pattern rule is kept as a pattern, a target-specific variable line
    (`std64-test: TEST_LIBC_PACKAGE = yes`) belongs to its targets. A
    changed line none of them claims is said by unclaimed()."""

    ASSIGN = re.compile(r"^(?:export\s+|override\s+)?([A-Za-z_][A-Za-z0-9_.-]*)\s*(::=|:=|\?=|\+=|!=|=)\s*(.*)$")
    CONDITIONAL = re.compile(r"^\s*(ifeq|ifneq|ifdef|ifndef|else|endif)\b")

    def __init__(self, text):
        self.text = text
        self.lines = text.split("\n")
        self.vars = {}        # name: value, as make has it at the end
        self.others = {}      # name: [values of its other settings]
        self.var_lines = {}   # name: [(first line, last line)]
        self.rules = {}       # target: (first line, last line, every rule's text, prerequisites)
        self.extents = {}     # target: [(first line, last line)], its rules and its own variables
        self.patterns = []    # (target pattern, first line, last line, text, prerequisites)
        self.claimed = []     # (first, last): lines that are no one's rule (.PHONY and the like)
        self._parse()

    def _joined(self, i):
        """The logical line at I (backslash continuations joined) and the
        index after it."""
        parts, j = [], i
        while j < len(self.lines):
            line = self.lines[j]
            j += 1
            if line.endswith("\\"):
                parts.append(line[:-1])
            else:
                parts.append(line)
                break
        return " ".join(parts), j

    def _set(self, name, value, first, last, append):
        # Expanded as make would (the last setting wins, += appends); the
        # other settings (an `else` branch) are kept apart in `others`, only
        # searched, never expanded: joining them into the value made
        # self-referring variables expand exponentially (quick-tests-1's
        # Bugs, 7).
        # In an else branch, the first branch's value is kept (the usual
        # case is `ifeq ($(HAVE_CC),yes) ... else X = (empty) endif`: the
        # tool's answer should be the build that has the thing).
        old = self.vars.get(name)
        if old is not None and not append and old != value and any(self._else):
            self.others.setdefault(name, []).append(value)
        else:
            if old is not None and not append and old != value:
                self.others.setdefault(name, []).append(old)
            self.vars[name] = (old + " " + value) if old and append else value
        self.var_lines.setdefault(name, []).append((first, last))

    def _parse(self):
        i = 0
        self._else = []   # for each open conditional: in its else branch?
        while i < len(self.lines):
            line = self.lines[i]
            c = self.CONDITIONAL.match(line)
            if c and not line.startswith("\t"):
                if c.group(1) == "endif":
                    self._else = self._else[:-1]
                elif c.group(1) == "else":
                    if self._else:
                        self._else[-1] = True
                else:
                    self._else.append(False)
            if not line or line.startswith("\t") or line.startswith("#") or self.CONDITIONAL.match(line) \
                    or line.startswith(("include ", "-include", "vpath", "export ", "unexport ")) and "=" not in line:
                i += 1
                continue
            m = re.match(r"^define\s+([A-Za-z_][A-Za-z0-9_.-]*)", line)
            if m:
                j = i + 1
                while j < len(self.lines) and not self.lines[j].startswith("endef"):
                    j += 1
                self._set(m.group(1), "\n".join(self.lines[i + 1:j]), i + 1, j + 1, False)
                i = j + 1
                continue
            text, j = self._joined(i)
            m = self.ASSIGN.match(text)
            if m and ":" not in text.split("=", 1)[0].rstrip(":+?!"):
                self._set(m.group(1), m.group(3).strip(), i + 1, j, m.group(2) == "+=")
                i = j
                continue
            head = re.match(r"^([^:=#]+?)\s*::?(?!=)(.*)$", text)
            if not head:
                i = j
                continue
            rest = head.group(2)
            targets = self.expand(head.group(1)).split()
            # A target-specific variable (`a b: PATH := ...`): its targets' line.
            if self.ASSIGN.match(rest.strip()) and not re.match(r"^\s*[\w./$()%-]+\s*:(?!=)", rest):
                for target in targets:
                    self.extents.setdefault(target, []).append((i + 1, j))
                i = j
                continue
            # A static pattern rule: T: PAT: PREREQS (not a `$(X:a=b)` reference).
            if re.match(r"^\s*[^\s$]*%[^\s]*\s*:", rest):
                rest = rest.split(":", 1)[1]
            k = j
            while k < len(self.lines):
                nxt = self.lines[k]
                if nxt.startswith("\t") or self.CONDITIONAL.match(nxt):
                    k += 1
                    continue
                if nxt.strip() == "" or nxt.startswith("#"):
                    ahead = k
                    while ahead < len(self.lines) and (self.lines[ahead].strip() == "" or self.lines[ahead].startswith("#")):
                        ahead += 1
                    if ahead < len(self.lines) and self.lines[ahead].startswith("\t"):
                        k = ahead
                        continue
                break
            # Trailing conditional lines belong to what follows, not this rule.
            # (only an opener: a trailing else or endif closes the rule's own)
            while k > j and re.match(r"^\s*(ifeq|ifneq|ifdef|ifndef)\b", self.lines[k - 1]):
                k -= 1
            body = "\n".join(self.lines[i:k])
            prereqs = self.expand(rest.replace("|", " ")).split()
            special = [t for t in targets if t.startswith(".") and "/" not in t]
            if special:
                # .PHONY and the like: claimed, nobody's rule - the first
                # .PHONY lists 172 targets, and a branch adding its new
                # test there is not a change to all of them (the second
                # code review). The new test is chosen by its own rule.
                self.claimed.append((i + 1, k))
                i = k
                continue
            for target in targets:
                if "%" in target:
                    self.patterns.append((target, i + 1, k, body, prereqs))
                    continue
                self.extents.setdefault(target, []).append((i + 1, k))
                if target in self.rules:
                    first, last, old_text, old_pre = self.rules[target]
                    self.rules[target] = (first, last, old_text + "\n" + body, old_pre + prereqs)
                else:
                    self.rules[target] = (i + 1, k, body, prereqs)
            i = k

    EXPAND_MAX = 1 << 20   # a value this long is a runaway expansion, not a Makefile's

    def _var(self, name, depth):
        """NAME's value, expanded; a name already being expanded (X = $(X) y)
        gives nothing rather than recursing."""
        active = self.__dict__.setdefault("_active", set())
        if name in active:
            return ""
        active.add(name)
        try:
            return self.expand(self.vars.get(name, ""), depth + 1)
        finally:
            active.discard(name)

    def expand(self, text, depth=0):
        """Variables and the few functions the rules use, expanded. An $(if)
        gives both branches (the most parts); $(shell), $(wildcard) and
        functions not known here give nothing."""
        if depth > 20 or "$" not in text:
            return text
        out, i = [], 0
        while i < len(text):
            c = text[i]
            if c != "$" or i + 1 >= len(text):
                out.append(c)
                i += 1
                continue
            opener = text[i + 1]
            if opener not in "({":
                out.append("" if opener != "$" else "$")
                i += 2
                continue
            closer = ")" if opener == "(" else "}"
            level, j = 1, i + 2
            while j < len(text) and level:
                if text[j] == opener:
                    level += 1
                elif text[j] == closer:
                    level -= 1
                j += 1
            out.append(self._call(text[i + 2:j - 1], depth))
            i = j
            if sum(map(len, out)) > self.EXPAND_MAX:
                raise RuntimeError(f"Makefile: expanding {text[:60]!r} passed {self.EXPAND_MAX} bytes")
        return "".join(out)

    def _args(self, text):
        args, level, cur = [], 0, []
        for c in text:
            if c in "({":
                level += 1
            elif c in ")}":
                level -= 1
            if c == "," and level == 0:
                args.append("".join(cur))
                cur = []
            else:
                cur.append(c)
        args.append("".join(cur))
        return args

    def _call(self, inner, depth):
        m = re.match(r"^([a-z-]+)\s+(.*)$", inner, re.S)
        if m and m.group(1) in ("if", "addprefix", "addsuffix", "notdir", "filter", "filter-out", "strip",
                                "sort", "patsubst", "subst", "shell", "wildcard", "foreach", "abspath",
                                "dir", "basename", "realpath", "call", "or", "and", "firstword", "words"):
            fn, args = m.group(1), self._args(m.group(2))
            ex = [self.expand(a, depth + 1) for a in args]
            if fn == "if":
                return " ".join(ex[1:])
            if fn == "addprefix" and len(ex) == 2:
                return " ".join(ex[0].strip() + w for w in ex[1].split())
            if fn == "addsuffix" and len(ex) == 2:
                return " ".join(w + ex[0].strip() for w in ex[1].split())
            if fn == "notdir":
                return " ".join(os.path.basename(w) for w in ex[0].split())
            if fn in ("filter", "filter-out") and len(ex) == 2:
                return ex[1]
            if fn in ("strip", "sort", "abspath", "realpath"):
                return ex[0]
            if fn == "patsubst" and len(ex) == 3:
                return " ".join(self._subst_ref(w, ex[0].strip(), ex[1].strip()) for w in ex[2].split())
            if fn == "subst" and len(ex) == 3:
                return ex[2].replace(ex[0], ex[1])
            return ""
        m = re.match(r"^([A-Za-z_][A-Za-z0-9_]*):(.*)=(.*)$", inner)
        if m:
            value = self._var(m.group(1), depth)
            return " ".join(self._subst_ref(w, m.group(2), m.group(3)) for w in value.split())
        name = self.expand(inner, depth + 1)
        return self._var(name, depth)

    @staticmethod
    def _subst_ref(word, pattern, replacement):
        if "%" not in pattern:
            pattern, replacement = "%" + pattern, "%" + replacement
        pre, post = pattern.split("%", 1)
        if word.startswith(pre) and word.endswith(post) and len(word) >= len(pre) + len(post):
            stem = word[len(pre):len(word) - len(post)]
            return replacement.replace("%", stem, 1)
        return word

    def parts(self):
        value = self.vars.get("TEST64_PARTS", "")
        return self.expand(value).split()

    def rule_of_line(self, number):
        """The targets (and target patterns) whose rules or own variables
        hold line NUMBER (1-based)."""
        found = [t for t, spans in self.extents.items() if any(a <= number <= b for a, b in spans)]
        found += [pat for pat, a, b, _, _ in self.patterns if a <= number <= b]
        return found

    def var_of_line(self, number):
        return [n for n, spans in self.var_lines.items() if any(a <= number <= b for a, b in spans)]

    def unclaimed(self, number):
        """Whether line NUMBER is code no rule, variable or define holds: a
        conditional, an include, a line this parser does not read."""
        if number < 1 or number > len(self.lines):
            return False
        line = self.lines[number - 1]
        if not line.strip() or line.lstrip().startswith("#"):
            return False
        if any(a <= number <= b for a, b in self.claimed):
            return False
        return not self.rule_of_line(number) and not self.var_of_line(number)

    def texts(self):
        """(target or $(name), text) of every rule, pattern rule and
        define: where a file or program can be named."""
        out = [(t, r[2]) for t, r in self.rules.items()]
        out += [(pat, text) for pat, _, _, text, _ in self.patterns]
        out += [(f"$({n})", v) for n, v in self.vars.items() if "\n" in v]
        out += [(f"$({n})", v) for n, vs in self.others.items() for v in vs]
        return out

    def direct_users_of_var(self, name):
        """The targets whose own rule text names $(NAME) or $(call NAME,...)."""
        use = re.compile(r"\$[({](?:call\s+)?" + re.escape(name) + r"[:,)}\s]")
        found = {t for t, r in self.rules.items() if use.search(r[2])}
        for t, spans in self.extents.items():
            if any(use.search("\n".join(self.lines[a - 1:b])) for a, b in spans):
                found.add(t)
        return found

    def users_of_var(self, name, seen=None):
        """The targets whose rule uses $(NAME) or $(call NAME,...),
        directly or through other variables and defines."""
        seen = seen if seen is not None else set()
        if name in seen:
            return set()
        seen.add(name)
        use = re.compile(r"\$[({](?:call\s+)?" + re.escape(name) + r"[:,)}\s]")
        targets = {t for t, r in self.rules.items() if use.search(r[2])}
        targets |= {pat for pat, _, _, text, prereqs in self.patterns if use.search(text)}
        for t, spans in self.extents.items():
            if any(use.search("\n".join(self.lines[a - 1:b])) for a, b in spans):
                targets.add(t)
        for other, value in list(self.vars.items()) + [(n, v) for n, vs in self.others.items() for v in vs]:
            if use.search(value):
                targets |= self.users_of_var(other, seen)
        return targets

    def needing(self, targets):
        """Every target whose prerequisites reach one of TARGETS (a target
        pattern reaches the prerequisites it matches)."""
        back = {}
        for t, r in self.rules.items():
            for p in r[3]:
                back.setdefault(p, set()).add(t)
        for pat, _, _, _, prereqs in self.patterns:
            for p in prereqs:
                back.setdefault(p, set()).add(pat)
        pats = [(t, re.compile("^" + re.escape(t).replace("%", ".+") + "$")) for t, *_ in self.patterns]
        found, todo = set(targets), list(targets)
        while todo:
            t = todo.pop()
            ups = set(back.get(t, ()))
            if "%" in t:
                rx = next((r for p, r in pats if p == t), None)
                ups |= {u for p, us in back.items() if rx and rx.match(p) for u in us}
            for up in ups:
                if up not in found:
                    found.add(up)
                    todo.append(up)
        return found

    def host_tests(self):
        """kernel64-test's recipe lines, by the directory each runs in:
        {dir: [line, ...]}; 'libc-test' for the $(MAKE) libc-test line;
        'ps-leftovers' for check-boot.sh's own test."""
        rule = self.rules.get("kernel64-test")
        found = {}
        if not rule:
            return found
        for line in rule[2].split("\n")[1:]:
            line = line.strip()
            if line.startswith("@#") or not line:
                continue
            m = re.match(r"^cd (\S+) && (.*)$", line)
            if m:
                found.setdefault(self.expand(m.group(1)), []).append(line)
            elif "libc-test" in line:
                found.setdefault("libc-test", []).append(line)
            elif "ps-leftovers-test.sh" in line:
                found.setdefault("ps-leftovers", []).append(line)
        return found


# ---- the map -----------------------------------------------------------------

class TestMap:
    """tools/test-map.txt: patterns to targets, and the groups."""

    def __init__(self, text):
        self.groups, self.lines, self.problems = {}, [], []
        for number, raw in enumerate(text.split("\n"), 1):
            line = raw.split("#", 1)[0].strip() if not raw.lstrip().startswith("#") else ""
            if not line:
                continue
            m = re.match(r"^@([\w-]+)\s*=\s*(.*)$", line)
            if m:
                if m.group(1) in self.groups:
                    self.problems.append(f"test-map.txt:{number}: @{m.group(1)} defined twice")
                self.groups[m.group(1)] = self._resolve(m.group(2).split(), number)
                continue
            words = line.split()
            if len(words) < 2:
                self.problems.append(f"test-map.txt:{number}: a pattern with no targets: {line}")
                continue
            self.lines.append((number, words[0], self._regex(words[0]), words[1:]))

    def _resolve(self, words, number):
        out = []
        for w in words:
            if w.startswith("@"):
                if w[1:] not in self.groups:
                    self.problems.append(f"test-map.txt:{number}: {w} is not defined above its use")
                    continue
                out += self.groups[w[1:]]
            else:
                out.append(w)
        return out

    @staticmethod
    def _regex(pattern):
        if pattern.endswith("/"):
            return re.compile(re.escape(pattern) + ".*$")
        out, i = [], 0
        while i < len(pattern):
            if pattern.startswith("**/", i):
                out.append("(?:.*/)?")
                i += 3
            elif pattern.startswith("**", i):
                out.append(".*")
                i += 2
            elif pattern[i] == "*":
                out.append("[^/]*")
                i += 1
            elif pattern[i] == "?":
                out.append("[^/]")
                i += 1
            else:
                out.append(re.escape(pattern[i]))
                i += 1
        return re.compile("".join(out) + "$")

    def targets(self, words, number=0):
        """A line's targets, groups resolved; '-' and '!full' left as they are."""
        return self._resolve(words, number)

    def match(self, path):
        """[(line number, pattern, targets)] of every line PATH matches."""
        return [(n, p, self.targets(words, n)) for n, p, rx, words in self.lines if rx.match(path)]

    def named(self):
        """Every target the map names, through its groups and lines."""
        found = set()
        for members in self.groups.values():
            found |= set(members)
        for n, _, _, words in self.lines:
            found |= set(self.targets(words, n))
        return found - {"-", "!full"}


def check_map(test_map, makefile):
    """The coverage guard: every test64 part is named in the map, and every
    target the map names is one the Makefile has."""
    problems = list(test_map.problems)
    named = test_map.named()
    parts = makefile.parts()
    for part in parts:
        if part not in named:
            problems.append(f"{part}: a test64 part the map does not name (tools/test-map.txt)")
    for target in sorted(named):
        if target not in makefile.rules:
            problems.append(f"{target}: named in the map, but no Makefile target")
    return problems, len(parts)


# ---- what a change chooses -----------------------------------------------------

class Change:
    """The files a range changed, in TheTaaJ and the kernel."""

    def __init__(self, repo, spec, kernel=None):
        self.repo = repo
        self.kernel = kernel or Git(os.path.join(repo.path, "kernel"))
        self.notes = []
        if "..." in spec:
            base, branch = spec.split("...", 1)
        elif ".." in spec:
            base, branch = spec.split("..", 1)
        else:
            base, branch = "origin/main", spec
        base, branch = base or "origin/main", branch or "HEAD"
        self.base_name, self.branch_name = base, branch
        self.base, self.branch = repo.rev(base), repo.rev(branch)
        self.merge_base = repo.merge_base(self.base, self.branch)
        if not self.merge_base:
            raise RuntimeError(f"{base} and {branch} have no merge base")
        self.files = set(p for p in repo.run("diff", "--no-renames", "--no-ext-diff", "--name-only", self.merge_base, self.branch).split("\n") if p)
        self.files.discard("kernel")
        self.files.discard("bootloader")
        self.kernel_range = None
        self.kernel_new = repo.pointer(self.branch, "kernel")
        old = repo.pointer(self.base, "kernel")
        if self.kernel_new and old and self.kernel_new != old and self.kernel_new != repo.pointer(self.merge_base, "kernel"):
            if not (self.kernel.has(self.kernel_new) and self.kernel.has(old)):
                # Guessing would hide the abi's full test and the kernel's
                # host tests (the code review of quick-tests-1): stop.
                raise RuntimeError(f"the kernel's commits {old[:10]} or {self.kernel_new[:10]} are not in kernel/: "
                                   "its changes are not known (git -C kernel fetch)")
            else:
                start = self.kernel.merge_base(old, self.kernel_new) or old
                if start != self.kernel_new:
                    self.kernel_range = (start, self.kernel_new)
                    for f in self.kernel.run("diff", "--no-renames", "--no-ext-diff", "--name-only", start, self.kernel_new).split("\n"):
                        if f:
                            self.files.add("kernel/" + f)
        new_bl = repo.pointer(self.branch, "bootloader")
        if new_bl and new_bl not in (repo.pointer(self.base, "bootloader"), repo.pointer(self.merge_base, "bootloader")):
            self.files.add("bootloader")
        if not self.kernel.has(self.kernel_new or ""):
            self.kernel_new = None

    def read(self, path):
        """A file as BRANCH has it (the kernel's as its pointer has it)."""
        cache = self.__dict__.setdefault("_read", {})
        if path not in cache:
            if path.startswith("kernel/") and self.kernel_new:
                cache[path] = self.kernel.show(self.kernel_new, path[len("kernel/"):])
            else:
                cache[path] = self.repo.show(self.branch, path)
        return cache[path]

    def grep(self, word, paths, regex=None):
        """Files at BRANCH under PATHS (TheTaaJ's and kernel/...) holding WORD."""
        own = [p for p in paths if not p.startswith("kernel/")]
        kern = [p[len("kernel/"):] for p in paths if p.startswith("kernel/")]
        found = self.repo.grep(self.branch, word, own, regex=regex) if own else []
        if kern and self.kernel_new:
            found += ["kernel/" + f for f in self.kernel.grep(self.kernel_new, word, kern, regex=regex)]
        return found

    def read_many(self, paths):
        own = [p for p in paths if not p.startswith("kernel/")]
        out = self.repo.read_many(self.branch, own)
        kern = [p[len("kernel/"):] for p in paths if p.startswith("kernel/")]
        if kern and self.kernel_new:
            out.update({"kernel/" + p: t for p, t in self.kernel.read_many(self.kernel_new, kern).items()})
        return out

    def makefile_changed_lines(self):
        out = self.repo.run("diff", "--no-renames", "--no-ext-diff", "--no-color", "-U0", self.merge_base, self.branch, "--", "Makefile")
        lines = set()
        for m in re.finditer(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@", out, re.M):
            start, count = int(m.group(1)), int(m.group(2) if m.group(2) is not None else 1)
            lines.update(range(start, start + count) if count else (start, start + 1))
        return lines


def crate_dirs(change, files):
    """{crate directory: {the name its code calls a dependency by: that
    crate's directory}} for every Cargo.toml at BRANCH (TheTaaJ's and the
    kernel's), path dependencies only. The name: the dependency's own key
    when it renames (`taaj = { package = "user", ... }`), else the
    dependency's [lib] name (user's is taaj), else its key."""
    tomls = [f for f in files if f.endswith("/Cargo.toml")]
    texts = {os.path.dirname(t): text for t, text in change.read_many(tomls).items()}
    lib_names = {}
    for here, text in texts.items():
        m = re.search(r'^\[lib\][^\[]*?^name\s*=\s*"([^"]+)"', text, re.M | re.S)
        if m:
            lib_names[here] = m.group(1).replace("-", "_")
    crates = {}
    for here, text in texts.items():
        deps = {}
        for m in re.finditer(r'^\s*([A-Za-z0-9_-]+)\s*=\s*\{([^}]*)\}', text, re.M):
            path = re.search(r'path\s*=\s*"([^"]+)"', m.group(2))
            if not path:
                continue
            target = os.path.normpath(os.path.join(here, path.group(1)))
            key = m.group(1) if "package" in m.group(2) else lib_names.get(target, m.group(1))
            deps[key.replace("-", "_")] = target
        crates[here] = deps
    return crates, lib_names


def crate_of(path, crates):
    best = None
    for crate in crates:
        if crate and (path == crate or path.startswith(crate + "/")) and (best is None or len(crate) > len(best)):
            best = crate
    return best


ALL = "*"
HOST_ONLY = re.compile(r"/(tests|benches|examples)/|/tests\.rs$")


def unit_of(crate, path):
    """What of CRATE a changed PATH is to the crates that use it: ALL (its
    lib.rs, Cargo.toml, build.rs), a module (src/M.rs, src/M/...), or None
    (its tests, docs, scripts - and user's programs, which no crate uses)."""
    rel = path[len(crate) + 1:]
    if crate == "user" and rel.startswith("src/bin/"):
        return None
    if rel in ("Cargo.toml", "build.rs", "src/lib.rs"):
        return ALL
    m = re.match(r"src/([A-Za-z0-9_]+)(?:\.rs$|/)", rel)
    if m:
        return ALL if m.group(1) in ("lib", "main") else m.group(1)
    return None


def host_relevant(crate, path):
    """Whether a changed file can change CRATE's host tests: not its
    scripts (the kernel's boot scripts), nor its documents."""
    rel = path[len(crate) + 1:]
    return not (rel.startswith("scripts/") or rel.endswith(".md"))


def usage_regex(name):
    """A line naming crate NAME: `NAME::`."""
    return r"(^|[^A-Za-z0-9_])" + re.escape(name) + "::"


def uses(text, name, units):
    """Whether TEXT uses crate NAME's UNITS: any `NAME::` for ALL; else
    `NAME::M`, `NAME::*`, or M as a word in a `NAME::{...}` list (over
    lines, nested lists too)."""
    at = re.compile(r"(?<![A-Za-z0-9_])" + re.escape(name) + r"::")
    for m in at.finditer(text):
        if ALL in units:
            return True
        rest = text[m.end():].lstrip()
        if rest.startswith("*"):
            return True
        if rest.startswith("{"):
            level, j = 0, 0
            for j, c in enumerate(rest):
                level += c == "{"
                level -= c == "}"
                if level == 0:
                    break
            inside = rest[:j + 1]
            if any(re.search(r"(?<![A-Za-z0-9_])" + re.escape(u) + r"(?![A-Za-z0-9_])", inside) for u in units):
                return True
            continue
        word = re.match(r"[A-Za-z0-9_]+", rest)
        if word and word.group(0) in units:
            return True
    return False


def reexported(lib_text, unit):
    """Whether a crate's lib.rs re-exports module UNIT's items (`pub use
    UNIT::...`): its users then name them without the module."""
    return bool(re.search(r"^\s*pub use (?:self::|crate::)?" + re.escape(unit) + r"::", lib_text or "", re.M))


def widened(change, crate, unit, path, text=None):
    """UNIT, or ALL when its change can reach users under other names: a
    module lib.rs re-exports, a private one (`mod M;`: used inside the
    crate by the public modules, which are what users name), or a file
    exporting a macro (used as `NAME::the_macro!`, not by module)."""
    if not unit or unit == ALL:
        return unit
    lib = change.read(crate + "/src/lib.rs") or ""
    if reexported(lib, unit):
        return ALL
    for m in re.finditer(r"^[ \t]*((?:#\[[^\]]*\][ \t]*\n?[ \t]*)*)(?:pub\((?:crate|super|self)\)\s+)?mod\s+"
                         + re.escape(unit) + r"\s*[;{]", lib, re.M):
        if "cfg(test)" not in m.group(1):   # a test module is no one's
            return ALL
    if "macro_export" in (text if text is not None else change.read(path) or ""):
        return ALL
    return unit


# Where a crate's users are looked for: its own src/, and for user, its
# programs too (they use the taaj library by name).
def sources_of(crate):
    return [crate + "/src"]


def programs_of(path):
    """The program a file is: user/src/bin/NAME.rs or NAME/..., libc's
    programs (NAME.c, NAME.cpp), and sh (libc/src/sh*.rs: the shell's
    language is libc's - shell-4b)."""
    m = re.match(r"user/src/bin/([A-Za-z0-9_-]+)(?:\.rs$|/)", path)
    if m and m.group(1) != "common":
        return {m.group(1)}
    m = re.match(r"libc/programs/([A-Za-z0-9_-]+)\.(?:c|cpp)$", path)
    if m:
        return {m.group(1)}
    if re.match(r"libc/src/sh(_[a-z]+)?\.rs$", path):
        return {"sh"}
    return set()


TYPED_LINE = re.compile(r"keys|typed|KEYS|with programs|with files|Typed|type_line")


def names_outside_comments(text, name):
    """Whether a script or tool names NAME on a line of code, not only in
    its comments (thread-test.sh, named in twenty scripts' comments)."""
    word = re.compile(r"(?<![\w.-])" + re.escape(name) + r"(?![\w.-])")
    for line in text.split("\n"):
        code = line.strip()
        if code.startswith("#") or code.startswith("//"):
            continue
        code = re.split(r"\s#\s", code, maxsplit=1)[0]
        if word.search(code):
            return True
    return False


# Programs a script's or rule's path can name on the host too (#!/bin/sh).
NOT_BY_PATH = {"sh"}


def types_program(script_text, program):
    """Whether a script types PROGRAM at TheTaaJ's prompt, or puts it on a
    disk (bin/PROGRAM): a word of a quoted string on a line that types."""
    word = re.compile(r"(?<![\w./-])" + re.escape(program) + r"(?![\w.-])")
    path = re.compile(r"\bbin/" + re.escape(program) + r"(?![\w.-])")
    for line in script_text.split("\n"):
        if line.lstrip().startswith("#"):
            continue
        if program not in NOT_BY_PATH and path.search(line):
            return True
        if not TYPED_LINE.search(line):
            continue
        for quoted in re.findall(r"'([^']*)'|\"([^\"]*)\"", line):
            if word.search(quoted[0] or quoted[1]):
                return True
    return False


def part_tokens(part):
    name = re.sub(r"^(aarch64|riscv64)-", "", part)
    name = re.sub(r"-test$", "", name)
    out = set()
    for token in name.split("-"):
        token = re.sub(r"(?<=[a-z])64$", "", token)
        if token and not token.isdigit():
            out.add(token)
    return out


def stem_parts(path, parts):
    """Parts named after a kernel file or a program (numa.rs: numa64-test)."""
    if not path.startswith(("kernel/kernel64/src/", "user/src/bin/", "idl/", "protocols/src/", "devices/src/")):
        return set()
    stem = os.path.splitext(os.path.basename(path.rstrip("/")))[0]
    if path.startswith("user/src/bin/") and "/" in path[len("user/src/bin/"):]:
        stem = path[len("user/src/bin/"):].split("/")[0]
    if len(stem) < 3 or stem in STEM_STOP:
        return set()
    found = set()
    for part in parts:
        for token in part_tokens(part):
            if token == stem or (len(stem) >= 5 and len(token) >= 5 and (token.startswith(stem) or stem.startswith(token))):
                found.add(part)
    return found


class Plan:
    def __init__(self):
        self.reasons = {}     # part: [(kind, why)]
        self.host = {}        # dir: why
        self.coverage = set()
        self.checks = {"ready-check": "always: the journal, lanes, markers, Cargo.lock files, toolchains"}
        self.unmapped = []
        self.full = []
        self.notes = []
        self.files = []

    def add(self, part, kind, why):
        self.reasons.setdefault(part, [])
        if (kind, why) not in self.reasons[part]:
            self.reasons[part].append((kind, why))

    def kind(self, part):
        return "direct" if any(k == "direct" for k, _ in self.reasons[part]) else "via"


def choose(change, test_map, makefile_text, base_makefile_text=None, wide=False):
    """What the change needs: a Plan."""
    plan = Plan()
    mk = Makefile(makefile_text)
    base_mk = Makefile(base_makefile_text or "")
    parts = mk.parts()
    part_set = set(parts)
    files = sorted(change.files)
    plan.files = files
    branch_files = change.repo.files(change.branch)
    if change.kernel_new:
        branch_files += ["kernel/" + f for f in change.kernel.files(change.kernel_new)]
    crates, lib_names = crate_dirs(change, branch_files)
    chosen_by_file = {f: False for f in files}
    built = set()   # changed files a map line gave parts: built into what boots

    def map_file(path, kind, why_prefix, origin):
        hits = test_map.match(path)
        for number, pattern, targets in hits:
            for t in targets:
                if t == "!full":
                    if (origin, pattern) not in plan.full:
                        plan.full.append((origin, pattern))
                elif t != "-":
                    plan.add(t, kind, f"{why_prefix}map line {number} ({pattern})")
                    chosen_by_file[origin] = True
                    if kind == "direct":
                        built.add(origin)
        return bool(hits)

    # 1. The map, line by line - but a crate's host tests only (its tests/,
    # tests.rs, benches, examples: what tools/coverage.py counts as tests)
    # are built into nothing a part boots: they choose host tests.
    host_only = {f for f in files if crate_of(f, crates) and HOST_ONLY.search(f[len(crate_of(f, crates)):])}
    mapped = {f: (f in host_only) or map_file(f, "direct", f"{f}: ", f) for f in files}

    # 2. The Makefile: new parts; changed lines (a part's own rule, or a
    # target, variable or define other parts' builds need); and every rule,
    # pattern rule or define naming a changed file, by name or through a
    # variable set to it (touched-parts.py's reasons, widened). A part's
    # own rule is direct; a build or define it needs is via.
    others = sorted(t for t in mk.rules if t.endswith("-test") and t not in part_set)
    tests = part_set | set(others)

    def resolve(keys, why):
        """Chooses the tests KEYS reach: a test itself (direct), or the tests
        whose builds need the target, pattern or define (via)."""
        found = False
        for key in keys:
            if key in tests:
                plan.add(key, "direct", why)
                found = True
                continue
            if key.startswith("$("):
                # Named in a test's own rule: direct. Reached only through a
                # define or another variable (DISK_PROGRAMS, through
                # make-test-disk, reaches every disk): via.
                base = mk.users_of_var(key[2:-1])
                own = mk.direct_users_of_var(key[2:-1])
            else:
                base = own = {key}
            for t in sorted(base & tests):
                plan.add(t, "direct" if t in own else "via", why)
                found = True
            for t in sorted((mk.needing(base) - base) & tests):
                plan.add(t, "via", why + " (its build needs it)")
                found = True
        return found

    for part in part_set - set(base_mk.parts()):
        plan.add(part, "direct", "new in TEST64_PARTS")
    lines = change.makefile_changed_lines() if "Makefile" in change.files else set()
    if "Makefile" in change.files:
        chosen_by_file["Makefile"] = True
    unclaimed = []
    for n in sorted(lines):
        targets = [t for t in mk.rule_of_line(n)]
        variables = [v for v in mk.var_of_line(n) if v != "TEST64_PARTS"]
        if mk.unclaimed(n):
            unclaimed.append(n)
        if targets and resolve(targets, f"Makefile line {n} (the rule of {', '.join(targets[:3])})"):
            built.add("Makefile")
        for var in variables:
            if resolve([f"$({var})"], f"Makefile line {n} (${{{var}}})"):
                built.add("Makefile")
            elif any(mk.CONDITIONAL.match(l) and re.search(r"\$[({]" + re.escape(var) + r"[)}]", l) for l in mk.lines):
                # Used only in conditionals (HAVE_LLDB): what it switches
                # is not followed here - the default, and said.
                unclaimed.append(n)
    if unclaimed:
        plan.notes.append(f"Makefile lines {', '.join(map(str, unclaimed[:8]))}{' ...' if len(unclaimed) > 8 else ''}: "
                          "no rule or variable holds them, or they set a variable only conditionals read - @default taken")
        for part in test_map.groups.get("default", []):
            plan.add(part, "direct", "the default, for Makefile lines no rule holds")
        built.add("Makefile")
    basenames = {}
    for f in files:
        basenames.setdefault(os.path.basename(f), []).append(f)
    texts = mk.texts()
    for name, paths in sorted(basenames.items()):
        word = re.compile(r"(?<![\w.-])" + re.escape(name) + r"(?![\w.-])")
        keys = [k for k, text in texts if name in text and word.search(text)]
        keys += [f"$({v})" for v, value in mk.vars.items() if "\n" not in value
                 and any(os.path.basename(w) == name for w in mk.expand(value).split())]
        if keys and resolve(keys, f"the Makefile names {name}"):
            for p in paths:
                chosen_by_file[p] = True

    # 4. Scripts and helpers run by other scripts: the tests whose rules
    # (or builds, or defines) run those.
    script_dirs = ["kernel/kernel64/scripts", "tools"]
    scripts = change.read_many([p for p in branch_files if re.match(r"(kernel/kernel64/scripts|tools|tools/handtest)/[^/]+$", p)
                                and not p.endswith((".png", ".ppm", ".wav", ".bin", ".gz"))])
    for f in files:
        if not any(f.startswith(d + "/") for d in script_dirs):
            continue
        seen, todo = {os.path.basename(f)}, [os.path.basename(f)]
        while todo:
            name = todo.pop()
            for user_path, text in scripts.items():
                user_name = os.path.basename(user_path)
                if user_name in seen or user_path == f or name not in text or not names_outside_comments(text, name):
                    continue
                seen.add(user_name)
                todo.append(user_name)
                word = re.compile(r"(?<![\w.-])" + re.escape(user_name) + r"(?![\w.-])")
                keys = [k for k, t in texts if user_name in t and word.search(t)]
                if keys:
                    before = {p: list(r) for p, r in plan.reasons.items()}
                    resolve(keys, f"{f}: used by {user_name}")
                    for p, r in plan.reasons.items():  # found through another script: via
                        plan.reasons[p] = before.get(p, []) + [("via", w) for k, w in r[len(before.get(p, [])):]]
                    chosen_by_file[f] = True

    # 5. Crates: what uses a changed crate (its Cargo.toml's path
    # dependencies, transitively), by the modules changed: `NAME::M` in
    # the users' sources. reached: {path: (why, the changed file it is for)}.
    reached_files = {}
    units, origin_of = {}, {}
    for f in files:
        crate = crate_of(f, crates)
        if not crate or f in host_only:   # its own tests: its host tests only
            continue
        unit = widened(change, crate, unit_of(crate, f), f)
        if unit:
            units.setdefault(crate, set()).add(unit)
            origin_of.setdefault(crate, f)
    users = {}
    for crate, deps in crates.items():
        for key, dep in deps.items():
            users.setdefault(dep, []).append((crate, key))
    # The taaj library's own programs use it by name, not by Cargo.toml.
    if "user" in crates:
        users.setdefault("user", []).append(("user", lib_names.get("user", "user")))
    done = {c: set() for c in crates}
    todo = sorted(units)
    used_by = {}
    while todo:
        crate = todo.pop()
        new = units[crate] - done[crate]
        if not new:
            continue
        done[crate] |= new
        origin = origin_of[crate]
        what = crate if ALL in new else f"{crate}'s {', '.join(sorted(new))}"
        for user, key in users.get(crate, []):
            candidates = [p for p in change.grep(None, sources_of(user), regex=usage_regex(key)) if p not in files]
            texts = change.read_many(candidates)
            for path in candidates:
                if not uses(texts.get(path, ""), key, new):
                    continue
                reached_files.setdefault(path, (f"uses {what}", origin))
                used_by.setdefault(user, origin)
                unit = widened(change, user, unit_of(user, path), path, texts.get(path, ""))
                if unit and user != crate:
                    units.setdefault(user, set()).add(unit)
                    origin_of.setdefault(user, origin)
                    todo.append(user)
    # A shared module of the programs: the programs that include it.
    for f in files:
        m = re.match(r"user/src/bin/common/([\w-]+\.rs)$", f)
        if m:
            for path in change.grep(f"common/{m.group(1)}", ["user/src/bin"]):
                if path != f:
                    reached_files.setdefault(path, (f"includes {f}", f))

    # 6. Programs: the parts whose scripts type them.
    def program_parts(path, kind, why_prefix, origin):
        for program in sorted(programs_of(path)):
            names = {os.path.basename(c) for c, text in scripts.items() if program in text and types_program(text, program)}
            for part in parts:
                rule = mk.rules.get(part)
                if not rule:
                    continue
                text = rule[2]
                if program not in NOT_BY_PATH and re.search(r"/" + re.escape(program) + r"(?![\w.-])", text):
                    plan.add(part, kind, f"{why_prefix}its rule names the program {program}")
                    chosen_by_file[origin] = True
                    continue
                for name in names:
                    if re.search(r"(?<![\w.-])" + re.escape(name) + r"(?![\w.-])", text):
                        plan.add(part, kind, f"{why_prefix}{name} types {program}")
                        chosen_by_file[origin] = True
                        break

    for f in files:
        program_parts(f, "direct", f"{f}: ", f)
        for part in stem_parts(f, parts):
            plan.add(part, "direct", f"{f}: named after it")
            chosen_by_file[f] = True
    for path, (why, origin) in sorted(reached_files.items()):
        map_file(path if not path.endswith("/") else path + "src/lib.rs", "via", f"{path} {why}: ", origin)
        program_parts(path, "via", f"{path} {why}: ", origin)

    # 7. Host tests and coverage.
    host_lines = mk.host_tests()
    for f in files:
        crate = crate_of(f, crates)
        if crate and crate in host_lines and host_relevant(crate, f):
            plan.host.setdefault(crate, "changed")
        if f.startswith("libc/"):
            plan.host.setdefault("libc-test", "libc changed")
        if os.path.basename(f) in ("check-boot.sh", "ps-leftovers-test.sh", "ps-leftovers.awk"):
            plan.host.setdefault("ps-leftovers", f"{f} changed")
    for crate in sorted(used_by):
        if crate in host_lines:
            plan.host.setdefault(crate, f"uses what changed ({used_by[crate]})")
    if any(f.startswith("user/src/bin/imaged/") or f == "user/src/sync.rs" for f in files):
        plan.host.setdefault("libc-test", "imaged's and sync's tests are in libc-test")
    plan.host = {d: why for d, why in plan.host.items() if d in host_lines}
    floor = change.repo.show(change.branch, "tools/coverage-floor") or ""
    floors = {line.split()[0] for line in floor.split("\n") if line and not line.startswith("#") and len(line.split()) == 2}
    plan.coverage = {d for d in plan.host if d in floors}
    for d in plan.host:
        big = "bigendian-" + os.path.basename(d)
        if big in part_set:
            plan.add(big, "direct", f"{d}'s host tests, big-endian")
    if any(f.startswith(("idl/", "protocols/", "tools/idl/")) for f in files):
        plan.checks["idl-check"] = "idl/, protocols/ or the idl tool changed"

    # 8. A change built into what boots shows in the first boots first, on
    # both machines (tools/touched-parts.py's always-parts). Not for a
    # change only to tests' scripts: it is seen by the parts that run them.
    if built:
        for part in test_map.groups.get("boot", []):
            plan.add(part, "direct", "always, with any part: the first boots")
    # Files nothing chose a part for.
    for f in files:
        if not mapped[f] and not chosen_by_file[f]:
            plan.unmapped.append(f)
    if plan.unmapped:
        for part in test_map.groups.get("default", []):
            plan.add(part, "direct", "the default, for files the map has no line for")
    plan.parts_order = parts
    plan.makefile = mk
    plan.wide = wide
    return plan


# ---- times -------------------------------------------------------------------

def read_times(paths):
    """{name: seconds}: the first file that has a name wins, and in a file
    its last line (the times file is appended to); a time over
    STALE_SECONDS is a stalled record and is dropped."""
    times = {}
    for path in paths:
        mine = {}
        try:
            text = open(path).read()
        except OSError:
            continue
        for line in text.split("\n"):
            words = line.split()
            if len(words) >= 2 and not line.startswith("#"):
                try:
                    seconds = float(words[1])
                except ValueError:
                    continue
                if 0 <= seconds <= STALE_SECONDS:
                    mine[words[0]] = seconds
        for name, seconds in mine.items():
            times.setdefault(name, seconds)
    return times


def minutes(seconds):
    return f"{seconds / 60:.0f} min" if seconds >= 90 else f"{seconds:.0f} s"


# ---- the plan, said and run -----------------------------------------------------

def select(plan, enabled=None, outside=False):
    """(to run, listed only: [(part, why not)]) in the order to run them:
    boot64 first, then the rest shortest first."""
    parts = set(plan.parts_order)
    via = [p for p in plan.reasons if plan.kind(p) == "via"]
    wide_out = len(via) > WIDE and not plan.wide
    run, listed = [], []
    for part in plan.reasons:
        if wide_out and plan.kind(part) == "via":
            listed.append((part, f"via, one of {len(via)} (--wide)"))
        elif part not in parts:
            (run if outside else listed).append(part if outside else (part, "outside test64 (--outside)"))
        elif enabled is not None and part not in enabled:
            listed.append((part, "not built on this machine (test64 skips it too)"))
        else:
            run.append(part)
    return run, listed


def order(parts, times):
    first = [p for p in ("boot64-test", "aarch64-test") if p in parts]
    rest = sorted((p for p in parts if p not in first), key=lambda p: (times.get(p, DEFAULT_PART_SECONDS), p))
    return first + rest


def say(plan, change, times, enabled=None, outside=False, out=sys.stdout):
    w = out.write
    w(f"quick-test: {change.base_name}...{change.branch_name} (merge base {change.merge_base[:10]}, "
      f"branch {change.branch[:10]})\n")
    kernel = [f for f in plan.files if f.startswith("kernel/")]
    w(f"  {len(plan.files) - len(kernel)} files changed in TheTaaJ, {len(kernel)} in the kernel"
      + (f" ({change.kernel_range[0][:10]}..{change.kernel_range[1][:10]})" if change.kernel_range else "") + "\n")
    for note in change.notes + plan.notes:
        w(f"  note: {note}\n")
    for f in plan.unmapped:
        w(f"  unmapped: {f} - no map line, nothing else chose a part: @default taken (add a line to tools/test-map.txt)\n")
    for origin, pattern in plan.full:
        w(f"  full test: {origin} ({pattern}) - rule 15 asks for the whole make test64 for this change\n")
    w("checks:\n")
    for name, why in plan.checks.items():
        w(f"  {name:<28} {why}\n")
    host_total = 0
    if plan.host:
        w("host tests (kernel64-test's lines):\n")
        for d, why in sorted(plan.host.items()):
            t = times.get("host:" + d, DEFAULT_HOST_SECONDS)
            host_total += t
            w(f"  {d:<28} {minutes(t):>7}  {why}\n")
    if plan.coverage:
        w(f"coverage: {' '.join(sorted(plan.coverage))} (tools/coverage.py, against tools/coverage-floor)\n")
        host_total += times.get("host:coverage", 120)
    run, listed = select(plan, enabled, outside)
    run = order(run, times)
    boot_total = 0
    w(f"parts ({len(run)} to run):\n")
    for part in run:
        t = times.get(part)
        boot_total += t if t is not None else DEFAULT_PART_SECONDS
        why = plan.reasons[part]
        shown = "; ".join(w_ for _, w_ in why[:2]) + (f"; and {len(why) - 2} more" if len(why) > 2 else "")
        w(f"  {part:<28} {minutes(t) if t is not None else '(no time)':>9}  {plan.kind(part):<6} {shown}\n")
    wide_out = sorted(p for p, why in listed if why.startswith("via"))
    for part, why_not in sorted(listed):
        if part not in wide_out:
            w(f"  not run: {part:<19} {why_not}\n")
    if wide_out:
        w(f"  not run: {len(wide_out)} parts reached only through other programs, crates or scripts (via) - more "
          f"than {WIDE}, so the whole test64's; --wide runs them:\n")
        line = "    "
        for part in wide_out:
            if len(line) + len(part) > 100:
                w(line.rstrip() + "\n")
                line = "    "
            line += part + " "
        w(line.rstrip() + "\n")
    build = times.get("build:last", 600)
    total = host_total + boot_total + build + 60
    w(f"estimate: checks ~1 min, host tests ~{minutes(host_total)}, the build ~{minutes(build)} "
      f"(a new tree's first: more), parts ~{minutes(boot_total)}: "
      f"about {minutes(total)}\n")
    return run


def tree_head_check(tree, change):
    head = Git(tree).rev("HEAD")
    if head != change.branch:
        return f"the tree {tree} is at {head[:10]}, not {change.branch_name} ({change.branch[:10]}): check it out there first"
    kernel = Git(tree).pointer("HEAD", "kernel")
    try:
        sub = Git(os.path.join(tree, "kernel")).rev("HEAD")
    except RuntimeError:
        sub = None
    if kernel and sub != kernel:
        return f"the tree's kernel/ is at {str(sub)[:10]}, not the branch's {kernel[:10]} (git submodule update)"
    loader = Git(tree).pointer("HEAD", "bootloader")
    try:
        sub = Git(os.path.join(tree, "bootloader")).rev("HEAD")
    except RuntimeError:
        sub = None
    if loader and sub != loader:
        return f"the tree's bootloader/ is at {str(sub)[:10]}, not the branch's {loader[:10]} (git submodule update)"
    # Tracked files as the branch has them (untracked build outputs aside;
    # a module's own edits too - every build bumps bootloader's revision.h).
    dirty = [l for l in Git(tree).run("status", "--porcelain", "--untracked-files=no", "--ignore-submodules=dirty").split("\n") if l]
    dirty += ["kernel/" + l[3:] for l in (Git(os.path.join(tree, "kernel")).run("status", "--porcelain", "--untracked-files=no",
                                                                                 check=False) or "").split("\n") if l]
    if dirty:
        return f"the tree {tree} has changes not in {change.branch_name}: {', '.join(l.strip() for l in dirty[:5])}"
    return None


class Runner:
    """Runs the plan's steps; each a command in TREE, its output in a log."""

    def __init__(self, tree, keep_going=False, call=None, clock=time.time, out=sys.stdout, now=time.time):
        self.tree, self.keep_going, self.out, self.clock, self.now = tree, keep_going, out, clock, now
        self.dir = os.path.join(tree, "build", "quick-test")
        self.results = []
        self.call = call or self._call

    def _call(self, argv, log):
        with open(log, "w") as f:
            return subprocess.run(argv, cwd=self.tree, stdout=f, stderr=subprocess.STDOUT, preexec_fn=unlimit_child).returncode

    def step(self, name, argv):
        """Runs one step; False when it failed and the run should stop."""
        os.makedirs(self.dir, exist_ok=True)
        log = os.path.join(self.dir, re.sub(r"[^\w.-]", "_", name)[:80] + ".log")
        self.out.write(f"quick-test: {name} ...\n")
        self.out.flush()
        # The time a step takes is from when it holds its locks: waiting
        # for other agents' boots is not the part's time (the first real
        # run's boot64-test "took" 19 minutes, most of them waiting).
        for prefix in (BOOT_LOCK, BUILD_LOCK, CHECK_SCOPE):
            if argv[:len(prefix)] == prefix:
                argv = prefix + ["sh", "-c", 'echo "quick-test: locked at $(date +%s)"; exec "$@"', "quick-test"] + argv[len(prefix):]
                break
        start, wall = self.clock(), self.now()
        status = self.call(argv, log)
        took, end = self.clock() - start, self.now()
        locked = None
        try:
            with open(log, errors="replace") as f:
                m = re.search(r"^quick-test: locked at (\d+)$", f.read(4096), re.M)
            locked = int(m.group(1)) if m else None
        except OSError:
            pass
        if locked and wall - 1 <= locked <= end + 1:
            waited = locked - wall
            took = max(0, end - locked)
            if waited >= 60:
                self.out.write(f"quick-test: {name}: waited {minutes(waited)} for the locks\n")
        self.results.append((name, status, took, log))
        self.out.write(f"quick-test: {name}: {'passed' if status == 0 else 'FAILED (status %d, log %s)' % (status, log)}"
                       f" in {minutes(took)}\n")
        # After a failed build the parts would test the last build (-o):
        # --keep-going goes on only past checks, host tests and parts.
        return status == 0 or (self.keep_going and not name.startswith(("build:", "host: kernel64-test's prerequisites")))

    def failed(self):
        return [r for r in self.results if r[1] != 0]


def host_command(line):
    """A kernel64-test line, run by make itself: with the Makefile's own
    variables and exports (PATH, the signing key, ...), as make kernel64-test
    would run it - not expanded here (the code review of quick-tests-1)."""
    return ["make", "--no-print-directory", "--eval", f"quick-test-host: ; {line}", "quick-test-host"]


def run_plan(plan, change, run, runner, times_file=None):
    mk = plan.makefile
    steps = []
    if "ready-check" in plan.checks:
        steps.append(("check: ready-check", CHECK_SCOPE + ["python3", "tools/ready-check.py"]))
    if "idl-check" in plan.checks:
        steps.append(("check: idl-check", BUILD_LOCK + ["make", "--no-print-directory", "idl-check"]))
    host_lines = mk.host_tests()
    if plan.host:
        rule = mk.rules.get("kernel64-test")
        prereqs = [p for p in (rule[3] if rule else []) if p]
        if prereqs:
            steps.append(("host: kernel64-test's prerequisites", BUILD_LOCK + ["make", "--no-print-directory", "-j4"] + prereqs))
        for d in sorted(plan.host):
            for i, line in enumerate(host_lines[d]):
                steps.append((f"host: {d}" + (f" ({i + 1})" if len(host_lines[d]) > 1 else ""),
                              BUILD_LOCK + host_command(line)))
    if plan.coverage:
        steps.append(("host: coverage", BUILD_LOCK + ["python3", "tools/coverage.py"] + sorted(plan.coverage)))
    # The parts' prerequisites, built once. One that is itself a test (boot64-
    # test's order-only smp64-test, a 20-CPU boot) is never built here:
    # that step holds only the build lock, and a boot outside the test64
    # lock makes the others' timing checks fail (quick-tests-1's first real
    # run caught it, waiting for the lock). It is skipped for the parts (-o,
    # as test64.sh does), and run as a part of its own only if chosen.
    tests = set(mk.parts()) | {t for t in mk.rules if t.endswith("-test")}
    built, skipped = [], []
    for part in run:
        for p in (mk.rules.get(part) or (0, 0, "", []))[3]:
            if p in tests:   # run or not, never inside another part's step
                if p not in skipped:
                    skipped.append(p)
            elif p not in mk.rules or p in run:
                continue
            elif p not in built:
                built.append(p)
    if run:
        steps.append(("build: host-llvm", BUILD_LOCK + ["make", "--no-print-directory", "host-llvm"]))
        if built:
            steps.append(("build: " + " ".join(built), BUILD_LOCK + ["make", "--no-print-directory", "-j4"] + built))
    skip = [a for p in built + skipped for a in ("-o", p)]
    for part in run:
        steps.append((part, BOOT_LOCK + ["make", "--no-print-directory"] + skip + [part]))
    for name, argv in steps:
        if not runner.step(name, argv):
            break
    failed = runner.failed()
    os.makedirs(runner.dir, exist_ok=True)
    total = sum(r[2] for r in runner.results)
    with open(os.path.join(runner.dir, "summary.txt"), "w") as f:
        f.write(f"quick-test: {change.base_name}...{change.branch_name} at {change.branch[:10]}\n")
        for name, status, took, log in runner.results:
            f.write(f"{'passed' if status == 0 else 'FAILED'} {minutes(took):>7}  {name}  ({os.path.relpath(log, runner.tree)})\n")
        not_run = [name for name, _ in steps[len(runner.results):]]
        if not_run:
            f.write(f"not run, after the failure: {' '.join(not_run)}\n")
        f.write(f"{'FAILED: ' + ' '.join(r[0] for r in failed) if failed else 'passed'} in {minutes(total)}\n")
    with open(times_file or os.path.join(runner.dir, "times"), "a") as f:
        for name, status, took, _ in runner.results:
            if status != 0:
                continue
            if name in mk.rules:
                key = name
            elif name.startswith("host: ") and "(" not in name and "prerequisites" not in name:
                key = "host:" + name[len("host: "):]
            elif name.startswith("build: ") and name != "build: host-llvm":
                key = "build:last"
            else:
                continue
            f.write(f"{key} {took:.0f} {time.strftime('%Y-%m-%d')}\n")
    runner.out.write(open(os.path.join(runner.dir, "summary.txt")).read())
    return not failed


def enabled_parts(tree):
    """The parts make test64 would run here (optional ones where built)."""
    done = subprocess.run(["make", "--no-print-directory", "-s", "test64-list"], cwd=tree, capture_output=True, text=True, preexec_fn=unlimit_child)
    return set(done.stdout.split()) if done.returncode == 0 else None


# ---- the self-test ---------------------------------------------------------------

def self_test(scratch):
    """Builds scratch repositories in SCRATCH and checks the tool on them.
    Nothing outside SCRATCH is written."""
    import io
    import shutil
    S = os.path.realpath(scratch)
    if S == ROOT or S.startswith(ROOT + os.sep) or ROOT.startswith(S + os.sep):
        print(f"quick-test: --self-test: {S} is this tree or holds it: give a scratch directory outside it")
        return 2
    # Nor in any repository (the first checkout holds the user's files):
    # SCRATCH and the directories above it have no .git.
    up = S
    while True:
        if os.path.exists(os.path.join(up, ".git")):
            print(f"quick-test: --self-test: {S} is inside the repository {up}: give a scratch directory outside any")
            return 2
        if os.path.dirname(up) == up:
            break
        up = os.path.dirname(up)
    # A GIT_DIR, GIT_WORK_TREE or GIT_INDEX_FILE from a hook would point the
    # scratch repositories' git at a real one: none is passed on, to git
    # here or to the Git objects the checks read with.
    for name in [n for n in os.environ if n.startswith("GIT_")]:
        del os.environ[name]
    work = os.path.join(S, "quick-test-self")
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work)
    env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_SYSTEM=os.devnull, GIT_CONFIG_NOSYSTEM="1",
               GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid", GIT_COMMITTER_NAME="t",
               GIT_COMMITTER_EMAIL="t@example.invalid")
    failed = []

    def git(where, *args):
        assert os.path.realpath(where).startswith(work + os.sep), where
        done = subprocess.run(["git", *args], cwd=where, env=env, capture_output=True, text=True, preexec_fn=unlimit_child)
        if done.returncode:
            raise RuntimeError(f"git {args}: {done.stderr}")
        return done.stdout

    def write(where, path, text):
        full = os.path.join(where, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w") as f:
            f.write(text)

    def check(what, ok, said=""):
        print(f"{'ok' if ok else 'FAILED'}: {what}")
        if not ok:
            failed.append(what)
            if said:
                print("    " + str(said).replace("\n", "\n    "))

    # The kernel: a repository of its own, a module of the top one.
    K = os.path.join(work, "kernel-src")
    os.makedirs(K)
    git(K, "init", "-q", "-b", "main")
    write(K, "kernel64/src/numa.rs", "// numa\n")
    write(K, "kernel64/src/sched.rs", "// sched\n")
    write(K, "kernel64/src/arch/aarch64/gic.rs", "// gic\n")
    write(K, "kernel64/scripts/qemu-boot.sh", "# boots\n")
    write(K, "kernel64/scripts/check-boot.sh", "#!/bin/sh\n\"$HERE/qemu-boot.sh\" x\n")
    write(K, "kernel64/scripts/fs-test.sh", "#!/bin/sh\nKEYS=\"$(keys 'fsbench all')\"\n\"$HERE/qemu-boot.sh\" y\n")
    write(K, "kernel64/scripts/numa-test.sh", "#!/bin/sh\n# numa\n")
    write(K, "kernel64/scripts/pipe-test.sh", "#!/bin/sh\nKEYS=\"$(keys 'sh -c \"a &\"')\"\necho 'no ls here'\n")
    write(K, "kernel64/Cargo.toml", '[package]\nname = "kernel"\n[dependencies]\nheap = { path = "../../heap" }\n')
    write(K, "abi/src/lib.rs", "// abi\n")
    git(K, "add", "-A")
    git(K, "commit", "-q", "-m", "kernel")
    R = os.path.join(work, "repo")
    os.makedirs(R)
    git(R, "init", "-q", "-b", "main")
    makefile = "\n".join([
        "BUILD_DIR = build",
        "GROUND_C = kernel/kernel64/scripts/ground.c",
        "USER_FLAGS = -O2",
        "OPTIONAL = $(if $(wildcard nothing),mesa64-test)",
        "FAULT_CASES = page nx",
        "FAULT_PARTS = $(FAULT_CASES:%=fault64-%-test)",
        "user64:",
        "\tcargo build $(USER_FLAGS)",
        "iso64: user64",
        "\tmkiso",
        "boot64-test: iso64 | smp64-test",
        "\tkernel/kernel64/scripts/check-boot.sh",
        "smp64-test: iso64",
        "\tqemu -smp 20",
        "",
        "fsbench64-test: iso64",
        "\tkernel/kernel64/scripts/fs-test.sh $(BUILD_DIR)/user/fsbench",
        "numa64-test: iso64",
        "\tkernel/kernel64/scripts/numa-test.sh",
        "pipe64-test: iso64",
        "\tkernel/kernel64/scripts/pipe-test.sh",
        "ground64-test: iso64",
        "\tcc $(GROUND_C)",
        "ground64-test: GROUND_FLAGS = -g",
        "define put-disk",
        "\tsh tools/put-hosts.sh $(1)",
        "endef",
        "ifeq ($(X),y)",
        "PIPE_KEYS = a",
        "else",
        "PIPE_KEYS = b",
        "endif",
        "build/%/lib.a:",
        "\tsh tools/crypto-c.sh $*",
        "cprogs: build/x86/lib.a",
        "\tcc",
        "disk64: iso64",
        "\t$(call put-disk,x)",
        ".PHONY: pipe64-test numa64-test fsbench64-test",
        "HAVE_X = yes",
        "ifeq ($(HAVE_X),yes)",
        "NUMA_EXTRA = extra",
        "endif",
        "numa64-test: NUMA_FLAGS := -v",
        "pipe64-test: cprogs disk64",
        "\techo second rule $(PIPE_KEYS)",
        "ifeq ($(HAVE_X),yes)",
        "\techo have x",
        "else",
        "\techo no x",
        "endif",
        "aarch64-test:",
        "\techo a",
        "mesa64-test:",
        "\techo m",
        "i686-test:",
        "\techo i",
        "$(FAULT_PARTS): fault64-%-test: iso64",
        "\techo $*",
        "kernel64-test:",
        "\tcd $(KERNEL64_DIR) && cargo test --lib",
        "\tcd heap && cargo test",
        "\tcd fileserver && cargo test",
        "\tcd taajfs && cargo test",
        "\t$(MAKE) libc-test",
        "KERNEL64_DIR = kernel/kernel64",
        "TEST64_PARTS = \\",
        "\tboot64-test \\",
        "\tfsbench64-test \\",
        "\tnuma64-test \\",
        "\tpipe64-test \\",
        "\tground64-test \\",
        "\taarch64-test \\",
        "\t$(FAULT_PARTS) \\",
        "\t$(OPTIONAL)",
        "",
        "test64:",
        "\tsh tools/test64.sh",
        ""])
    write(R, "Makefile", makefile)
    write(R, "heap/Cargo.toml", '[package]\nname = "heap"\n')
    write(R, "heap/src/lib.rs", "// heap\n")
    write(R, "taajfs/Cargo.toml", '[package]\nname = "taajfs"\n')
    write(R, "taajfs/src/lib.rs", "// taajfs\n")
    write(R, "fileserver/Cargo.toml", '[package]\nname = "fileserver"\n[dependencies]\ntaajfs = { path = "../taajfs" }\n')
    write(R, "fileserver/src/lib.rs", "use taajfs::y;\n")
    write(R, "user/Cargo.toml", '[package]\nname = "user"\n[dependencies]\nfileserver = { path = "../fileserver" }\n')
    write(R, "user/src/lib.rs", "// lib\n")
    write(R, "user/src/bin/fsbench.rs", "use fileserver::x;\n")
    write(R, "user/src/bin/ls.rs", "// ls\n")
    write(R, "user/src/bin/other.rs", "// no crate\n")
    write(R, "libc/src/sh.rs", "// sh\n")
    write(R, "docs/a.md", "a\n")
    write(R, "odd/thing.txt", "x\n")
    write(R, "tools/coverage-floor", "heap 90\ntaajfs 80\n")
    test_map = "\n".join([
        "@boot = boot64-test aarch64-test",
        "@default = @boot",
        "@fs = fsbench64-test boot64-test",
        "@faults = fault64-page-test fault64-nx-test",
        "kernel/kernel64/src/    @boot",
        "kernel/kernel64/src/arch/aarch64/ aarch64-test",
        "kernel/abi/             @boot !full",
        "fileserver/             @fs",
        "taajfs/                 @fs",
        "heap/                   @boot",
        "user/src/               @boot",
        "user/src/bin/           -",
        "libc/                   @boot",
        "docs/                   -",
        "**/*.md                 -",
        "kernel/kernel64/scripts/ -",
        "bootloader              boot64-test @faults",
        "Makefile                -",
        "tools/                  -",
        "mesa/                   mesa64-test",
        "i686/                   i686-test",
        "other/                  numa64-test pipe64-test ground64-test",
        ""])
    write(R, "tools/test-map.txt", test_map)
    git(R, "-c", "protocol.file.allow=always", "submodule", "add", "-q", K, "kernel")
    git(R, "add", "-A")
    git(R, "commit", "-q", "-m", "base")
    base = git(R, "rev-parse", "HEAD").strip()
    kgit = os.path.join(R, "kernel")
    tm = TestMap(test_map)
    mk_text = makefile

    def plan_for(branch, wide=False):
        change = Change(Git(R), branch if ".." in branch else f"{base}...{branch}", Git(kgit))
        return change, choose(change, tm, Git(R).show(change.branch, "Makefile"), Git(R).show(change.merge_base, "Makefile"), wide)

    def branch(name, edits, kernel_edits=None, start=None):
        git(R, "checkout", "-q", "-B", name, start or base)
        git(R, "-c", "protocol.file.allow=always", "submodule", "update", "-q")
        if kernel_edits:
            git(kgit, "checkout", "-q", "-B", name)
            for path, text in kernel_edits.items():
                write(kgit, path, text)
            git(kgit, "add", "-A")
            git(kgit, "commit", "-q", "-m", name)
        for path, text in edits.items():
            if text is None:
                os.remove(os.path.join(R, path))
            else:
                write(R, path, text)
        git(R, "add", "-A")
        git(R, "commit", "-q", "--allow-empty", "-m", name)
        return name

    # The map itself.
    check("map: a file takes every line it matches", {t for _, _, ts in tm.match("kernel/kernel64/src/arch/aarch64/gic.rs") for t in ts}
          == {"boot64-test", "aarch64-test"})
    check("map: ** and * in a pattern", [p for _, p, _ in tm.match("docs/x/y.md")] == ["docs/", "**/*.md"]
          and tm.match("x.md") and not TestMap("a/*.md -\n").match("a/b/c.md"))
    bad = TestMap("@a = @b x\nfoo\n@a = y\n")
    check("map: a group used before it is defined, a line with no targets, a group twice",
          len(bad.problems) == 3, bad.problems)
    problems, count = check_map(tm, Makefile(mk_text))
    check("coverage guard: every test64 part the map names passes", problems == [] and count == 9, problems)
    problems, _ = check_map(TestMap(test_map.replace("other/                  numa64-test", "other/ boot64-test")
                                    .replace("i686/                   i686-test", "i686/ nosuch-test")), Makefile(mk_text))
    check("coverage guard: a part left out, and a target the Makefile lacks",
          any(p.startswith("numa64-test:") for p in problems) and any(p.startswith("nosuch-test:") for p in problems), problems)
    mk = Makefile(mk_text)
    check("Makefile: a static pattern rule's parts, a substitution reference, an $(if)",
          "fault64-nx-test" in mk.rules and mk.parts()[-3:] == ["fault64-page-test", "fault64-nx-test", "mesa64-test"]
          and mk.rules["fault64-page-test"][3] == ["iso64"], mk.parts())
    check("Makefile: kernel64-test's lines by directory",
          sorted(mk.host_tests()) == ["fileserver", "heap", "kernel/kernel64", "libc-test", "taajfs"], mk.host_tests())

    # A change to a crate: its map line, the crates and programs that use it, host tests.
    change, plan = plan_for(branch("b-taajfs", {"taajfs/src/lib.rs": "// changed\n"}))
    check("taajfs: its map line and its users' (fileserver's, fsbench through fileserver::)",
          plan.kind("fsbench64-test") == "direct" and "boot64-test" in plan.reasons
          and any("fsbench" in w for _, w in plan.reasons["fsbench64-test"]), plan.reasons)
    check("taajfs: host tests for taajfs, fileserver (uses it) and user's programs not (no line)",
          set(plan.host) == {"taajfs", "fileserver"} and plan.coverage == {"taajfs"}, (plan.host, plan.coverage))
    check("taajfs: nothing unmapped", plan.unmapped == [], plan.unmapped)
    # A program: the scripts that type it, or the rules that name it.
    change, plan = plan_for(branch("b-prog", {"user/src/bin/fsbench.rs": "use fileserver::y;\n", "libc/src/sh.rs": "// sh2\n"}))
    check("a program: the part whose rule names it; sh: the part whose script types it",
          "fsbench64-test" in plan.reasons and "pipe64-test" in plan.reasons and plan.kind("pipe64-test") == "direct",
          plan.reasons)
    check("sh: libc's host tests", "libc-test" in plan.host, plan.host)
    change, plan = plan_for(branch("b-ls", {"user/src/bin/ls.rs": "// ls2\n"}))
    check("a program only in a script's echo, not typed: not chosen by it", "pipe64-test" not in plan.reasons, plan.reasons)
    # The kernel's files, through its pointer.
    change, plan = plan_for(branch("b-kernel", {}, {"kernel64/src/numa.rs": "// numa 2\n",
                                                    "kernel64/scripts/qemu-boot.sh": "# boots 2\n"}))
    check("kernel: its files read through the pointer",
          "kernel/kernel64/src/numa.rs" in plan.files and "kernel/kernel64/scripts/qemu-boot.sh" in plan.files, plan.files)
    check("kernel: a part named after the file (numa.rs: numa64-test)", plan.kind("numa64-test") == "direct", plan.reasons)
    check("kernel: a helper's users' parts are via (qemu-boot.sh: check-boot.sh's boot64, fs-test.sh's fsbench64)",
          any("used by check-boot.sh" in w for _, w in plan.reasons.get("boot64-test", []))
          and plan.kind("fsbench64-test") == "via", plan.reasons)
    check("kernel: heap's host tests not asked (heap did not change)", "heap" not in plan.host, plan.host)
    change, plan = plan_for(branch("b-script", {}, {"kernel64/scripts/numa-test.sh": "#!/bin/sh\n# numa 2\n"}))
    check("a test script alone: its parts, without the always-boots (nothing built changed)",
          set(plan.reasons) == {"numa64-test"}, plan.reasons)
    change, plan = plan_for(branch("b-hosttest", {"taajfs/tests/t.rs": "// t\n", "taajfs/src/x/tests.rs": "// t\n"}))
    check("a crate's host tests alone: its host tests, no parts",
          plan.reasons == {} and set(plan.host) == {"taajfs"} and plan.unmapped == [], (plan.reasons, plan.host))
    # A kernel-side abi change: the full test is asked for.
    change, plan = plan_for(branch("b-abi", {}, {"abi/src/lib.rs": "// abi 2\n"}))
    check("kernel/abi: !full said", plan.full and plan.full[0][0] == "kernel/abi/src/lib.rs", plan.full)
    # The Makefile: a part's rule, a variable's users, a new part.
    branch("b-make", {"Makefile": mk_text.replace("USER_FLAGS = -O2", "USER_FLAGS = -O3")
                      .replace("\tcc $(GROUND_C)", "\tcc -g $(GROUND_C)")})
    change, plan = plan_for("b-make")
    check("Makefile: a changed rule's part direct; a variable the parts' builds need, via",
          plan.kind("ground64-test") == "direct" and plan.kind("numa64-test") == "via"
          and [w for _, w in plan.reasons["aarch64-test"]] == ["always, with any part: the first boots"],
          plan.reasons)
    change, plan = plan_for(branch("b-new", {"Makefile": mk_text.replace("\taarch64-test \\", "\taarch64-test \\\n\ti686-test \\")}))
    check("Makefile: a part new in TEST64_PARTS", plan.kind("i686-test") == "direct", plan.reasons)
    for name, old, new, want in [
            ("b-define", "\tsh tools/put-hosts.sh $(1)", "\tsh tools/put-hosts.sh -v $(1)", "pipe64-test"),
            ("b-pattern", "\tsh tools/crypto-c.sh $*", "\tsh tools/crypto-c.sh -v $*", "pipe64-test"),
            ("b-second", "\techo second rule $(PIPE_KEYS)", "\techo 2nd rule $(PIPE_KEYS)", "pipe64-test"),
            ("b-branch", "PIPE_KEYS = a", "PIPE_KEYS = c", "pipe64-test"),
            ("b-target-var", "ground64-test: GROUND_FLAGS = -g", "ground64-test: GROUND_FLAGS = -O", "ground64-test"),
            ("b-unclaimed", "ifeq ($(X),y)", "ifeq ($(X),z)", "boot64-test"),
            ("b-endif", "\techo no x\nendif", "\techo no x, really\nendif", "pipe64-test"),
            ("b-colon-eq", "numa64-test: NUMA_FLAGS := -v", "numa64-test: NUMA_FLAGS := -q", "numa64-test"),
            ("b-cond-var", "HAVE_X = yes", "HAVE_X = no", "boot64-test")]:
        change, plan = plan_for(branch(name, {"Makefile": mk_text.replace(old, new)}))
        check(f"Makefile: {name} chooses {want}", want in plan.reasons, plan.reasons)
    change, plan = plan_for(branch("b-phony", {"Makefile": mk_text.replace(".PHONY: pipe64-test numa64-test fsbench64-test",
                                                                            ".PHONY: pipe64-test numa64-test fsbench64-test ground64-test")}))
    check("Makefile: a .PHONY line is no change to the targets it lists", plan.reasons == {} and plan.notes == [], (plan.reasons, plan.notes))
    check("Makefile: an else branch's value is kept apart, the first branch's expanded",
          Makefile("ifeq ($(A),y)\nV = full\nelse\nV =\nendif\n").expand("$(V)") == "full")
    check("Makefile: a target-specific := line is no rule", "NUMA_FLAGS" not in Makefile(mk_text).rules.get("numa64-test", (0, 0, "", []))[3])
    change, plan = plan_for("b-unclaimed")
    check("Makefile: a line no rule or variable holds is said", any("no rule or variable holds" in n for n in plan.notes), plan.notes)
    for name, path in [("b-script-define", "tools/put-hosts.sh"), ("b-script-pattern", "tools/crypto-c.sh")]:
        change, plan = plan_for(branch(name, {path: "#!/bin/sh\n# 2\n"}))
        check(f"a script named only in a {name[9:]}: its users' parts", "pipe64-test" in plan.reasons, plan.reasons)
    change, plan = plan_for(branch("b-var", {}, {"kernel64/scripts/ground.c": "int main(){}\n"}))
    check("a file a rule's variable names (GROUND_C)", "ground64-test" in plan.reasons, plan.reasons)
    # Unmapped files; files the map says need no boot.
    change, plan = plan_for(branch("b-odd", {"odd/thing.txt": "y\n", "docs/a.md": "b\n"}))
    check("a file no line matches: unmapped, @default taken",
          plan.unmapped == ["odd/thing.txt"] and set(plan.reasons) == {"boot64-test", "aarch64-test"}, (plan.unmapped, plan.reasons))
    change, plan = plan_for(branch("b-docs", {"docs/a.md": "c\n"}))
    check("docs only: no parts, the checks still", plan.reasons == {} and "ready-check" in plan.checks, plan.reasons)
    # The bootloader's pointer.
    B = os.path.join(work, "bl-src")
    os.makedirs(B)
    git(B, "init", "-q", "-b", "main")
    write(B, "stage2.asm", "cli\n")
    git(B, "add", "-A")
    git(B, "commit", "-q", "-m", "bl")
    git(R, "checkout", "-q", "main")
    git(R, "-c", "protocol.file.allow=always", "submodule", "add", "-q", B, "bootloader")
    git(R, "commit", "-q", "-m", "bl")
    with_bl = git(R, "rev-parse", "HEAD").strip()
    git(R, "checkout", "-q", "-B", "b-bl", with_bl)
    write(os.path.join(R, "bootloader"), "stage2.asm", "cli\nhlt\n")
    git(os.path.join(R, "bootloader"), "commit", "-q", "-am", "bl2")
    git(R, "commit", "-q", "-am", "bl moved")
    change = Change(Git(R), f"{with_bl}...b-bl", Git(kgit))
    plan = choose(change, tm, mk_text, mk_text)
    check("the bootloader's pointer: the path bootloader, its map line",
          change.files == {"bootloader"} and "fault64-nx-test" in plan.reasons, (change.files, plan.reasons))
    # The selection: wide via lists, parts outside test64, not built ones.
    plan = Plan()
    plan.parts_order = ["boot64-test"] + [f"p{i}-test" for i in range(WIDE + 1)]
    plan.wide = False
    plan.add("boot64-test", "direct", "x")
    for i in range(WIDE + 1):
        plan.add(f"p{i}-test", "via", "y")
    plan.add("i686-test", "direct", "z")
    run, listed = select(plan)
    check("selection: more than WIDE via parts listed, not run; outside test64 listed",
          run == ["boot64-test"] and len(listed) == WIDE + 2, (run, listed))
    plan.wide = True
    run, listed = select(plan, enabled={"boot64-test"} | {f"p{i}-test" for i in range(3)}, outside=True)
    check("selection: --wide and --outside run them; a part not built here listed",
          len(run) == 5 and "i686-test" in run and len(listed) == WIDE - 2, (run, listed))
    check("order: boot64 first, then the shortest", order(["x-test", "boot64-test", "y-test"], {"x-test": 50, "y-test": 5})
          == ["boot64-test", "y-test", "x-test"])
    check("times: a stalled record (over an hour) dropped, the first file wins, in a file its last line",
          _times_test(work) == {"a": 12.0, "b": 7.0}, _times_test(work))
    # The code review's cases: renames, private modules, exported macros.
    change, plan = plan_for(branch("b-rename", {"docs/a.md": None, "odd/moved.txt": "a\n"}))
    check("a rename: its old path is a change too", "docs/a.md" in change.files and "odd/moved.txt" in change.files, change.files)
    change, plan = plan_for(branch("b-private", {"taajfs/src/lib.rs": "mod bitmap;\npub mod y;\n", "taajfs/src/bitmap.rs": "// b\n"}))
    base_private = change.branch
    branch("b-private-2", {"taajfs/src/bitmap.rs": "// b 2\n"}, start=base_private)
    change, plan = plan_for(f"{base_private}..b-private-2")
    check("(only bitmap.rs changed there)", change.files == {"taajfs/src/bitmap.rs"}, change.files)
    check("a private module: the crate's users too (reached through its public modules)",
          "fileserver" in plan.host and "taajfs" in plan.host, plan.host)
    branch("b-macro", {"taajfs/src/mac.rs": "#[macro_export]\nmacro_rules! m { () => {} }\n"}, start=base_private)
    change, plan = plan_for(f"{base_private}..b-macro")
    check("a file exporting a macro: the crate's users too", "fileserver" in plan.host, plan.host)
    change, plan = plan_for(branch("b-testmod", {"taajfs/src/lib.rs": "pub mod y;\n#[cfg(test)]\nmod tests;\n",
                                                  "taajfs/src/tests.rs": "// t\n"}, start=base_private))
    base_testmod = change.branch
    branch("b-testmod-2", {"taajfs/src/tests.rs": "// t 2\n"}, start=base_testmod)
    change, plan = plan_for(f"{base_testmod}..b-testmod-2")
    check("a #[cfg(test)] module: its crate's host tests only", set(plan.host) == {"taajfs"}, plan.host)
    # A failed build stops the run even with --keep-going: the parts would
    # test the last build (-o).
    def waits(argv, log):
        with open(log, "w") as f:
            f.write("quick-test: locked at 1100\n")   # started at 1000: it waited 100 s
        return 0
    wait_out = io.StringIO()
    wr = Runner(os.path.join(work, "wait"), call=waits, clock=iter([0, 130]).__next__, out=wait_out,
                now=iter([1000, 1130]).__next__)
    wr.step("x64-test", BOOT_LOCK + ["make", "x64-test"])
    check("a step's time is from when it held its locks; the wait is said",
          wr.results[-1][2] == 30 and "waited 2 min" in wait_out.getvalue(), (wr.results, wait_out.getvalue()))
    check("a failed build stops --keep-going (and a failed part does not)",
          Runner(os.path.join(work, "brk"), keep_going=True, out=io.StringIO(), call=lambda a, l: 1).step("build: x", ["b"]) is False
          and Runner(os.path.join(work, "brk"), keep_going=True, out=io.StringIO(), call=lambda a, l: 1).step("x64-test", ["p"]) is True)
    # --run: the steps, their locks, stopping at the first failure.
    change, plan = plan_for(branch("b-run", {"taajfs/src/lib.rs": "// run\n"}))
    calls = []

    def fake(argv, log, fail=("fsbench64-test",)):
        calls.append(argv)
        with open(log, "w") as f:
            f.write("said\n")
        return 1 if argv[-1] in fail else 0

    tree = os.path.join(work, "tree")
    os.makedirs(tree)
    ticks = iter(range(0, 10000, 5))
    buf = io.StringIO()
    runner = Runner(tree, call=fake, clock=lambda: next(ticks), out=buf)
    run, _ = select(plan)
    run = order(run, {})
    ok = run_plan(plan, change, run, runner, times_file=os.path.join(tree, "times"))
    names = [r[0] for r in runner.results]
    check("--run: checks, host tests, one build, the parts in order; stops at the first failure",
          not ok and names[0] == "check: ready-check" and names[-1] == "fsbench64-test"
          and "host: taajfs" in names and any(n.startswith("build: ") for n in names)
          and "boot64-test" in names and names.index("boot64-test") < names.index("fsbench64-test"), names)
    builds = [c for c in calls if "build:" in " ".join(c) or (len(c) > len(BUILD_LOCK) and c[:len(BUILD_LOCK)] == BUILD_LOCK
                                                              and "-j4" in c)]
    check("--run: a prerequisite that is a test (smp64-test) is not built under the build lock; the parts skip it",
          not any("smp64-test" in c for c in builds) and "smp64-test" not in names, builds)
    check("--run: every step in a memory-capped scope (the OOM of 2027-01-01)",
          all(any(w.startswith("MemoryMax=") for w in c) for c in calls), [c for c in calls if not any(w.startswith("MemoryMax=") for w in c)])
    boot = [c for c in calls if c[-1] == "boot64-test"][0]
    hosts = [c for c in calls if "cargo test" in " ".join(c)]
    check("--run: parts under the test64 and build locks, host tests and builds under the build lock's scope",
          boot[:len(BOOT_LOCK)] == BOOT_LOCK and all(c[:len(BUILD_LOCK)] == BUILD_LOCK for c in hosts)
          and "-o" in boot and "iso64" in boot and boot[boot.index("smp64-test") - 1] == "-o", (boot, hosts))
    summary = open(os.path.join(tree, "build", "quick-test", "summary.txt")).read()
    check("--run: the summary says what failed and what was not run",
          "FAILED: fsbench64-test" in summary and summary.count("passed ") >= 3, summary)
    times = open(os.path.join(tree, "times")).read()
    check("--run: passed parts' and host tests' seconds written, a failed one's not",
          "boot64-test 5 " in times and "host:taajfs 5 " in times and "fsbench64-test" not in times, times)
    calls.clear()
    runner = Runner(tree, keep_going=True, call=fake, clock=lambda: next(ticks), out=buf)
    run_plan(plan, change, run, runner, times_file=os.path.join(tree, "times"))
    check("--run --keep-going: every step run after a failure", len(calls) == len(runner.results) and
          runner.results[-1][0] == run[-1], [r[0] for r in runner.results])
    change, plan = plan_for(branch("b-tree", {"odd/t.txt": "t\n"}))
    clean = tree_head_check(R, change)
    write(R, "odd/t.txt", "edited\n")
    dirty = tree_head_check(R, change)
    git(R, "checkout", "-q", "--", "odd/t.txt")
    git(R, "checkout", "-q", "b-rename")
    moved = tree_head_check(R, change)
    check("the tree check: clean passes; an edit, or another HEAD, refused",
          clean is None and dirty and "odd/t.txt" in dirty and moved and "not b-tree" in moved, (clean, dirty, moved))
    # The guard: no self-test in the real tree.
    check("--self-test refuses this tree", self_test_guard(ROOT) and self_test_guard(os.path.join(ROOT, "build")))
    shutil.rmtree(work, ignore_errors=True)
    print(f"quick-test self-test: {'FAILED: ' + '; '.join(failed) if failed else 'passed'}")
    return 1 if failed else 0


def self_test_guard(path):
    """True when PATH may not be a self-test's SCRATCH (this tree, or in it)."""
    S = os.path.realpath(path)
    return S == ROOT or S.startswith(ROOT + os.sep) or ROOT.startswith(S + os.sep)


def _times_test(work):
    a, b = os.path.join(work, "t1"), os.path.join(work, "t2")
    with open(a, "w") as f:
        f.write("a 10 2027-01-01\nb 99999\n# c 3\na 12\n")
    with open(b, "w") as f:
        f.write("a 20\nb 7\n")
    return read_times([a, b, os.path.join(work, "none")])


# ---- main -------------------------------------------------------------------------

def main(argv):
    limit_self()
    args = [a for a in argv if not a.startswith("--")]
    flags = [a for a in argv if a.startswith("--")]
    known = {"--run", "--keep-going", "--wide", "--outside", "--check-map", "--self-test"}
    tree = ROOT
    for f in flags:
        if f.startswith("--tree="):
            tree = os.path.abspath(f.split("=", 1)[1])
        elif f not in known:
            print(f"quick-test: unknown option {f}\n" + __doc__.split("\n\n")[1])
            return 2
    if "--self-test" in flags:
        if len(args) != 1 or not args[0]:
            print("usage: python3 tools/quick-test.py --self-test SCRATCH - SCRATCH is a directory to work in, outside "
                  "this tree; nothing outside it is written")
            return 2
        if self_test_guard(args[0]):
            print(f"quick-test: --self-test: {os.path.realpath(args[0])} is this tree or holds it: give a scratch "
                  "directory outside it")
            return 2
        os.makedirs(args[0], exist_ok=True)
        return self_test(args[0])
    test_map = TestMap(open(os.path.join(ROOT, "tools", "test-map.txt")).read())
    if "--check-map" in flags:
        problems, count = check_map(test_map, Makefile(open(os.path.join(ROOT, "Makefile")).read()))
        for p in problems:
            print(f"quick-test: {p}")
        if problems:
            print(f"quick-test: the map's check FAILED ({len(problems)} problems)")
            return 1
        print(f"quick-test: the map names every one of the {count} test64 parts")
        return 0
    repo = Git(tree)
    change = Change(repo, args[0] if args else "origin/main...HEAD", Git(os.path.join(tree, "kernel")))
    plan = choose(change, test_map, repo.show(change.branch, "Makefile") or "",
                  repo.show(change.merge_base, "Makefile"), wide="--wide" in flags)
    times = read_times([os.path.join(tree, "build", "quick-test", "times"), os.path.join(tree, "build", "test64-times"),
                        os.path.join(ROOT, "tools", "test-times.txt")])
    enabled = enabled_parts(tree) if "--run" in flags else None
    run = say(plan, change, times, enabled, "--outside" in flags)
    if "--run" not in flags:
        return 0
    if os.path.exists(os.path.join(tree, "build", "taaj-disk.img")):
        # The first checkout's disk holds the user's files: no builds or
        # boots there (CLAUDE.local.md); a branch is tested in its own tree.
        print(f"quick-test: {tree} holds build/taaj-disk.img (a user's files): --run in a tree of its own (--tree=DIR)")
        return 2
    problem = tree_head_check(tree, change)
    if problem:
        print(f"quick-test: {problem}")
        return 2
    ok = run_plan(plan, change, run, Runner(tree, keep_going="--keep-going" in flags))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
