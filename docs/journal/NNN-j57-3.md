# Exec that keeps the pid, step 3: PROCESS_PREPARE (j57-3)

*Journal entry #NNN · MaK-WSL/sched (Track B), 2026-12-11. On `j57-2`. Boot tests: for the night.*

## Why

J57's third step: an exec's next self, built ahead of time with everything it needs. PROCESS_EXEC (j57-4) then has nothing left that can fail past its point of no return (Track A's change 6).

## What it is

### Call 85, `PROCESS_PREPARE(launcher, image, request)`

- **A ticket, with no arguments** (all three 0): `Object::ExecTicket`, the caller's own record, with TRANSFER and DUPLICATE. Only this call makes one, and only for the caller itself. It keeps the whole record alive while it is held. The caller sends it to init with its exec request (j57-5), so that init can name the process to prepare for.
  - This answers a question the design left open: init otherwise has no way to know which process asked.
  - The ticket cannot be used to wait for, kill or debug the process, so passing it on gives nothing away.
- **Init's half:**
  - Arguments as PROCESS_SPAWN_IMAGE (PROCESS_SPAWN's built-in programs for an image of 0). The request is one word longer (`abi::EXEC_REQUEST_WORDS`): the ticket. **Only a ticket is taken**; a process handle is WrongType (`exec::ticket`).
  - It returns a handle to the Prepared, TRANSFER only, for init to send back.
  - Refused (InvalidArgument) unless the requester is running: not prepared, replaced, ending or ended.

### The prepared record (`process::prepare`, `load_*_as`)

- **The requester's pid and account** (change 5). The pid and the account never change.
  - The new program's pages are counted on that one account with the old program's until the exec, so peak memory is counted as old plus new.
  - It takes no count in anyone's "processes started": it is no new process.
- **The memory limit after the exec** (condition 3, "the one rule"): the smaller of the program file maker's limit and the requester's limit at the time, which already holds any limit put on it from outside. It is kept in the Prepared and put on the account at the exec, since a limit only goes down.
- **Everything allocated now** (change 6):
  - the record, its page tables and pages;
  - its handle table, with the startup handles moved in;
  - its place in the process list;
  - **its main thread**, made in the new record (it never moves: Track A's sched-16) and parked at a gate.
- **The Prepared state** (`exec::PREPARED`, change 4): a prepared record cannot be exec'd or ended. `process::all()` skips it, so its pid never shows twice. `Life::run` makes it Running at the swap.
- **Tied to the requester's record itself** (`Prepared::is_for`: a weak reference compared by pointer), not to its pid.
- **Given up:** a Prepared dropped without an exec (its handle closed, or its process gone) abandons the gate.
  - The parked thread leaves its record's list and exits; that is not the end of a process.
  - The record goes, and its pages are given back to the shared account.
- **At the gate, opened:** the thread first takes a kill the exec carried over (`stop_if_killed`, Track A's review), then enters the program.

### Pages given back (`own_pages`)

- Each record now counts the pages of its own that it charged (file, stack, touched reserved memory, copy-on-write copies): `charge_own` and `uncharge_own` at the 11 sites in process.rs.
- It gives them back when its tables are freed, and so does a failed load.
- Before this, a process's pages were never given back, because its account died with it. Two records now share one account across an exec, and the old record's, or an abandoned prepare's, must not stay counted.
- For an ordinary process this changes nothing anyone reads.

## Bugs

**A ticket could be forged** (Track A's review of this branch):
- Cause: init's half took any `Object::Process` as the ticket. A parent could pass its child's handle, or a duplicate of it with TRANSFER, and make init prepare again and again in the child's name. Each time it charged the child's account (peak is old plus new), held that memory, and logged "an exec prepared" as the child. The parent could not exec the result, but it was a denial of service.
- Fix: a separate object, `ExecTicket`, made only by no-argument PREPARE for the caller itself. Init's half takes nothing else (`kernel64::exec::ticket`), and nothing turns a process handle into a ticket.
- Proof: the host test `only_a_ticket_names_the_process_to_prepare_for` (a process handle is refused as WrongType).

Otherwise none found in this step. j57-2's three races (Track A's review) were fixed on j57-2 before this step, which is stacked on them.

## How I checked it

- `cargo test --lib` in `kernel/kernel64` (host): 342 pass. `exec_exit_and_kill_take_turns_by_one_word` now covers Prepared: nothing begins on it until `run`. `only_a_ticket_names_the_process_to_prepare_for` is the forged-ticket refusal.
- `cargo test` in `kernel/abi`: 62 pass.
- The kernel checks for x86_64 and AArch64 with no warnings, with empty program stand-ins, removed afterwards.
- **Not boot-tested yet:** no program calls 85 until libc and init do (j57-5), whose boot test runs prepare, exec, give-up, and a kill while execing.
- Boot tests: for the night. Every spawn goes through the changed `spawn_from` and `load_from`, and every process end through the page give-back: boot64, spawn64, services64, the memory-limit tests.

## Not done

- **j57-4:** PROCESS_EXEC, and Track A's item 5:
  - free the old tables and ASID only after the caller's last switch away;
  - hand over the CPU time; keep the mask; reset the handler and signal stack; detach the debugger;
  - the stub drops shlib-8's images;
  - carry the kill flag and code, and move the notify list under its lock before setting the forward;
  - `started_by` moved to the new record; the new record's priority, affinity and ceiling taken from the old.
- **j57-5:** init (Run with EXEC) and libc.

## For the coordinator

- Merge after `j57-2`. TheKernel: `j57-3`.
- **With Track A's `sched-18` (scheduler groups):** whichever of j57-3 and sched-18 merges second adds, in `process::prepare` before the main thread is made, `loaded.set_sched_group(requester.sched_group().sibling())`, so that the exec's new record is in the requester's group family. (Written here on `j57-5`, the top of the stack, which merges with it.)
- `spawn_from` and `load_from` are on every program start, so this needs the full night test.

## Testing note

- `cargo test --lib` in `kernel/kernel64` (host): 342 pass, the forged-ticket refusal among them. `cargo test` in `kernel/abi`: 62 pass.
- The kernel checks for x86_64 and AArch64 with no warnings.
- Boot tests: for the night (every spawn and every process end pass through changed code). Call 85 itself is boot-tested from j57-5.
