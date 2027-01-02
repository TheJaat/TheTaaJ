# os-audit-1: the full OS audit

*2027-01-01, MaK-WSL. A document only: no code, no tests changed.*

## Why

The user asked: "what else is pending for a full-fledged OS?". The answer needed to be checked, not assumed. So every item of an everyday general-purpose OS (Linux desktop, Windows, macOS; Android and ChromeOS for reference) was set against:
- the code on main;
- the pushed branches;
- the rows in `docs/items`;
- the journals;
- the milestones;
- the mailbox.

## What changed

- **`docs/audit/full-os-audit.md`, new:**
  - a one-page summary: what is strong, the top 10 gaps ranked by how much each blocks everyday use, and what only the user can do;
  - tables for 13 categories: boot and install, kernel, hardware (real against simulated), storage, networking, security, desktop, applications, developer, compatibility, reliability, performance, platforms. Each row has a state (has, partial, branch, designed, missing, later), its evidence and its owner;
  - the branches waiting to be merged;
  - the rows whose status disagrees with the code.

## Not done

- **The rows themselves are not corrected.** 53 rows still call merged branches "unmerged", and about 17 other rows disagree with the code (the audit's section 16). Each row belongs to a lane and its owner, so the fixes are left to them, or to a rows-true branch.
- Test logs were not read, so whether each QEMU test passed in the last full test is not stated.
- The branches were read from this machine's copy of origin. A fetch was not possible, so anything pushed later is not seen.

## Bugs

None found in the code. The audit found stale documentation: the row disagreements above, and `docs/milestones/real-pc-list.md` step 2, which says the touchpad has no driver and the third USB controller is not driven.

## Tests

- `tools/journal-check.py`: passes.
- `tools/marker-check.py`: passes.
- Nothing was built or booted.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | Unchanged: a document |
| Fast | Unchanged |
| Reliable | Unchanged |
| Small kernel | Unchanged |

## Testing note

No tests: a document (`docs/audit/full-os-audit.md`) and this entry. Nothing to run at the full test.
