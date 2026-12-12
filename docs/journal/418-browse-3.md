# browse-3: pages from the web, and forms, for TheTaaJ's own reader (K235)

K235's next step for `browse` (browse-2 read pages, their sheets and pictures from the disk only): fetching over HTTP and HTTPS through the network service that is already there, within a size and a time, redirects followed, a fetched page's links, sheets and pictures fetched the same way; and simple forms, sent by GET.

## What changed

- **`html::url` (new):** web addresses.
  - **Read:** `Url::parse` reads `http://` and `https://` addresses: a host by name or IPv4 address, a port, the path and query.
  - **Refused:** user names (`user@host`, a way to make a link look like another site's), other schemes, IPv6 literals for now, spaces and control characters.
  - **Joined:** `Url::join` joins a link with its page as RFC 3986 (5.2) says. The RFC's own examples (5.4.1, 5.4.2) are the host test.
  - **Forms:** `form_query` writes a form's answers as `application/x-www-form-urlencoded`.
- **`net::http::client` (new):** the client's half of HTTP/1.1, beside the server's.
  - **The request:** `request` writes the GET.
  - **The answer:** `Reader` reads the answer as its bytes come:
    - the three framings: chunked, a length, and until closed;
    - an interim `100 Continue` passed over;
    - 204 and 304 with no body.
  - **Bounds:** a head longer than 16 KiB, or a body longer than the caller's limit, is refused as it arrives.
  - **Refused:** two different `Content-Length`s, a way to smuggle a second answer.
  - **Tested on recorded answers:**
    - Python's `http.server` (200, 301, 404);
    - the boot test's own server's chunked page;
    - answers written by hand where no server here sends them.
  - Each answer is fed whole and a byte at a time.
- **`html::layout`: forms.**
  - **`<form>`:** gives a `Form` (its action, GET or POST).
  - **`<input>`:** gives a `Field`: text, search, email, url, tel and number as `Text`, then `Password`, `Hidden` and `Submit`. Each is laid out as a box on the line, as a picture is.
  - **`Layout::order`:** the links and the shown fields in the page's order, for Tab.
- **`browse`:**
  - **Opening an address:** `browse http://HOST[:PORT]/PATH` (or `https://`), or any link to one, is fetched by `common/fetch.rs` over the network service's TCP.
    - **Limits:** at most `PAGE_MAX` bytes a page and `PICTURE_MAX` a picture; ten seconds an exchange; up to five redirects.
    - **HTTPS:** the `tls` crate's TLS 1.3, trusting the DER certificates in `/etc/tls`.
    - **Names:** `/etc/hosts` first, then the name server.
  - **What a fetched page brings with it:** its sheets and pictures are joined with its address and fetched the same way. A page that answers 4xx or 5xx is still shown, with its own words, as browsers show it.
  - **Tab** goes through links and fields.
    - **A text field:** when chosen, it takes the letters typed; Backspace takes one off.
    - **Sending:** Enter in a field or on a button, or a click on a button, sends the form by GET.
    - **POST:** not sent yet; browse says so in the log.
  - **The manifest** gains `uses net`: the browser's process may make TCP connections out, and nothing more than before otherwise.
- **`browse64-test` (new, in test64):**
  - **The setup:** an x86_64 boot on QEMU's own network, with `browse-host.py` on this host.
  - **The HTTP steps:**
    - the front page, its sheet and its picture;
    - the form sent, and its answer shown;
    - a 302 to a chunked page;
    - a body over the size limit refused;
    - an answer too slow given up after ten seconds;
    - a redirect loop stopped after five redirects.
  - **The HTTPS step:** a page fetched from `openssl s_server` for `taaj.test`. Its Ed25519 chain is checked up to the tls crate's test root, which the script puts in `/etc/tls`, with `/etc/hosts`.
  - **The host's side:** the script checks what the host was asked, as well as what browse logged.
- **`gui64-test`:** the site's link to `https://www.thejat.in` is now fetched; that machine has no network card, so the step checks that browse says it cannot read the page.

## Why this way

- **The existing net service, not net-rings-1:**
  - The connection is the network service's TCP as `tlsget` uses it.
  - TheJat-WSL's `net-rings-1` is the faster path; once it is merged, it only changes `taaj::net` beneath this.
- **The client's half next to the server's (`net::http`):**
  - Neither touches a connection, so both are host-tested.
  - The reader is incremental, so the limits hold while the bytes come, not after they have filled the memory.
- **HTTPS through what is in the tree:** the `tls` crate (K37) is TheJat-WSL's; browse only uses it.
  - **The limit:** it checks Ed25519 chains only, so a site of the public web (RSA or ECDSA chains) is refused, not trusted blindly.
  - **What is left:** the trust store and the other signature kinds are the TLS lane's to add.
- **`/etc/hosts` in browse:** the system's resolver has none. It is browse's own until the resolver has one (mailbox).

## Bugs

1. **browse64-test's HTTPS server never started.**
   - **Evidence:** the first run said "browse did not fetch the page over HTTPS". Every HTTP step had passed. browse logged `taaj.test:59325: nothing is listening on that port there`, and there was no `build/browse64.log.tls`.
   - **Cause:** the script runs `openssl s_server -WWW` in the page's directory, as `-WWW` serves files from there, and sends its output to `$LOG.tls`. LOG is relative (`build/browse64.log`), so from that directory the file could not be opened, and the shell never ran openssl.
   - **Fix:** the log is given by an absolute name (`TLS_LOG`), with a comment saying why.
   - **Proof:** the rerun's HTTPS steps pass (see Testing).

## Limits

- **Forms:**
  - Only GET is sent; POST's body is not.
  - No check boxes, radio buttons, `<select>`, `<textarea>`, or `<button>` elements (a `<button>`'s text shows as text).
  - No Shift+Tab: the toolkit's key reader has no back-tab.
- **The exchange:**
  - One GET at a time, `Connection: close`: no keep-alive, no compression, no cache, no cookies.
  - The ten seconds start after the connection is made: connecting has the network service's own time.
  - IPv4 only, and no IPv6 literals in addresses.
- **HTTPS:** Ed25519 chains only (above), and no trust store but the certificates in `/etc/tls`.
- **Follow-up once TheJat-WSL's `hosts-1` is merged:** the system's resolver will read `/etc/hosts` itself, and `localhost` will always resolve. browse can then drop its own reading of `/etc/hosts` (Why this way) and ask the resolver alone. Until then browse keeps its own, so `taaj.test` and the test's names resolve.
- **Public HTTPS sites wait for `tls-2`** (TheJat-WSL, being built: RSA PKCS#1 v1.5 and PSS, ECDSA P-256 and P-384 chains). browse then accepts the chains public sites send; today only Ed25519 chains are checked.

## Testing note

- Host:
  - `cd html && cargo test`: samples 11, css 8, forms 1, url 3;
  - `cd net && cargo test --test http_client`: 8.
- Boots, under the lock (`flock /tmp/taaj-test64.lock`):
  - `browse64-test` (new);
  - `gui64-test` (the link to the web);
  - `boot64-test` and `aarch64-test` (always, `tools/touched-parts.py`).
  - Results: `browse64-test` passed after bug 1's fix, its HTTPS steps included; `gui64-test` passed. `boot64-test` and `aarch64-test` passed on text-1's top, which has this branch under it.
