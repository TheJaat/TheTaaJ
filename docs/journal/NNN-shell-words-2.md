# The shell's words, second part: a case in $( ), and arithmetic expanded first

*Journal entry #NNN · J107's second part (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by night, with quick checks only. The item: "The shell's words as POSIX has them, which libc-test's `functional/wordexp` checks". Entry 221 did the first part and left two things.*

## What was wrong

- **A `case` in a command substitution.** `$(case $A in a) echo x;; *) echo y;; esac)` ended at the first `)`, the pattern's, in both places that look for the end:
  - the shell's own reader (`parenthesised`), so `sh -c`, `system` and make's recipes ran `case $A in a` and failed;
  - wordexp's check (`wordexp_check`), so it refused the words as a bad character.
  Both counted parentheses. POSIX ends a command substitution where the shell's grammar does (2.6.3), and a `case` pattern's `)` is not a parenthesis of that kind.
- **Arithmetic that holds expansions.** `$((1+$((2))))`, `$(( ${X-1} + 1 ))` and `$(( $(cmd) * 2 ))` were refused: the evaluator looked names up itself and knew no `$(`. POSIX expands the expression first, as if in double quotes, then evaluates it (2.6.4). libc-test's deepest case is this: 300 parentheses around `1+$(((${X-1}+1)))`, which must give 3.
- **`$((` that is not arithmetic.** `$((echo a);(echo b))` is a command substitution whose script starts with a subshell. The check took it for arithmetic and let it through when command substitution was not allowed (WRDE_NOCMD).

## What it is now

- **`command_end`**, used by both: the end of `$( … )` is the first `)` after which the script so far parses, so a `case` with no `esac` is not finished. If no candidate parses (the script has a mistake), it is the first `)` counting would choose, and the mistake is reported as before.
- **`arithmetic_end`**, for the check: `$((` is arithmetic only if `))` closes it. If one `)` does, it is a command substitution, refused with WRDE_NOCMD. Inside real arithmetic, `<`, `>`, `&` and `|` are operators, not bad characters, but a command substitution inside it is still one.
- **Arithmetic expanded first:** the expression is read as a here-document's text is (as if in double quotes, a `"` being itself, which is POSIX's rule for it), expanded, then evaluated.
- **The evaluator climbs precedence** instead of recursing once per level. Each parenthesis cost about a dozen calls, two now. With the 5,000-deep expression a test tried, the old shape overflowed the 2 MiB stack of a test's thread before reaching any limit. **Nesting is limited to 1000 parentheses**: past that, an error, `parentheses nested deeper than 1000`, not a crash. libc-test's deepest is 300.

## Checked

- **`rustc --test libc/src/sh.rs`** (in `make libc-test`): 38 tests, one new, `a_case_in_a_command_substitution_and_deep_arithmetic`:
  - two `case`s in `$( )`, with plain and `(`-started patterns: each whole `case … esac` is the script run;
  - the check: the `case` accepted, and refused only with WRDE_NOCMD; `$((case … esac))` and `$((echo a);(echo b))` refused with WRDE_NOCMD; arithmetic's operators accepted; a command substitution inside arithmetic refused with WRDE_NOCMD;
  - `$((1+$((2*3))))`, `$(( ${X-1} + 1 ))`, `$(( $(four) * 2 ))`: 7, 2, 8;
  - libc-test's 300-deep expression: accepted by the check, and 3;
  - 5000 deep: the error, not a stack overflow.
  The existing arithmetic test (precedence, associativity, errors) passes unchanged: precedence climbing gives the same answers.
- On TheTaaJ:
  - **`make conformance64-test`:** every result as before (70.6%). `functional/wordexp` still fails, with **50 complaints where it had 82**; none is about a `case` in `$( )` or deep arithmetic. The 50 are a new item, J?-wordexp-rest: `printf`, which this shell doesn't build in; POSIX 2024's `$'...'` quoting; the error code libc-test wants where this check gives another (WRDE_SYNTAX for `(` alone, for `${X?x}`); arithmetic's odd forms (`X(+)1`, a `)` inside a default inside `$((...))`).
  - **`boot64-test`** (`sh -c`, `system`, clib's wordexp) and **`make64-test`** (every recipe run by this shell): pass.
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `make libc-test` | `test result: ok. 38 passed` for sh.rs |
| In TheTaaJ's shell: `sh -c 'A=a; echo $(case $A in a) echo x;; *) echo y;; esac) $((1+$((2))))'` | `x 3` |

Automated: `make libc-test` (in `make kernel64-test`); `conformance64-test` (functional/wordexp) and `make64-test` (part of `make test64`).
