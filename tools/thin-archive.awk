# thin-archive.awk - tools/thin-archive.py's choice of members, for a
# system with awk and LLVM's tools but no Python: TheTaaJ, building its
# own C library (selfbuild-2; tools/selfbuild-libc.py writes the script
# that runs it). Which members of libc.a are kept, one name a line, in
# the archive's order; the archive is then written again from them
# (llvm-ar rcs), as thin-archive.py does.
#
#   awk -v archive=ARCHIVE -v always='NAME...' -f thin-archive.awk NAMES DEFINED UNDEFINED
#
# NAMES is `llvm-ar t ARCHIVE`; DEFINED `llvm-nm --defined-only -g -A
# ARCHIVE` and UNDEFINED `llvm-nm -u -A ARCHIVE` - a line a symbol,
# ARCHIVE:MEMBER: first and the name last, as thin-archive.py reads
# each member's with llvm-nm alone. `always` is thin-archive.py's
# ALWAYS (selfbuild-libc.py takes it from there, so the two cannot
# differ). The rule, as there: every member that is not the support
# library's (compiler_builtins, or named by a hash of 16 hex digits and
# a dash), then, again and again until nothing changes, each support
# member defining a symbol something kept needs and nothing kept has.
# A symbol both the kept members and the support library define stops
# it, as there.
#
# The same choice as thin-archive.py's, member for member: make
# libc-build-host-test runs both on the same archive.

function support(m) {
    # thin-archive.py's ^(compiler_builtins|[0-9a-f]{16}-), without an
    # interval, which not every awk has.
    return m ~ /^compiler_builtins/ || (substr(m, 17, 1) == "-" && substr(m, 1, 16) ~ /^[0-9a-f]+$/)
}

# The member a line of llvm-nm -A is about: ARCHIVE:MEMBER: at its start.
function member_of(line,    rest, at) {
    if (substr(line, 1, length(archive) + 1) != archive ":") {
        print "thin-archive.awk: not a line of " archive ": " line > "/dev/stderr"
        failed = 1
        exit 2
    }
    rest = substr(line, length(archive) + 2)
    at = index(rest, ": ")
    if (at == 0) {
        print "thin-archive.awk: no member in: " line > "/dev/stderr"
        failed = 1
        exit 2
    }
    return substr(rest, 1, at - 1)
}

# Which file a line is of, by its name: counting files as their first
# lines come would miss an empty one (an archive with no undefined
# symbols has an empty UNDEFINED; the host test has such a case).
BEGIN {
    if (ARGC != 4) {
        print "thin-archive.awk: NAMES, DEFINED and UNDEFINED, three files, are needed" > "/dev/stderr"
        failed = 1
        exit 1
    }
}

FILENAME == ARGV[1] && NF {
    if ($0 in seen) {
        print "thin-archive.awk: " archive " has two members of one name: they cannot be told apart" > "/dev/stderr"
        failed = 1
        exit 1
    }
    seen[$0] = 1
    names[++count] = $0
    next
}

# A symbol once per member, as in thin-archive.py's sets.
FILENAME == ARGV[2] && NF {
    m = member_of($0)
    if (!((m, $NF) in defined)) {
        defined[m, $NF] = 1
        defines[m] = defines[m] " " $NF
    }
    next
}

FILENAME == ARGV[3] && NF {
    m = member_of($0)
    if (!((m, $NF) in undefined)) {
        undefined[m, $NF] = 1
        needs[m] = needs[m] " " $NF
    }
    next
}

END {
    if (failed)
        exit 1
    for (i = 1; i <= count; i++)
        if (!support(names[i]))
            keep[names[i]] = 1
    # What the kept define, and whether the support library defines any
    # of it too.
    for (i = 1; i <= count; i++) {
        m = names[i]
        if (!(m in keep))
            continue
        n = split(defines[m], symbols, " ")
        for (j = 1; j <= n; j++)
            have[symbols[j]] = 1
    }
    both = ""
    for (i = 1; i <= count; i++) {
        m = names[i]
        if (m in keep)
            continue
        n = split(defines[m], symbols, " ")
        for (j = 1; j <= n; j++)
            if ((symbols[j] in have) && !(symbols[j] in told)) {
                told[symbols[j]] = 1
                both = both " " symbols[j]
            }
    }
    if (both != "") {
        print "thin-archive.awk: " archive ": also in Rust's support library, to be made local in LIBC_RUST_PRIVATE:" both > "/dev/stderr"
        exit 1
    }
    n = split(always, symbols, " ")
    for (j = 1; j <= n; j++)
        need[symbols[j]] = 1
    for (i = 1; i <= count; i++) {
        m = names[i]
        if (!(m in keep))
            continue
        n = split(needs[m], symbols, " ")
        for (j = 1; j <= n; j++)
            need[symbols[j]] = 1
    }
    # Each pass in the archive's order, a member taken for a symbol
    # needed and not had - had counting those taken earlier in the same
    # pass, as thin-archive.py's loop does.
    changed = 1
    while (changed) {
        changed = 0
        for (i = 1; i <= count; i++) {
            m = names[i]
            if (m in keep)
                continue
            n = split(defines[m], symbols, " ")
            wanted = 0
            for (j = 1; j <= n; j++)
                if ((symbols[j] in need) && !(symbols[j] in have)) {
                    wanted = 1
                    break
                }
            if (!wanted)
                continue
            keep[m] = 1
            k = split(needs[m], more, " ")
            for (j = 1; j <= k; j++)
                need[more[j]] = 1
            for (j = 1; j <= n; j++)
                have[symbols[j]] = 1
            changed = 1
        }
    }
    kept = 0
    for (i = 1; i <= count; i++)
        if (names[i] in keep) {
            print names[i]
            kept++
        }
    print "thin-archive: " archive ": " kept " of " count " members" > "/dev/stderr"
}
