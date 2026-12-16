# The public web's roots on the disk: browse reads example.com, Wikipedia and GitHub over HTTPS (https-roots-1, K235, K260)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-16 to 17. On `j116-mend-1`. Milestone 3.*

## Why

k235-1 (875) and k260-1 (876) both ended with "HTTPS to the public web waits for RSA and ECDSA in `tls`". tls-2 (508) had already done that: the crate checks RSA (PKCS #1 v1.5 and PSS) and ECDSA (P-256, P-384) chains. What was missing:

- **no roots:** a run disk's /etc/tls was empty, so every public site was refused as "no certificate this machine trusts";
- **one bad file refused them all:** `connect.rs` gave every file in /etc/tls to `Anchors::new`, which refuses the whole set if it cannot read one, and the public roots include some it cannot read;
- **stale text:** its comment and its error still said "Ed25519".

## What changed

- **`tls/roots/mozilla.pem`:** the public roots as Mozilla's CA program includes them for TLS servers. It is Ubuntu's ca-certificates bundle, version 20261130ubuntu0.26.04.1, copied unchanged. `tls/roots/README` says where it came from, its licence (MPL 2.0) and how to refresh it.
- **`tls/examples/roots.rs`** (`make roots`) writes each root as DER in build/roots, named by its SHA-256. It keeps a root only if:
  - the crate reads it;
  - it is a CA;
  - it is current at build time.

  It names each one it leaves out, with the reason. Of 112, it keeps 108 and leaves out 4:
  - three roots self-signed with SHA-1 (ACCVRAIZ1, Certum Trusted Network CA, TWCA Root Certification Authority);
  - one with a P-521 key (e-Szigno TLS Root CA 2023).
- **`tools/put-roots.sh`** puts them in /etc/tls of the run disks, the AArch64 one and the stick. They go in at every build, so a kept disk gets this build's set. A root a user added under another name stays.
- **`connect.rs`** (browse and git-remote-http) reads each file in /etc/tls once at the start. It keeps those the crate reads and counts the others. One unreadable file no longer takes away the others' trust. browse's first line now says "N certificate(s) trusted, M left out".

## Tests

- **`browse64-test`** has a second HTTPS server, openssl s_server with the tls crate's RSA test chain (leaf, intermediate, root). /etc/tls holds the Ed25519 root, the RSA root, and a P-521 certificate the crate cannot read.
  - browse said "2 certificate(s) trusted, 1 left out".
  - It fetched and showed the page over both chains.
  - Passed.
- **`githttp64-test`** passed: clone over HTTP and HTTPS, push, fetch.
- **By hand:** a test disk with the 108 roots and no /etc/hosts, on QEMU's user network to the real internet. browse fetched, checked and laid out each site:
  - `https://example.com/`: 200, 577 bytes in 669 ms;
  - `https://www.wikipedia.org/`: 200, 122176 bytes, its logo and six badges from upload.wikimedia.org (one answered 429, too many requests), 6 cookies held;
  - `https://github.com/`: 200, 538228 bytes, 24 style sheets, 5334 CSS rules, 3 connections with 44 requests on kept ones.

## Seen on the way, not done here

- **WebP:** GitHub's pictures are WebP, which browse cannot read ("not a picture it can read"). That is a decoder for the image crate.
- **Fetched again:** one page fetched the same style sheet four times (`primer-react-brand-css...module.css`, 835056 bytes each time). browse keeps no cache between a page's own requests.
- **git with a public host:** not tried. The git port is not on these disks, and logging in is item C (K260's rest).
- **P-521 and SHA-1:** not supported. The three SHA-1 roots were only self-signed with SHA-1, which an anchor's trust does not depend on, but the parser refuses the algorithm at all. Reading them would be a small change, kept for later.

## Testing note

- `make roots` must keep 108 and name the four it leaves out.
- `make browse64-test` and `make githttp64-test` must pass.
- By hand, on a run disk with the network: `browse https://example.com/` shows "Example Domain".
