#!/usr/bin/env python3
"""Host tests of tools/new-app.py (app-template-1):
`python3 tools/new-app-test.py` (or `make new-app-host-test`).

Never against the real tree: each test makes a scratch tree in a
temporary directory holding copies of only what the tool reads and
changes - the Makefile, user/manifests/list.rs, gui/src/apps.rs, the
shell's and sh's lists of their own words - and a few empty files
standing for the programs, manifests and menu entries the name check
looks at. The tool is run on it with --root.

Covered: the name and title checks; refusing to overwrite a file or add
a line that is there (the tree left as it was, byte for byte); --dry-run
writing nothing; what is made, file by file and line by line, for a Rust
and a C application; the registrations in order (list.rs in byte order,
OPTIONAL last, the Makefile's line above its marker); and a failure half
way through undone."""
import contextlib
import hashlib
import importlib.util
import io
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
REAL = os.path.dirname(HERE)

spec = importlib.util.spec_from_file_location("new_app", os.path.join(HERE, "new-app.py"))
new_app = importlib.util.module_from_spec(spec)
spec.loader.exec_module(new_app)

# Copied from the real tree: what the tool edits, and what it reads for
# the shell's words. Read only there.
COPIED = ["Makefile", "user/manifests/list.rs", "gui/src/apps.rs", "user/src/bin/shell.rs", "libc/src/sh.rs"]
# Stand-ins for what the name check lists.
EMPTY = ["tools/put-cmake.sh", "user/src/bin/greet.rs", "user/src/bin/common/mod.rs", "libc/programs/cprimes.c", "taajui/c/notes.c",
         "user/manifests/greet.manifest", "user/manifests/ld.lld.manifest", "gui/apps/terminal.entry",
         "gui/apps/optional/clock.entry", "taajui/apps/notes.entry"]
ENTRIES = {"tools/put-cmake.sh": 'put bin/cmake "$CMAKE"\nfor program in ctest cpack; do\n    put "bin/$program" x\ndone\n',
           "gui/apps/terminal.entry": "name Terminal\nprogram terminal\n",
           "gui/apps/optional/clock.entry": "name Clock\nprogram clock\n",
           "taajui/apps/notes.entry": "name Notes\nprogram notes\n"}


def snapshot(root):
    """Every file under ROOT, its path and its bytes' hash."""
    found = {}
    for directory, subdirectories, files in os.walk(root):
        for name in files:
            path = os.path.join(directory, name)
            if os.path.islink(path):
                # A link (perhaps broken): what it points at.
                found[os.path.relpath(path, root)] = "link " + os.readlink(path)
                continue
            with open(path, "rb") as f:
                found[os.path.relpath(path, root)] = hashlib.sha256(f.read()).hexdigest()
        for name in subdirectories:
            found[os.path.relpath(os.path.join(directory, name), root) + "/"] = "directory"
    return found


class Tree(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="new-app-test-")
        for path in COPIED:
            os.makedirs(os.path.dirname(os.path.join(self.root, path)), exist_ok=True)
            shutil.copyfile(os.path.join(REAL, path), os.path.join(self.root, path))
        for path in EMPTY:
            os.makedirs(os.path.dirname(os.path.join(self.root, path)), exist_ok=True)
            with open(os.path.join(self.root, path), "w") as f:
                f.write(ENTRIES.get(path, ""))
        # The real files hold no application the tool made: a test never
        # depends on one left in the tree.
        with open(os.path.join(self.root, "Makefile")) as f:
            makefile = f.read()
        self.assertEqual(makefile.count(new_app.MAKEFILE_MARKER), 1)

    def tearDown(self):
        shutil.rmtree(self.root)

    def run_tool(self, *arguments):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            status = new_app.main(list(arguments) + ["--root", self.root])
        return status, out.getvalue(), err.getvalue()

    def read(self, path):
        with open(os.path.join(self.root, path)) as f:
            return f.read()


class Names(Tree):
    def test_good_names_pass(self):
        for name in ["my-app", "a1", "todo", "x2-y3", "a" * new_app.NAME_MAX]:
            new_app.check_name(name, self.root)

    def test_bad_names_are_refused(self):
        for name in ["", "Bad", "1app", "a_b", "-a", "a-", "a--b", "a.b", "a b", "naïve", "a/b", "../x", "a" * (new_app.NAME_MAX + 1)]:
            with self.assertRaises(new_app.Refused, msg=name):
                new_app.check_name(name, self.root)

    def test_names_the_tree_has_are_refused(self):
        # A Rust program, a directory of user/src/bin, a C program, a C
        # application, manifests (one with a dot), a system entry and its
        # program, an optional entry, a package's entry, a Makefile list
        # (DISK_PROGRAMS, C_TOOLS), the shell's own words, sh's builtins and
        # reserved words, and the tool's reserved words.
        # Programs put on the disks by name (pdpmake's make, ground), the
        # packages (libc, taajui, pcounter), and what Cargo refuses.
        for name in ["greet", "common", "cprimes", "notes", "terminal", "clock", "ls", "grep", "help", "cd", "echo", "if", "done", "app", "new-app", "system",
                     "make", "ground", "cmake", "ctest", "cpack", "libc", "libc-dev", "taajui", "pcounter", "build", "deps", "examples", "incremental", "taaj"]:
            with self.assertRaises(new_app.Refused, msg=name):
                new_app.check_name(name, self.root)

    def test_the_real_put_scripts(self):
        # The tree's own tools/put-*.sh (read only): the programs they put
        # in /bin are taken; the words of their other loops (fonts,
        # directories) are not.
        shutil.copytree(os.path.join(REAL, "tools"), os.path.join(self.root, "tools"), dirs_exist_ok=True,
                        ignore=lambda directory, names: [n for n in names if not (n.startswith("put-") and n.endswith(".sh"))])
        for name in ["cmake", "ctest", "cpack", "llc", "llvm-tblgen", "tcc"]:
            with self.assertRaises(new_app.Refused, msg=name):
                new_app.check_name(name, self.root)
        for name in ["share", "sans", "serif", "include", "tmp", "aarch64", "tr", "d", "f"]:
            new_app.check_name(name, self.root)

    def test_titles(self):
        for title in ["Todo", "My App 2", "Notes & lists", "A-b (c) d.e: f!?/+_;"]:
            new_app.check_title(title)
        for title in ["", " a", "a ", "a  b", "a,b", "Hm??/x", 'a"b', "a\\b", "a#b", "a%b", "a$b", "a`b", "a{b", "a'b", "naïve", "a\tb", "x" * (new_app.TITLE_MAX + 1)]:
            with self.assertRaises(new_app.Refused, msg=title):
                new_app.check_title(title)

    def test_a_title_a_menu_entry_shows_is_refused(self):
        for title in ["Terminal", "clock", "NOTES"]:
            with self.assertRaises(new_app.Refused, msg=title):
                new_app.check_title(title, self.root)
        new_app.check_title("Terminal two", self.root)

    def test_the_default_title(self):
        self.assertEqual(new_app.default_title("my-todo-list"), "My Todo List")

    def test_a_refused_name_writes_nothing(self):
        before = snapshot(self.root)
        status, out, err = self.run_tool("greet")
        self.assertEqual(status, 1)
        self.assertIn("refused", err)
        self.assertEqual(out, "")
        self.assertEqual(snapshot(self.root), before)

    def test_a_bad_command_line(self):
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as stop:
            new_app.main(["--root", self.root])
        self.assertEqual(stop.exception.code, 2)


class Refusing(Tree):
    def assert_refused_and_unchanged(self, *arguments, why):
        before = snapshot(self.root)
        status, out, err = self.run_tool(*arguments)
        self.assertEqual(status, 1, out + err)
        self.assertIn(why, err)
        self.assertIn("Nothing was written", err)
        self.assertEqual(snapshot(self.root), before)

    def test_a_file_there_is_not_overwritten(self):
        # One of the files it would make, each in turn, there already.
        for path in ["user/src/bin/todo.rs", "user/manifests/todo.manifest", "gui/apps/optional/todo.entry", "tools/app-tests/todo-test.sh"]:
            full = os.path.join(self.root, path)
            os.makedirs(os.path.dirname(full), exist_ok=True)
            with open(full, "w") as f:
                f.write("mine\n")
            # A program, manifest or entry of the name: the name check
            # refuses first ("... already"); the test script: the file check.
            self.assert_refused_and_unchanged("todo", why="already")
            self.assertEqual(self.read(path), "mine\n")
            os.remove(full)

    def test_a_c_file_there_is_not_overwritten(self):
        os.makedirs(os.path.join(self.root, "tools/app-tests"))
        with open(os.path.join(self.root, "tools/app-tests/todo-test.sh"), "w") as f:
            f.write("mine\n")
        self.assert_refused_and_unchanged("todo", "--c", why="tools/app-tests/todo-test.sh is there already")

    def test_a_link_there_is_not_followed(self):
        os.makedirs(os.path.join(self.root, "tools/app-tests"))
        os.symlink("/nonexistent", os.path.join(self.root, "tools/app-tests/todo-test.sh"))
        self.assert_refused_and_unchanged("todo", why="is there already")

    def test_a_line_there_is_not_added_again(self):
        # Each of the three registrations there already (from a half-removed
        # application), with no file of its own.
        cases = [
            ("user/manifests/list.rs", lambda t: t.replace('    ("greet", include_str!("greet.manifest")),',
                                                           '    ("greet", include_str!("greet.manifest")),\n    ("todo", include_str!("todo.manifest")),'), "list.rs names todo"),
            ("gui/src/apps.rs", lambda t: t.replace(new_app.OPTIONAL_START, new_app.OPTIONAL_START + '\n    ("todo.entry", include_str!("../apps/optional/todo.entry")),'), "OPTIONAL names todo.entry"),
            ("Makefile", lambda t: t.replace(new_app.MAKEFILE_MARKER, "C_APP_PROGRAMS += todo\n" + new_app.MAKEFILE_MARKER), "in the applications' lists"),
        ]
        for path, change, why in cases:
            original = self.read(path)
            with open(os.path.join(self.root, path), "w") as f:
                f.write(change(original))
            # todo is not taken by the name check for list.rs/apps.rs (no
            # file): the registration itself refuses. The Makefile's list
            # line makes the name taken already.
            self.assert_refused_and_unchanged("todo", why=why if path != "Makefile" else "already")
            with open(os.path.join(self.root, path), "w") as f:
                f.write(original)

    def test_no_marker_in_the_makefile(self):
        makefile = self.read("Makefile").replace(new_app.MAKEFILE_MARKER + "\n", "")
        with open(os.path.join(self.root, "Makefile"), "w") as f:
            f.write(makefile)
        self.assert_refused_and_unchanged("todo", why="is not there once")

    def test_made_once_then_refused(self):
        status, _, _ = self.run_tool("todo")
        self.assertEqual(status, 0)
        self.assert_refused_and_unchanged("todo", why="already")
        self.assert_refused_and_unchanged("todo", "--c", why="already")

    def test_a_failure_half_way_is_undone(self):
        before = snapshot(self.root)
        replace = os.replace
        calls = []

        def failing(source, target):
            calls.append(target)
            if len(calls) == 2:
                raise OSError(28, "No space left on device")
            replace(source, target)

        os.replace = failing
        try:
            status, out, err = self.run_tool("todo")
        finally:
            os.replace = replace
        self.assertEqual(status, 1)
        self.assertIn("No space left", err)
        # Nothing left: not the new files, their directory, or the
        # temporary file of the failed rename.
        self.assertEqual(snapshot(self.root), before)


    def test_a_failure_while_making_the_files_is_undone(self):
        before = snapshot(self.root)
        chmod = os.chmod
        calls = []

        def failing(path, mode):
            calls.append(path)
            if len(calls) == 4:
                raise OSError(13, "Permission denied")
            chmod(path, mode)

        os.chmod = failing
        try:
            status, out, err = self.run_tool("todo")
        finally:
            os.chmod = chmod
        self.assertEqual(status, 1)
        # Everything gone again, tools/app-tests/ too.
        self.assertEqual(snapshot(self.root), before)


class DryRun(Tree):
    def test_it_writes_nothing_and_says_what(self):
        before = snapshot(self.root)
        status, out, err = self.run_tool("todo", "--title", "My Todo", "--dry-run")
        self.assertEqual((status, err), (0, ""))
        self.assertEqual(snapshot(self.root), before)
        self.assertIn("Would make todo, a Rust application", out)
        for path in ["user/src/bin/todo.rs", "user/manifests/todo.manifest", "gui/apps/optional/todo.entry", "tools/app-tests/todo-test.sh"]:
            self.assertIn(f"new      {path}", out)
        self.assertIn("APP_PROGRAMS += todo", out)
        self.assertIn("Nothing was written (--dry-run).", out)
        self.assertNotIn("Next:", out)

    def test_a_dry_run_is_refused_as_a_run_is(self):
        status, _, err = self.run_tool("greet", "--dry-run")
        self.assertEqual(status, 1)
        self.assertIn("refused", err)


class Made(Tree):
    def made(self, *arguments):
        before = snapshot(self.root)
        status, out, err = self.run_tool(*arguments)
        self.assertEqual((status, err), (0, ""))
        after = snapshot(self.root)
        new = sorted(path for path in set(after) - set(before) if not path.endswith("/"))
        self.new_directories = sorted(path for path in set(after) - set(before) if path.endswith("/"))
        changed = sorted(path for path in before if before[path] != after[path])
        return new, changed, out

    def check_common(self, name, title, c):
        manifest = self.read(f"user/manifests/{name}.manifest")
        self.assertEqual([line for line in manifest.splitlines() if not line.startswith("#")], ["uses windows"])
        entry = self.read(f"gui/apps/optional/{name}.entry")
        self.assertEqual([line for line in entry.splitlines() if not line.startswith("#")],
                         [f"name {title}", f"program {name}", "icon app", "category accessories"])
        # list.rs: the line where byte order puts it, and the list still in order.
        listed = re.findall(r'^    \("([^"]+)", include_str!\("([^"]+)"\)\),$', self.read("user/manifests/list.rs"), re.M)
        names = [n for n, _ in listed]
        self.assertIn((name, f"{name}.manifest"), listed)
        self.assertEqual(names, sorted(names, key=str.encode))
        # apps.rs: last in OPTIONAL.
        apps = self.read("gui/src/apps.rs")
        optional = apps[apps.index(new_app.OPTIONAL_START):]
        optional = optional[: optional.index("\n];")]
        self.assertTrue(optional.endswith(f'    ("{name}.entry", include_str!("../apps/optional/{name}.entry")),'), optional[-200:])
        # The Makefile: the two lines just above the marker.
        lines = self.read("Makefile").split("\n")
        at = lines.index(new_app.MAKEFILE_MARKER)
        variable = "C_APP_PROGRAMS" if c else "APP_PROGRAMS"
        self.assertEqual(lines[at - 2: at], [f"# {name}: {title} (tools/new-app.py{', in C' if c else ''}).", f"{variable} += {name}"])
        # The boot test: executable, valid sh, about this program.
        test = os.path.join(self.root, f"tools/app-tests/{name}-test.sh")
        self.assertTrue(os.access(test, os.X_OK))
        self.assertEqual(subprocess.run(["sh", "-n", test]).returncode, 0)
        script = self.read(f"tools/app-tests/{name}-test.sh")
        self.assertIn(f"APP={name}\n", script)
        self.assertIn('"$SCRIPTS/qemu-boot.sh"', script)
        self.assertIn("\\[$APP\\] added: milk \\(1 line\\)", script)
        self.assertIn(f'\\"{new_app.ere(title)}\\" opened', script)
        # No placeholder left anywhere.
        for path in [f"user/manifests/{name}.manifest", f"gui/apps/optional/{name}.entry", f"tools/app-tests/{name}-test.sh"]:
            self.assertNotIn("@", self.read(path), path)

    def test_a_rust_application(self):
        new, changed, out = self.made("todo", "--title", "My Todo")
        self.assertEqual(new, ["gui/apps/optional/todo.entry", "tools/app-tests/todo-test.sh", "user/manifests/todo.manifest", "user/src/bin/todo.rs"])
        self.assertEqual(changed, ["Makefile", "gui/src/apps.rs", "user/manifests/list.rs"])
        self.check_common("todo", "My Todo", c=False)
        source = self.read("user/src/bin/todo.rs")
        self.assertNotIn("@", source)
        self.assertIn('const PROGRAM: &str = "todo";', source)
        self.assertIn('const TITLE: &str = "My Todo";', source)
        self.assertIn("taaj::program!(main);", source)
        # Only the stable interface (docs/app-guide.md, "What is stable").
        uses = re.findall(r"^use (.+);$", source, re.M)
        self.assertEqual(uses, ["alloc::string::String", "alloc::vec::Vec", "core::fmt::Write", "gfx::Rect", "gui::text::Key",
                                "gui::toolkit::{Button, Role}",
                                "gui::widgets::{column, inset, row, BarOutcome, Dialog, Form, FormEvent, MenuBar, Size, TextField, Widget}",
                                "taaj::app::{App, AppEvent}", "taaj::{eprintln, Buffer}"])
        self.assertNotRegex(source, r"theme\.(panel|text|focus|button)\b", "a Theme field: not stable - roles only")
        self.assertGreaterEqual(source.count("Change:"), 8)
        self.assertIn("Made todo, a Rust application", out)
        self.assertIn("make app64-test APP=todo", out)
        self.assertIn("1. Build:   make user64 ", out)
        # The step to About is the menu bar's.
        self.assertIn("ctrl-b see:[$APP],menu,bar,opened right ctrl-j", self.read("tools/app-tests/todo-test.sh"))
        # The menu's search waits until the entry is the one chosen.
        self.assertIn("next:chosen,My,Todo ret next:menu:,start,$APP", self.read("tools/app-tests/todo-test.sh"))

    def test_a_c_application(self):
        new, changed, out = self.made("todo-c", "--c")
        self.assertEqual(new, ["gui/apps/optional/todo-c.entry", "taajui/c/todo-c.c", "tools/app-tests/todo-c-test.sh", "user/manifests/todo-c.manifest"])
        self.assertEqual(changed, ["Makefile", "gui/src/apps.rs", "user/manifests/list.rs"])
        self.check_common("todo-c", "Todo C", c=True)
        source = self.read("taajui/c/todo-c.c")
        self.assertNotIn("@", source)
        self.assertIn('#define TITLE "Todo C"', source)
        self.assertIn("#include <taaj/ui.h>", source)
        self.assertIn('taaj_ui_app_new("todo-c")', source)
        self.assertGreaterEqual(source.count("Change:"), 6)
        self.assertIn("1. Build:   make user64 taajui64", out)
        self.assertIn("make taajui-aarch64", out)
        self.assertIn("shift-tab shift-tab shift-tab spc see:[$APP],about,shown", self.read("tools/app-tests/todo-c-test.sh"))
        # It compiles as the Makefile compiles C programs (TAAJ_CFLAGS'
        # warnings and errors), against the real libc's headers.
        clang = shutil.which("clang")
        if clang is None:
            self.skipTest("clang is not here (sudo apt install clang)")
        result = subprocess.run([clang, "--target=x86_64-unknown-none-elf", "-std=c11", "-Wall", "-Wextra", "-Werror", "-ffreestanding",
                                 "-nostdlibinc", "-isystem", os.path.join(REAL, "libc/include"), "-fsyntax-only",
                                 os.path.join(self.root, "taajui/c/todo-c.c")], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_the_report_names_exactly_what_was_made(self):
        new, changed, out = self.made("todo")
        for path in new:
            self.assertIn(f"  new      {path}\n", out)
        for path in changed:
            self.assertIn(f"  changed  {path}: + ", out)
        self.assertEqual(out.count("  new      "), len(new))
        self.assertEqual(out.count("  changed  "), len(changed))
        # The directory made for the test script is named too.
        self.assertEqual(self.new_directories, ["tools/app-tests/"])
        self.assertIn("  new dir  tools/app-tests/\n", out)

    def test_the_manifest_line_s_place(self):
        # Between the names around it in byte order: '-' before letters.
        self.made("greet-b")
        listed = re.findall(r'^    \("([^"]+)",', self.read("user/manifests/list.rs"), re.M)
        at = listed.index("greet-b")
        self.assertEqual(listed[at - 1], "greet")
        self.assertLess(listed[at].encode(), listed[at + 1].encode())

    def test_a_title_in_the_grep_pattern(self):
        self.made("todo", "--title", "A.b (c)+d?")
        self.assertIn('\\"A\\.b \\(c\\)\\+d\\?\\" opened', self.read("tools/app-tests/todo-test.sh"))
        # And it matches the display's line.
        pattern = "\\[display\\] window [0-9]+ \"" + new_app.ere("A.b (c)+d?") + "\" opened"
        line = '[display] window 5 "A.b (c)+d?" opened, 480x360 at (98, 150)\n'
        result = subprocess.run(["grep", "-qE", pattern], input=line, text=True)
        self.assertEqual(result.returncode, 0)


if __name__ == "__main__":
    unittest.main()
