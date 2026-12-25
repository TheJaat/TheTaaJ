#!/usr/bin/env python3
"""xkb-tables.py - the keyboard layouts' tables of input/src/lib.rs (K234),
from xkb.

    usage: tools/xkb-tables.py LAYOUT[(VARIANT)] [NAME]...
           tools/xkb-tables.py --check input/src/lib.rs

libxkbcommon (through ctypes) compiles each layout of the host's
xkeyboard-config (rules evdev, model pc105, the right Alt as xkb's own
layout makes it) and is asked, key by key, which keysym plain, Shift,
Mod5 (AltGr) and Shift+Mod5 give, and at which level. Each table is one
character a PC key code (Linux's evdev numbering, 0 to 0x56), as
`Layout::tables` reads them; printed as Rust `const`s, NAME_PLAIN,
NAME_SHIFTED, NAME_ALTGR and NAME_ALTGR_SHIFT.

The rules, those of layouts-2, k234-scripts-1 and k234-ime-2 (whose
generators were not kept; this one gives their tables back):

- The keys with characters are the four rows (codes 2-13, 16-27,
  30-41, 43-53) and the ISO key (86). The others are the US table's
  (Escape, Backspace, Tab, Enter, the keypad's *, Space), and on the
  third and fourth levels nothing.
- A level reached only by falling back to a lower one (a key whose type
  has no third level, asked with AltGr) makes nothing.
- A dead key makes its mark (U+0300 grave, U+0301 acute, U+0302
  circumflex, U+0303 tilde, U+0308 diaeresis): `compose`'s five. Any
  other dead key makes nothing; so does a combining mark typed as a
  character (these tables read a mark as a dead key).
- A keysym with no character (an arrow, a modifier, VoidSymbol) makes
  nothing.

`--check FILE` regenerates every generated table FILE has (the layouts
in CHECKED below) and says which differ: how this generator was first
proved, and is proved again after any change to it.
"""
import ctypes
import ctypes.util
import re
import sys

XKB = ctypes.CDLL(ctypes.util.find_library("xkbcommon") or "libxkbcommon.so.0")


class RuleNames(ctypes.Structure):
    _fields_ = [(name, ctypes.c_char_p) for name in ("rules", "model", "layout", "variant", "options")]


XKB.xkb_context_new.restype = ctypes.c_void_p
XKB.xkb_keymap_new_from_names.restype = ctypes.c_void_p
XKB.xkb_keymap_new_from_names.argtypes = [ctypes.c_void_p, ctypes.POINTER(RuleNames), ctypes.c_int]
XKB.xkb_state_new.restype = ctypes.c_void_p
XKB.xkb_state_new.argtypes = [ctypes.c_void_p]
XKB.xkb_state_unref.argtypes = [ctypes.c_void_p]
XKB.xkb_keymap_mod_get_index.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
XKB.xkb_keymap_mod_get_index.restype = ctypes.c_uint32
XKB.xkb_state_update_mask.argtypes = [ctypes.c_void_p] + [ctypes.c_uint32] * 6
XKB.xkb_state_key_get_one_sym.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
XKB.xkb_state_key_get_one_sym.restype = ctypes.c_uint32
XKB.xkb_state_key_get_level.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_uint32]
XKB.xkb_state_key_get_level.restype = ctypes.c_uint32
XKB.xkb_keysym_to_utf32.argtypes = [ctypes.c_uint32]
XKB.xkb_keysym_to_utf32.restype = ctypes.c_uint32
XKB.xkb_keysym_get_name.argtypes = [ctypes.c_uint32, ctypes.c_char_p, ctypes.c_size_t]

CONTEXT = XKB.xkb_context_new(0)

TABLE = 0x57
CHARACTER_KEYS = set(range(2, 14)) | set(range(16, 28)) | set(range(30, 42)) | set(range(43, 54)) | {86}
US_PLAIN = "\0\x1b1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 " + "\0" * 28 + "\0"
US_SHIFTED = "\0\x1b!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 " + "\0" * 28 + "\0"
DEAD = {
    "dead_grave": "\u0300",
    "dead_acute": "\u0301",
    "dead_circumflex": "\u0302",
    "dead_tilde": "\u0303",
    "dead_diaeresis": "\u0308",
}


def keymap(layout):
    match = re.fullmatch(r"([a-z]+)(?:\(([a-z0-9_]+)\))?", layout)
    if not match:
        sys.exit(f"xkb-tables: {layout}: not LAYOUT or LAYOUT(VARIANT)")
    names = RuleNames(b"evdev", b"pc105", match.group(1).encode(), (match.group(2) or "").encode(), None)
    made = XKB.xkb_keymap_new_from_names(CONTEXT, ctypes.byref(names), 0)
    if not made:
        sys.exit(f"xkb-tables: xkb could not compile {layout}")
    return made


def character(sym):
    name = ctypes.create_string_buffer(64)
    XKB.xkb_keysym_get_name(sym, name, 64)
    name = name.value.decode()
    if name.startswith("dead_"):
        return DEAD.get(name, "\0")
    code = XKB.xkb_keysym_to_utf32(sym)
    if code == 0:
        return "\0"
    c = chr(code)
    # A combining mark typed as a character: these tables read a mark as
    # a dead key, so it would be one - nothing instead.
    if 0x300 <= code <= 0x36F:
        return "\0"
    return c


def tables(layout):
    made = keymap(layout)
    shift = 1 << XKB.xkb_keymap_mod_get_index(made, b"Shift")
    mod5 = 1 << XKB.xkb_keymap_mod_get_index(made, b"Mod5")
    out = []
    for mods, level_wanted in ((0, 0), (shift, 1), (mod5, 2), (shift | mod5, 3)):
        state = XKB.xkb_state_new(made)
        XKB.xkb_state_update_mask(state, mods, 0, 0, 0, 0, 0)
        row = []
        for code in range(TABLE):
            if code not in CHARACTER_KEYS:
                row.append((US_PLAIN if level_wanted != 1 else US_SHIFTED)[code] if level_wanted < 2 else "\0")
                continue
            key = code + 8
            level = XKB.xkb_state_key_get_level(state, key, 0)
            if level != level_wanted and level_wanted >= 2:
                row.append("\0")
                continue
            row.append(character(XKB.xkb_state_key_get_one_sym(state, key)))
        XKB.xkb_state_unref(state)
        out.append("".join(row))
    return out


def rust(text):
    escaped = []
    for c in text:
        if c == "\0":
            escaped.append("\\0")
        elif c == "\x1b":
            escaped.append("\\x1b")
        elif c == "\x08":
            escaped.append("\\x08")
        elif c == "\t":
            escaped.append("\\t")
        elif c == "\n":
            escaped.append("\\n")
        elif c == "\\":
            escaped.append("\\\\")
        elif c == '"':
            escaped.append('\\"')
        elif 0x300 <= ord(c) <= 0x36F:
            escaped.append(f"\\u{{{ord(c):04X}}}")
        else:
            escaped.append(c)
    return '"' + "".join(escaped) + '"'


def unrust(literal):
    out, i = [], 0
    while i < len(literal):
        c = literal[i]
        if c != "\\":
            out.append(c)
            i += 1
            continue
        nxt = literal[i + 1]
        if nxt == "0":
            out.append("\0"); i += 2
        elif nxt == "x":
            out.append(chr(int(literal[i + 2:i + 4], 16))); i += 4
        elif nxt == "u":
            end = literal.index("}", i)
            out.append(chr(int(literal[i + 3:end], 16))); i = end + 1
        elif nxt == "t":
            out.append("\t"); i += 2
        elif nxt == "n":
            out.append("\n"); i += 2
        else:
            out.append(nxt); i += 2
    return "".join(out)


# The tables input/src/lib.rs has from xkb: NAME, xkb's layout, and
# which of plain, shifted, AltGr, AltGr+Shift are generated.
CHECKED = [
    ("COLEMAK", "us(colemak)", (0, 1, 2, 3)),
    ("SE", "se", (0, 1, 2, 3)),
    ("FI", "fi", (2, 3)),
    ("PT", "pt", (0, 1, 2, 3)),
    ("CH", "ch(de)", (0, 1, 2, 3)),
    ("RU", "ru", (0, 1)),
    ("GR", "gr", (0, 1, 2, 3)),
    ("UA", "ua", (0, 1, 2, 3)),
    ("BG", "bg", (0, 1)),
    ("RS", "rs", (0, 1, 2, 3)),
    ("DE", "de", (0, 1, 2, 3)),
    ("FR", "fr", (0, 1, 2, 3)),
    ("GB", "gb", (0, 1, 2, 3)),
    ("ES", "es", (0, 1, 2, 3)),
    ("IT", "it", (0, 1, 2, 3)),
]
SUFFIXES = ("PLAIN", "SHIFTED", "ALTGR", "ALTGR_SHIFT")


def check(path):
    source = open(path, encoding="utf-8").read()
    bad = 0
    for name, layout, which in CHECKED:
        made = tables(layout)
        for n in which:
            const = f"{name}_{SUFFIXES[n]}"
            found = re.search(r"^const " + const + r': &str = "((?:[^"\\]|\\.)*)";', source, re.M)
            if not found:
                print(f"{const}: not in {path}")
                bad += 1
                continue
            have = unrust(found.group(1))
            if have != made[n]:
                bad += 1
                diff = [(i, have[i] if i < len(have) else None, made[n][i]) for i in range(len(made[n])) if i >= len(have) or have[i] != made[n][i]]
                print(f"{const} ({layout}): differs at {diff[:8]}")
    print("xkb-tables: every table as xkb makes it" if bad == 0 else f"xkb-tables: {bad} tables differ")
    return bad


def main(arguments):
    if arguments[:1] == ["--check"] and len(arguments) == 2:
        sys.exit(1 if check(arguments[1]) else 0)
    if not arguments:
        sys.exit(__doc__)
    for layout in arguments:
        name = re.sub(r"[^A-Z0-9]", "_", layout.upper())
        for suffix, table in zip(SUFFIXES, tables(layout)):
            print(f"const {name}_{suffix}: &str = {rust(table)};")


if __name__ == "__main__":
    main(sys.argv[1:])
