# The TheTaaJ SDK: making an app without the OS's source

The SDK is one tarball, `taaj-sdk-VERSION-linux-x86_64.tar.xz`. With it you write an app for TheTaaJ in Rust or C, build it for x86_64 and AArch64, package and sign it, and run it on TheTaaJ in QEMU, with no TheTaaJ source tree. The design, and why it is the way it is: `docs/design/sdk.md` in TheTaaJ's tree. This file is the SDK's `docs/sdk.md` too.

## Quick start

```sh
# 1. What the host needs (Ubuntu 24.04 or later, x86_64):
sudo apt install python3 clang lld qemu-system-x86     # C apps and the runner
curl --proto '=https' -sSf https://sh.rustup.rs | sh   # Rust apps (rustup)

# 2. The SDK, unpacked anywhere:
tar -xJf taaj-sdk-1.0-linux-x86_64.tar.xz
export PATH="$PWD/taaj-sdk-1.0-linux-x86_64/bin:$PATH"
taaj-sdk doctor                                        # says what is missing

# 3. An app, built and run:
taaj-sdk new hello          # Rust;  taaj-sdk new hello --c  for C
cd hello
taaj-sdk run                # builds, packages, signs, boots TheTaaJ and starts it
```

`run` opens QEMU's window with TheTaaJ's desktop, types `hello &` into its terminal, and your window opens: a line of text and a Count button. The first Rust build takes a few minutes (Rust 1.100.0 is installed by rustup, and the runtime's crates are compiled once); later ones take seconds.

## What you need

| For | Install | Notes |
|---|---|---|
| everything | Python 3.11 or later | the `taaj-sdk` command |
| C apps | clang 18 or later, and lld | any clang: it has both targets |
| Rust apps | rustup | the first build installs Rust 1.100.0 with `rust-src` and `aarch64-unknown-none`; no nightly |
| `run` | QEMU (`qemu-system-x86_64`) | KVM when `/dev/kvm` can be opened, else emulated (slower) |

The SDK's own tools (`bin/pkgtool`, `bin/tfstool`) need a glibc at least as new as `VERSION`'s `glibc` line.

## The commands

| Command | What it does |
|---|---|
| `taaj-sdk new NAME [--c] [--dir DIR]` | a new app in `./NAME` |
| `taaj-sdk build [--cpu x86_64\|aarch64\|all] [--debug]` | the program, in `target/taaj/CPU/NAME` |
| `taaj-sdk package [--cpu ...]` | checks `taaj-app.toml` and stages the package in `target/taaj/CPU/package/` |
| `taaj-sdk sign [--cpu ...] [--key SEED] [--publisher NAME]` | the signed package, `target/taaj/CPU/NAME-VERSION.pkg`, checked as publisher NAME's (the app's name by default) |
| `taaj-sdk run [--headless] [--timeout S] [--net]` | TheTaaJ in QEMU with the app installed, started |
| `taaj-sdk key` | your developer key: made if missing; where it is and its id |
| `taaj-sdk publisher [--name NAME]` | your key as a publisher's: its fingerprint, and what an administrator types to trust it |
| `taaj-sdk flags CPU` | the C compiler and linker flags, for your own build system |
| `taaj-sdk doctor`, `taaj-sdk version` | the host's check; what this SDK is |

`build`, `package`, `sign` and `run` work in the current directory (the one with `taaj-app.toml`), or `--project DIR`.

## The project

```text
hello/
  taaj-app.toml     the app: name, version, what it may use, its menu entry
  Cargo.toml        (Rust) names the SDK's crate through .taaj-sdk
  src/main.rs       (Rust) or src/main.c (C)
  .taaj-sdk         a link to the SDK, made by `build` (git ignores it)
  target/           everything built
```

`taaj-app.toml`:

```toml
[app]
name = "hello"          # a-z, 0-9, '-', a letter first, at most 32: the program's and the package's name
version = "0.1.0"       # X.Y.Z
language = "rust"       # or "c"
summary = "hello, a TheTaaJ app"
uses = ["windows"]      # what it may ask TheTaaJ for (below)
sdk = "1.0"             # the least SDK it needs
toolkit = "3.2"         # Rust: the least toolkit version;  C: taajui = "1.3"

[c]                     # C only
sources = ["src/main.c"]
cflags = []

[menu]                  # optional: its row in the panel's menu
name = "Hello"
icon = "app"            # one of the desktop's icons (docs/app-guide.md)
category = "accessories"
```

- **The name** may not be one TheTaaJ's shell takes for something else first (a built-in such as `ls` or `view`, a file in `/` or `/bin`, a program the system has): `new` says so. The list is `share/reserved`.
- **`uses`**: `windows` for a window; `files` and `files.look` for the user's files, `tmp`, `net`, `audio`, `dev`, `proc`, `init`, `packages` - `share/grants` lists them all, and at most how many. Nothing that administers is ever given to a package's program; TheTaaJ checks this again at every start.

## Writing the app

- **Rust**: `no_std` with `alloc`. Name only the crate `taaj_sdk`; its modules are the stable interface:
  - `taaj_sdk::app` (`App`, `AppEvent`, ...), `widgets`, `toolkit`, `text`: the toolkit, exactly the items of TheTaaJ's `gui/toolkit.lock` at this SDK's toolkit version;
  - `taaj_sdk::types`: the types those take (`Rect`, `Surface`, `Window`, ...) - stable as names, and in the ways the app guide uses them;
  - `taaj_sdk::rt` and the macros `program!`, `println!`, `eprintln!`: the runtime. `taaj_sdk::rt::debug_write(b"[hello] ...\n")` writes a line in TheTaaJ's log, where `run` shows it.
  
  `docs/app-guide.md` (in the SDK too) is the toolkit's guide; where it says `taaj::app::App` or `gui::widgets::Form`, write `taaj_sdk::app::App`, `taaj_sdk::widgets::Form`. `samples/greeter` is the guide's example, on the SDK. The crates under `rust/crates/` are the runtime's implementation: not stable, and may change in any SDK - don't name them.
- **C**: `#include <taaj/ui.h>` (libtaajui: the same widgets, GTK's shape) and the C library's headers. Log with `syslog(LOG_INFO, ...)`: the line is `[NAME] ...` in TheTaaJ's log. `samples/notes` (the app `jotter`: an app is never named as a system package, and TheTaaJ has `notes`) is libtaajui's demo. Static: the program carries libc and libtaajui (about 0.7 MB).

## Packages, keys and trust

- `sign` signs with **your developer key**, a hybrid Ed25519 and ML-DSA-65 key made on first use in `~/.config/taaj-sdk/keys/dev.seed` (readable only by you). Never put it in a project or in git. `taaj-sdk key` says where it is; `--key` takes another.
- **`run` never changes the SDK's image.** It copies `image/disk.img` into `target/taaj/run/`, and on that copy trusts your public key **as a publisher's** (below), named as your app, puts your package there and puts it in use. TheTaaJ then checks the package's signature and its publisher's rules, and the shell checks the program's bytes against it, at every start.
- **An unsigned program, or one from a package no trusted key signed, gets no names**: no window, no files. The SDK has no way round that, and neither has TheTaaJ.

## Trusting your key

TheTaaJ trusts an app developer's key as a **publisher's key** (docs/design/publishers.md): it signs your apps on that machine, and nothing else.

- **What an administrator types.** `taaj-sdk publisher --name acme` prints your public key's file and its **fingerprint** (64 hex digits). Send the `.pub` file to whoever runs the machine, and give them the fingerprint another way (your site, in person). They type `pkg publisher add acme acme.pub`: TheTaaJ shows the file's fingerprint and adds nothing. Once they have compared it with yours: `pkg publisher add acme acme.pub --fingerprint ID` (and `--expires YYYY-MM-DD` if they want it to end), then `pkg add acme-notes-1.0.0.pkg`. `pkg publisher list` shows who is trusted, `pkg publisher remove acme` ends it. It needs an administrator's session or the machine's shell: ordinary users see `/packages` read-only.
- **Your apps' names.** Every app a publisher signs is named after it: `acme`, or `acme-` and more (`acme-notes`). Never a name TheTaaJ has (a command, a program, a system package: `share/reserved` lists them), and never another publisher's. `taaj-sdk run` names you after the app, so any app name works there.
- **What your package may hold**: `bin/NAME` and `apps/NAME.entry`, as `package` stages them, and data under `published/NAME/`. No libraries (`lib/`), nothing else in `/system`, no links, no set-id or writable modes.
- **What it may ask for**: `uses` lines only, each in `share/grants` - never `fullscreen`, `swap`, `opens`, `carries`. Its menu entry's keys are `name`, `program` (its own), `icon`, `category`, `terminal`, and its name may not be one of the system's entries' - checked on the machine (`pkg add`, and /system's packages service), not by `taaj-sdk sign`, which does not know the machine's menu: pick a name of your own, not "Editor" or "Terminal".
- **Where it gets them.** In a user's own session your app gets the names it asked for (that user's files, the network, windows). Started from an administrator's session or the machine's shell - whose `files` is the whole disk - it gets only those that reach no disk nor other users' files: `audio`, `net` - and `windows` from the machine's own shell, through a door of its own on which it may not be the input method. `run`'s shell is the machine's, so an app that reads `files` sees none there: try that part in a user's session.
- **Updates**: the same key, never an older version (`pkg remove` it first). A system package of your app's name always replaces yours.
- **Expiry and removal**: an expired, revoked or removed publisher's apps are no longer shown in `/system` nor given names, from the next start; their packages stay until `pkg remove`.
- **Never** put a developer's key in `/packages/trusted`: a key there signs the system itself.
- **Offline**, for an image: `pkgtool publisher add LIST NAME PUB [--expires DAY]` on a copy of its `packages/publishers` (`tfstool get` and `put`), as `run` does.

## Versions

- `taaj-sdk version` prints `VERSION`: the SDK (`sdk 1.0`), the OS it was made from (`os`, `commit`), the toolkit's version (`toolkit 3.2`), libtaajui's (`taajui 1.3`), the Rust release (`rustc 1.100.0`).
- **The promise**: an app that builds with SDK 1.y builds with every later 1.z unchanged. A new major (2.0) may need changes; its notes say which.
- An app says what it needs with `sdk`, `toolkit` and `taajui` in `taaj-app.toml`; `build` refuses an SDK of another major or an older minor.

## Not in this SDK yet

Rust's `std` (1.1); the shared `libtaajui.so.1`; running AArch64 apps (they build and package; the image is x86_64's); other hosts than Linux x86_64; helpers C code may need beyond libc's own (`long double` on AArch64); a debugger through `run`; a signed SDK.

## Making the SDK (in TheTaaJ's tree)

```sh
make sdk        # build/sdk/taaj-sdk-VERSION-linux-x86_64.tar.xz, and its size
make sdk-test   # unpacked and used where the tree cannot be read (two boots; under the test lock)
```

`sdk/` holds the CLI (`taaj-sdk`), the assembler (`make-sdk.py`), the templates, the samples and the test.
