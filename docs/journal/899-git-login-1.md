# git logs in over HTTP: the address's `user:password@`, or git's credential helpers (git-login-1, K260)

*Journal entry #899 · TheJat-WSL, the night of 2026-12-16 to 17. On `https-roots-1`. Milestone 3. k260-1's (876) "not yet": logging in.*

## Why

`git-remote-http` refused every server that asks to log in, saying "logging in is not supported yet". That covered nearly every private repository and every push to a public host.

## What changed

- **git-remote-http(s)** (`user/src/bin/common/git_remote.rs`). When the server answers 401, the helper asks again, once, with HTTP Basic (RFC 7617). The login comes from:
  - **the address:** `https://user:password@host/...`. The login is taken out of the address before it is read, and percent-decoded, so `se%40cret` is "se@cret". The URL reader keeps refusing `user@host`: in a browser that is a way to dress a link up as another site, and browse still refuses it.
  - **otherwise git's credential helpers:** `git credential fill`, started with git's own environment, so `credential.helper` in git's config and in `-c` holds. After the retry it runs `git credential approve` or `reject`, as git-remote-curl does.
- **Where the login goes.** It goes only to the origin it was given for, which is where the 401 came from, after any redirect such as http:// to https://. Each later POST carries it there.
- **The words.**
  - "the server did not take the login for USER (HTTP 401)".
  - "the server asks to log in (HTTP 401), and git credential fill gave none: ..." with git's own last line, e.g. "could not read Username for 'https://...': terminal prompts disabled".
  - No password is ever printed. The test checks the log for it.
- **No prompt on the terminal.** `git credential` runs with `GIT_TERMINAL_PROMPT=0`, because its input is the helper's channel, not a keyboard. The first run without that hung: git opened /dev/tty to read and write, which libc gives as standard error, and waited there for a username that never came. Logging in is therefore the address or a helper for now. A prompt would have to come from git's own process, the way git-remote-curl's does.
- **`http` client.** A redirect to another origin (another host, another port, or HTTPS down to HTTP) no longer carries the request's `Authorization` header, as curl does. Before, a redirect would have handed a login to whatever host the Location named. New test: `a_login_goes_with_a_redirect_only_within_its_origin`. Removing the check makes it fail.
- **`taaj::start`.**
  - `start_with_environment` gives the program `NAME=value` words (abi::init::ENVIRONMENT), which C programs read as their environ.
  - `Given::services` hands down this program's registry, as libc's posix_spawn does. `start` had never passed one, so a program it started had no services at all; the first run's `git credential` failed on "could not open '/dev/null'".
  - Both are opt-in, so existing callers (debug, debugserver, logcheck, jobcheck, ipcbench) are unchanged.

## Not done

- **A prompt for the username and password** on the terminal (see above).
- **libc's /dev/tty when the input is not a keyboard.** Opened read-write it is standard error, and a read from it waits for ever where Linux would give ENXIO at open. That is worth fixing in libc (J65). This branch only keeps git away from it.
- **Logins other than Basic** (Bearer, Negotiate), and **a proxy**.

## Testing note

- **`githttp64-test`.** The HTTPS server keeps `/private/` for the login me / se@cret, answering 401 with `WWW-Authenticate: Basic`. The machine:
  - clones `https://me:se%40cret@taaj.test:PORT/private/origin.git`. The server saw a 401 without a login, then the fetch with it;
  - clones with `git -c credential.helper="store --file=/g/creds"`, where git-credential-store runs through /bin/sh, now on the test disk;
  - with a wrong password: "did not take the login for me", and the server logged "401 wrong login";
  - with no login and no helper: "asks to log in ... terminal prompts disabled".

  The earlier HTTP and HTTPS clone, pushes and fetch still pass. Passed.
- `cargo test` in http: 28 tests pass, including the new one.
- browse never sets Authorization, so the http change does not reach it. browse64-test was not rerun for this branch.
