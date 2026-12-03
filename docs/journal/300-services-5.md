# Open files and watches outlive the file service

*Journal entry #300 · K146 for the file service, in one branch (`services-5`), stacked on `services-4`. Written on TheJat-WSL/ci. The user chose the scope (2026-12-02): the file service now; net's sockets with K59 in `net-8`; the display's windows a new item, K204.*

## Why

When a service ended, init started it again with the same request channels (since entry 6), so new requests found the new process. But a client's open file is a channel of its own, and its receiving end was in the service: it ended with it.

The file was still on the disk, yet the client's handle to it was dead. So was every watch, and every directory a program had open. A crash in the file service cost every program its open files.

## What it is

### A hold

- **What it is.** A service may have a *hold* (`grant hold send receive` in its file, right after its crash record): a channel to init on which it leaves copies of its clients' channels, each under a name with a few bytes saying what it is.
- **The protocol** is keeper's (abi::keeper: KEEP, TAKE, and now LIST and FORGET).
- **Where it really lives.** init keeps each entry with keeper, as `held.SERVICE.NAME`. A held channel outlives the service, and init too.
- **The library side:** `taaj::hold::Hold` (`find`, `keep`, `take`, `list`, `forget`).

### The file service (serve.rs: fs, tmp, dev, proc)

- **Each open file or directory** is kept as `node.ID`. `Nodes::describe` gives its kind, access, whether it was removed, and its path. It is kept again after a rename or a remove, which may move it, and forgotten when the client closes it.
- **Each watch** is kept as `watch.KEY`: its path, and whether it is a directory's. It is forgotten when the watch ends.
- **A service started again** lists what is kept and takes each back:
  - a node is restored (`Nodes::restore`) if what it named is still there, bound to the service's port, and served;
  - a watch goes on hearing.

  ```
  [fs] taken back from the last one: 1 open files and directories, 1 watches; 0 gone
  ```
- **Streams are not kept.** They are bytes in flight. A client that finds one closed is told: "the file service stopped before answering - if it was started again, open the file again".

### survive

`with files survive`:

1. writes a file, opens it, and watches its directory;
2. has the file service die (K148's CRASH, under a name of its own, so that K148's record does not count it with `poisoned`'s);
3. reads through the same open file, and hears of a new file on the same watch.

```
survive: the file service died, and was started again
survive: the open file was read through the same handle: kept
survive: the watch heard of survive/new
```

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the clients' channels wait | With init, kept with keeper | In a memory object, as the item first said: a channel cannot be written into memory, only held |
| What is kept of a node | Its path, kind and access, said again after renames | Its number, or the store's own handles: the new process has none of the old one's |
| A node whose file is gone | Not restored: its channel closes, and the client is told | Restored onto nothing: every request would fail more strangely |
| Streams | Not kept: the client is told to open again | Kept: the bytes on their way would be lost or doubled |
| Where the hold is found | Right after the crash record among the startup handles | A fixed place: fs has a names channel, and tmp (the same program) does not |
| Who keeps it | keeper, through init | init alone: an init started again (K147) would lose every held channel |

## Bugs met

- **survive's read was never answered.** The new service took the nodes back before it had made its port, so binding them to the port did nothing. They are taken back once the port exists.
- **boot64 counted one channel more at the end.** It was survive's watch: the program ended before the service had sent the watch anything, so the service never found it closed. survive now lets go of the watch and the file before removing its files; their events find the watch closed. A program that ends with a watch open, and nothing to tell it, still leaves its channel until the next event, as before this branch.

## How I checked it

- **Host:** fileserver, 68 tests. The new one: an open file and a directory described, restored in a new node table (read as before, still read-only), and not restored once the file is gone, nor from nonsense.
- **Boot tests, all passed:**
  - boot64 and aarch64 (`survive`);
  - handles64, watch64, fsbench64, power64.
- **unsafe-check:** passed.

## Not done

- **net's sockets** (K59, `net-8`) and **the display's windows** (K204, the desktop lane's).
- **Streams across a restart.**
- **The registry's lookups:** it is started again with everything told anew, as before.

## What I learned

Keeping a client's channel turned out simpler than keeping state in memory. The channel is the session: hold one end, and the client goes on talking into it while the service is away. The other two of the three services the item named only need what each session meant, on top of that.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `with files survive` | `the open file was read through the same handle: kept` and `the watch heard of survive/new` |

Automated: `make boot64-test`, `cargo test` in `fileserver/`, `make test64`.
