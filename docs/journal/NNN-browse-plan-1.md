# browse-plan-1: browse's next steps, planned (K235)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-10): a plan only, no code. Stacked on `desktop-13`. TheJat-WSL's mailbox 17, passed on by the coordinator.*

## What changed

`docs/browser.md` gains "Next for browse: names, and the public web's roots". It plans two follow-ups, each waiting on a TheJat-WSL branch:
- **After `hosts-1`:** browse drops its own `/etc/hosts` reading and asks `net.resolve` alone. This will be a branch stacked on `hosts-1`.
- **After `tls-2`:** a root store of Mozilla's CA set (TLS server trust bit), the standard choice behind Firefox and `webpki-roots`. It is shipped on the full disk as `/etc/tls/mozilla-roots.pem`, with its source and date written in it, and can be updated by replacing the file, without a rebuild. A host tool will make it from Mozilla's `certdata.txt` or the CCADB export.

The plan is in browser.md rather than K235's row in `docs/items`: that row isn't on `main` yet, only on other lanes' branches (from 157b35d8), and adding it here would conflict at the merge.

## Bugs

None: no code.

## Limits

- Not built. Each step is its own branch once the TheJat-WSL branch it needs is merged.
- The plan's open points are in browser.md: "distrust after" dates, name constraints, and no revocation yet.

## Testing note

- `python3 tools/lanes-check.py`: passed. No code changed, so there are no tests to run.
