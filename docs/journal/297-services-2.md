# Every service watched, and a request that kills one refused

*Journal entry #297 · K145 and K148 (E3's watchdog part, E2), in one branch (`services-2`), stacked on `services-1`. Written on TheJat-WSL/ci. The `services` lane's wave 1, finished.*

## Why

- **K145.** init's watchdog asked only some of the services that answer requests whether they were there: fs, the disk and network drivers, net, and the display and input drivers. The registry, `/tmp`, `/dev` and `/proc` could hang, and nothing would notice. Now that services are described in files (K143), a watch is a line in one.
- **K148 (E2).** init restarts a service that ends, and keeps its request channel. If a request is what crashed it, a client that sends the same request again takes the new process down the same way, and the next one, until init gives up on the service for everyone.

## What it is

### K145: the watches

| Service | Asked | On |
|---|---|---|
| registry | the registry's LIST | init's own names channel, which has nothing on it |
| tmp | the file protocol's ACCESS | `tmp.look.out` |
| dev | ACCESS | `dev.out` |
| proc | ACCESS | `proc.out` |

- **The registry's ping is new** (`names-list`). A lookup of a name nobody has would be answered just as fast, but the registry logs every refused lookup, and the watchdog asks every second. LIST is answered without a word, and on a namespace with no names it is one byte.
- **The channel is init's own** ("init" in the registry's namespaces), made for the watchdog and given to nobody.
- **Not watched, still:** the shell, the terminal, the window manager, logd and power. They answer no requests, so there is nothing to ask. init itself is K147, in `services-4`.

### K148: the record of requests that killed a service

- **The record.** Each service that serves files has one (`grant crashes read write` in its file): a page of memory init makes for it once and keeps. Every process started as that service is given the same page.
- **Kept by the service loop (serve.rs)** for fs, tmp, dev and proc:
  - before a request is served, its hash is written to the page;
  - once it has been served, the hash is cleared.
- **Counting deaths.** A process that starts and finds a hash still there knows its predecessor died serving that request, and counts one more death for it. It says so in the log:

  ```
  [fs] the last one died serving a request (2c1f0e4b5a7d9e31): 2 times now: refused from now on
  [fs] a request it died serving 2 times: refused
  ```
- **Refusing.** A request that has died with the service twice is refused, unserved, with the file protocol's new **Status::Poisoned** (17; libc's EIO). One client gets an error, and the service stays up for everyone else.
- **What a request is.** Its hash is FNV-1a over the request's bytes, so the same bytes again are the same request. The record keeps 31 requests; a new one takes the place of the one with the fewest deaths.
- **The logic** is `servicefile::crashes`, over a slice of words, host-tested. The services get it from `taaj::crash_record()`, which finds the one page among their startup handles and maps it.
- **To test it:** CRASH (23), a request that makes the service die serving it, unanswered. It is checked like STALL, only on channels that may change files. The `poisoned` program sends it three times on "files":

  ```
  poisoned: 1: the file service died serving it
  poisoned: 2: the file service died serving it
  poisoned: 3: refused - the file service died serving this request twice before: it is refused
  poisoned: the file service is there
  ```

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The registry's ping | LIST, on a names channel of init's own | Lookup of a name nobody has: logged, every second. A request kind of its own: the registry would need a change for nothing more |
| Where the record lives | A page init makes per service and keeps across its restarts | In init: init cannot see which request a service was serving, since the service has already taken it from the queue. In the kernel, a message not taken until answered: a change to every channel for one use |
| How a service finds its page | The one page of memory among its startup handles | A fixed place among them: fs has a names channel and tmp (the same program) does not, so the place differs |
| How a request is known again | A hash of its bytes (FNV-1a, 64 bits) | The client: the same request from another client is just as fatal. A cryptographic hash: no attacker gains by a collision except one refused request |
| Refused after | Two deaths (the item's "after the second time") | One: a crash for another reason while the request was in hand would refuse a good request |
| Which services | Those on serve.rs (fs, tmp, dev, proc) | All: each other service has a loop of its own. The record is a crate any of them can take up |
| Hung, not crashed | Counted too: a request the watchdog had to end the service over is a death | Not counted: a request that hangs a service is as poisonous as one that crashes it |

## Bugs met

- **/tmp gone** (above, in How I checked it).
- **The test trees' `libc/Cargo.lock` had changed and was never committed.** services-1 made the user library depend on `servicefile`, and libc uses that library. The tests' checkout of the next branch then stopped on the changed file. The lock is committed on services-1 now, and merged here.

## How I checked it

- **Host:** servicefile, 7 tests:
  - every ping word;
  - a request served is not counted;
  - one that died twice is counted at each start and then refused;
  - the others still served;
  - more requests than the record keeps;
  - the poisonous one kept.
- **fileserver:** 67 tests, unchanged.
- **Coverage:** servicefile 100%.
- **unsafe-check:** passed.
- **Boot tests, all passed:**
  - boot64 and aarch64: `poisoned` killed fs twice, was refused the third time, and fs was still there; `service list` shows the new watches;
  - power64, handles64, log64, stick64, ab64, install64, watch64.
- **Found by them:** /tmp's fs took its new third handle, the crash page, for the registry. It asked a page of memory for the disk, ended, and was restarted until init gave up on it. So /tmp was gone (handles64's tmp.c), and power64's shutdown waited on it. fs now takes the handle for the registry only if it is not a page of memory. And `poisoned`, as an ordinary program, was given no names by the shell: boot64 runs it `with files`.

## Not done

- **The record in the services with loops of their own:** the registry, net, the drivers.
- **A watchdog for the shell, the terminal and the window manager.** They answer no requests; a watch would need something for them to answer.
- **A request refused for good.** The record is in memory, so a reboot forgets it. That is right for a bug a fix may have removed.

## What I learned

Which request killed a service is only known to the service, and only until it dies. The record had to be written by the process before the request, and read by the next one, in memory that belongs to neither. Making the page init's, kept the same way as the service's request channels, made that one line in each service file.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `poisoned` | died twice, refused the third time, `the file service is there` |
| `service list` | `registry running, watched`, `tmp running (the fs program), watched`, `dev running, watched`, `proc running, watched` |

Automated: `make boot64-test`, `make aarch64-test`, `cargo test` in `servicefile/`, `make test64`.
