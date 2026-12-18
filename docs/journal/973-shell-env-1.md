# The shell gives programs their environment (shell-env-1)

*Journal entry #973 · MaK-WSL/desktop, 2026-12-18 (picked after the night list: TheJat-WSL's netsurf-1, mail 274, needed `sh -c 'NAME=value netsurf ...'` because the shell's programs got no environment). On `full-1218` (939df9ff0, TheKernel c7a82d2).*

## Why

The keyboard's shell refused any line that would give a program an environment: `export X=1; prog` and `X=1 prog` said "X: the programs started here are given no environment yet". It refused rather than run the program without, which would quietly do something else than asked. Everything below it was already there:
- `sh` works out each command's environment (`sh::Command::environment`: the exported variables and the command's own `NAME=value`);
- `abi::init::ENVIRONMENT` and `abi::init::pack` carry it in a start request;
- init passes it on (`init.rs`), and libc's start makes it `environ` (`libc/src/lib.rs`);
- `taaj::start::start_with_environment` already sends it for programs that start programs.

Only the shell's own start did not.

## What changed (`user/src/bin/shell.rs`)

- **`Command::environment`**: `commands` keeps each command's environment instead of refusing the line.
- **`start_with_environment`**: `start`, with the environment packed after the arguments (`abi::init::pack`) and `abi::init::ENVIRONMENT` in the request's kind. `start` itself is unchanged for its callers (a terminal, a pane's shell, `login.rs`), and gives none.
- **`run_words` and `run_program` take the environment** for the program they start. The shell's own commands ignore it, but `time` passes it on to the command it times. The language's own-command hook gives none.
- **Pipelines**: each program gets its own command's environment.
- **Copies of the language** (a subshell, a builtin first in a pipeline) get the environment as their variables. Until now they got none, as the shell had none to give.
- **Too long:** the arguments and the environment together are said to be too long, both when packed and when the whole request does not fit. Before, a request that did not encode said "cannot reach init".
- The comments that said programs get no environment, and docs/terminal.md, are updated. **TERM stays the shell's own variable, not exported.** Exported, it would reach every program, and some change what they print for a terminal they know (colours); that is a step of its own, after the tests that read programs' output are looked at.

## Bugs

Found in review, before any test:

1. **A too-long request would have been reported as init being out of reach.** `request.encode` returning None fell into the same arm as a failed send. With an environment the request can now grow past a message (the arguments' own limit is 2 × LINE_MAX, the packed environment up to MESSAGE_MAX). *Fix:* the encode is checked first, and said as "the arguments and the environment are too long".

## Tests

`tools64-test` (TheKernel, `tools-test.sh`) types three new lines on the PC and on AArch64. Their output is compared with the host's for the same lines:
- `GREETING=hello awk 'BEGIN { print ENVIRON["GREETING"] }'` → `hello`;
- `export TAAJ_EXPORTED=kept; awk 'BEGIN { print ENVIRON["TAAJ_EXPORTED"] }'` → `kept`;
- `LEFT=one awk ... | RIGHT=two awk ...` → `one | two |`: each program has its own variable and not the other's (the `|` marks where an empty value is).

## What is still missing

- **TERM exported**, and $HOME, $PATH or $USER set for programs: each changes what programs do, so each is a decision of its own.
- netsurf-1's test can drop its `sh -c` once both are in main (TheJat-WSL's).

## Testing note

- `make tools64-test`: the three lines above, on both CPUs.
- By hand: `export X=1; awk 'BEGIN { print ENVIRON["X"] }'` prints 1; `X=2 awk ...` prints 2 and leaves no X behind; `unset X` then gives an empty line.

Boots (KVM, 2026-12-18): tools64-test 405 s (`hello`, `kept`, `one | two |` on both the PC and AArch64), boot64-test 628 s, jobs64-test 31 s, gui64-test 185 s - all pass.
