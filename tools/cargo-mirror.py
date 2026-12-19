#!/usr/bin/env python3
"""cargo-mirror.py - a local crate mirror for cargo (K261, cargo-mirror-1):
a directory cargo reads as a `local-registry` source, made from crates'
sources on the host, so that on TheTaaJ (no network) an ordinary
`[dependencies] foo = "1"` resolves and builds as it would from crates.io.

    cargo-mirror.py OUT [--yank NAME@VERSION]... CRATE_DIR...

Each CRATE_DIR is a crate's source (its Cargo.toml at the top): one of
the release's vendored crates (host-tools/rustc-1.100.0/vendor/NAME-VER),
or one's own. Several versions of a crate may be given. OUT gets, as
cargo's local registries are laid out (src/sources/registry/local.rs):

    OUT/NAME-VERSION.crate   the crate: a gzipped tar of its files under
                             NAME-VERSION/, made the same each time (sorted,
                             no times or owners), without target/, .git
                             or the vendor's .cargo-checksum.json
    OUT/index/PATH           one JSON line per version, as crates.io's
                             index: the crate's name, version, dependencies
                             (with their kind, target, features, optional,
                             default-features, and package when renamed),
                             features, links, rust-version, the .crate's
                             sha256 (cargo checks it), and yanked. PATH as
                             cargo's make_dep_path: 1/a, 2/ab, 3/a/abc,
                             ab/cd/abcd..., names in lower case

A crate given again replaces its own line; other versions stay. --yank
marks a version yanked: cargo picks it for no new lock file.

A project then takes its crates from the mirror with, in CARGO_HOME's
config.toml (on TheTaaJ /.cargo/config.toml) or the project's
.cargo/config.toml:

    [source.crates-io]
    replace-with = "mirror"
    [source.mirror]
    local-registry = "/lib/crates"
"""
import gzip
import hashlib
import io
import json
import os
import sys
import tarfile
import tomllib

SKIP_DIRS = {"target", ".git"}
SKIP_FILES = {".cargo-checksum.json", ".cargo-ok"}
DEP_TABLES = (("dependencies", "normal"), ("dev-dependencies", "dev"), ("build-dependencies", "build"))


def fail(why):
    print(f"cargo-mirror: {why}", file=sys.stderr)
    sys.exit(1)


def index_path(name):
    """cargo-util's make_dep_path, for a name in lower case."""
    name = name.lower()
    if len(name) == 1:
        return f"1/{name}"
    if len(name) == 2:
        return f"2/{name}"
    if len(name) == 3:
        return f"3/{name[0]}/{name}"
    return f"{name[0:2]}/{name[2:4]}/{name}"


def dep_entry(name, spec, kind, target, crate):
    """One dependency as the index has it."""
    if isinstance(spec, str):
        spec = {"version": spec}
    if "version" not in spec:
        fail(f"{crate}: dependency {name} has no version (a path or git one cannot be in a registry)")
    entry = {
        "name": name,
        "req": spec["version"],
        "features": list(spec.get("features", [])),
        "optional": bool(spec.get("optional", False)),
        "default_features": bool(spec.get("default-features", spec.get("default_features", True))),
        "target": target,
        "kind": kind,
    }
    if "package" in spec:
        entry["package"] = spec["package"]
    return entry


def deps_of(manifest, crate):
    deps = []
    for table, kind in DEP_TABLES:
        for name, spec in manifest.get(table, {}).items():
            deps.append(dep_entry(name, spec, kind, None, crate))
    for target, tables in manifest.get("target", {}).items():
        for table, kind in DEP_TABLES:
            for name, spec in tables.get(table, {}).items():
                deps.append(dep_entry(name, spec, kind, target, crate))
    return sorted(deps, key=lambda d: (d["name"], d["kind"], d["target"] or ""))


def crate_bytes(src, top):
    """The .crate: a tar of src's files under top/, gzipped, the same bytes each time."""
    files = []
    for here, dirs, names in os.walk(src):
        dirs[:] = sorted(d for d in dirs if d not in SKIP_DIRS)
        for n in sorted(names):
            if n not in SKIP_FILES:
                files.append(os.path.relpath(os.path.join(here, n), src))
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.GNU_FORMAT) as tar:
        for rel in sorted(files):
            path = os.path.join(src, rel)
            if os.path.islink(path) or not os.path.isfile(path):
                fail(f"{path}: not a plain file")
            info = tarfile.TarInfo(f"{top}/{rel}")
            info.size = os.path.getsize(path)
            info.mode = 0o755 if os.access(path, os.X_OK) else 0o644
            info.mtime = 0
            with open(path, "rb") as f:
                tar.addfile(info, f)
    out = io.BytesIO()
    with gzip.GzipFile(fileobj=out, mode="wb", mtime=0, filename="") as z:
        z.write(raw.getvalue())
    return out.getvalue()


def add(out, src, yanked):
    try:
        with open(os.path.join(src, "Cargo.toml"), "rb") as f:
            manifest = tomllib.load(f)
    except (OSError, tomllib.TOMLDecodeError) as e:
        fail(f"{src}: {e}")
    package = manifest.get("package", {})
    name, version = package.get("name"), package.get("version")
    if not isinstance(name, str) or not isinstance(version, str):
        fail(f"{src}: no package name and version (a workspace's version is not read)")
    crate = f"{name}-{version}"
    data = crate_bytes(src, crate)
    with open(os.path.join(out, f"{crate}.crate"), "wb") as f:
        f.write(data)
    features = manifest.get("features", {})
    entry = {
        "name": name,
        "vers": version,
        "deps": deps_of(manifest, crate),
        "cksum": hashlib.sha256(data).hexdigest(),
        "features": {},
        "yanked": f"{name}@{version}" in yanked,
    }
    # `dep:x` and `x?/y` need the index's second form (features2, v 2).
    if any("dep:" in v or "?/" in v for values in features.values() for v in values):
        entry["features2"] = features
        entry["v"] = 2
    else:
        entry["features"] = features
    if "links" in package:
        entry["links"] = package["links"]
    if isinstance(package.get("rust-version"), str):
        entry["rust_version"] = package["rust-version"]
    path = os.path.join(out, "index", index_path(name))
    os.makedirs(os.path.dirname(path), exist_ok=True)
    lines = []
    if os.path.exists(path):
        with open(path) as f:
            lines = [l for l in f.read().splitlines() if l and json.loads(l)["vers"] != version]
    lines.append(json.dumps(entry, separators=(",", ":")))
    with open(path, "w") as f:
        f.write("\n".join(lines) + "\n")
    return crate


def main(argv):
    if len(argv) < 2:
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    out, rest = argv[0], argv[1:]
    yanked, srcs = set(), []
    while rest:
        if rest[0] == "--yank" and len(rest) > 1:
            yanked.add(rest[1])
            rest = rest[2:]
        else:
            srcs.append(rest.pop(0))
    os.makedirs(os.path.join(out, "index"), exist_ok=True)
    made = [add(out, src, yanked) for src in srcs]
    for y in yanked:
        n, _, v = y.partition("@")
        if f"{n}-{v}" not in made:
            fail(f"--yank {y}: no such crate given")
    print(f"cargo-mirror: {len(made)} crates in {out}: {' '.join(made)}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
