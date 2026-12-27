# The `wlan` protocol

*Version 5. Written by `tools/idl` from `idl/wlan.idl`.*

Wi-Fi (K218, k218-sim-1), served by wlan, the station, on "wlan": networks found, joining one, leaving, and what it is doing. Its Ethernet frames go to the network service as any card's, on "nic.wlan". Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no network of that name answered), 2 WRONG_KEY (the 4-way handshake failed: the passphrase is probably wrong), 3 FAILED (the reason is the text), 4 BUSY (a scan or join is already running), 5 REFUSED (no request of this protocol, or a passphrase WPA2 does not allow). The passphrase is never said back or logged, and kept only when asked (JoinKeep), sealed by the keyring. Version 2 (k218-wifi-1): WPA3-Personal (SAE) networks are joined too, and networks are kept across boots - JoinKeep, Forget and Kept - in /var/wifi/networks, sealed with keyring.wifi's key wifi.networks; wlan joins the strongest network kept that it hears when it starts, or once the ring is unlocked. Version 3 (k218-wifi-2): open networks, joined only when asked for as open (JoinOpen), and the simulated radio's tests (Simulate); a connection that ends by itself is joined again, and 802.11w's management frame protection is used where the network offers it (Status says). Still version 3 (k218-wifi-3, no message changed): a Scan while connected scans without leaving; wlan roams by itself to a stronger access point of the network joined; beacon protection (BIGTK) is used where the network offers it; Simulate's actions forge-beacon and signal. Version 4 (k218-eap-1): WPA2/WPA3-Enterprise networks with EAP-TLS (JoinEnterprise) - the network's CA and server name pinned, the station's client certificate signed for by keyd (keyring.wifi's key wifi.eap.NAME), never seen by wlan. Version 5 (k218-auth-1): Enterprise networks with a password (JoinPassword) - PEAP with MS-CHAPv2 inside, or EAP-TTLS with PAP or MS-CHAPv2 inside - the password sent only inside TLS to the server pinned; and 802.11r fast transition (FT-PSK, FT-802.1X) used where the network offers it, roams within its mobility domain made without a 4-way handshake (Status says).

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Scan (request 1)

Looks for networks on every channel, then answers Answer with what was found, a line each: the network's name, its address, channel, signal and security. Answered when the scan has ended (a few seconds). Connected, the connection stays (since k218-wifi-3): each other channel is visited briefly.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

Handles, in order: answer.

## Join (request 2)

Joins the network `ssid` (1 to 32 bytes) with `passphrase` (WPA2- or WPA3-Personal: 8 to 63 printable characters): a scan, authentication (open system, or SAE since version 2), association and the 4-way handshake. Answered Answer when connected (OK, with the network's line) or when it has failed (NOT_FOUND, WRONG_KEY, FAILED).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | ssid | bytes8 |
| after | passphrase | bytes (secret: never formatted) |

Handles, in order: answer.

## Leave (request 3)

Leaves the network joined, or stops a join. Answered Answer with OK.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |

Handles, in order: answer.

## Status (request 4)

What the station is doing: a line - connected (to which network), joining, scanning or idle - and why the last join ended, if it failed; then the frames counted. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |

Handles, in order: answer.

## Answer (a reply)

What a request is answered: its status, and its text.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | text | text |

## JoinKeep (request 5)

Since version 2: as Join, and once connected the network is kept - its name and passphrase, sealed by the keyring - to be joined again at the next start. Kept for this run alone while the ring is locked, and written once it is unlocked. Answered Answer as Join, its text saying whether it was kept.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | ssid | bytes8 |
| after | passphrase | bytes (secret: never formatted) |

Handles, in order: answer.

## Forget (request 6)

Since version 2: the network `ssid` no longer kept (and written so). OK, or NOT_FOUND if it was not kept. A connection to it stays.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | ssid | bytes8 |

Handles, in order: answer.

## Kept (request 7)

Since version 2: the networks kept, a name a line - never a passphrase - and whether the keyring has been read yet. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 7 |

Handles, in order: answer.

## JoinOpen (request 8)

Since version 3 (k218-wifi-2): joins the open network `ssid` (1 to 32 bytes) - no passphrase, nothing encrypted: anyone near can read what is sent, and the answer says so. Only a network with no RSN element and no Privacy bit is joined so (an encrypted one of that name: FAILED); Join never joins an open network. `keep` 1: kept as open, joined again at the next start (only open). Answered Answer as Join.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 8 |
| 1 | ssid | bytes8 |
| after | keep | u8 |

Handles, in order: answer.

## Simulate (request 9)

Since version 3: the simulated radio's tests (the kernel's `wifisim` only; REFUSED with a card's radio). `action`, words: `forge-deauth NAME` (a deauthentication in the access point NAME's name, unprotected, to this station - what anyone in range can send), `deauth-all NAME` (the access point sends every station away, under BIP if it has 802.11w), `drop NAME SECONDS` (the access point out of the air that long: the link lost); since k218-wifi-3 `forge-beacon NAME` (a beacon in NAME's name under a key the forger made up) and `signal NAME|ADDRESS DBM|off` (an access point heard so, or out of range - for roaming). Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 9 |
| 1 | action | text |

Handles, in order: answer.

## JoinEnterprise (request 10)

Since version 4 (k218-eap-1): joins the Enterprise network `ssid` (802.1X, EAP-TLS with TLS 1.3) as `identity` (an NAI, user@realm). The network's server must show a certificate for `server_name` that chains to one of the CA certificates given: neither is optional - no Enterprise network is joined without both. `key`: the name of the client certificate's key in the keyring - Ed25519 or, since k218-eap-2, P-256 (wifi.eap.NAME, imported with `keyring import sign` or `keyring import sign-p256`), opened on keyring.wifi when the server asks for a certificate - empty for none. `certificates`: DER certificates one after another - the first `ca_length` bytes the CA's, the rest the client's chain (its own certificate first; none if `key` is empty). Answered Answer as Join: OK; NOT_FOUND; FAILED with why (the server not the one pinned, the client certificate refused or wanted, EAP not finished); REFUSED for settings that pin nothing. Not kept across boots, not joined again by itself.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 10 |
| 1 | ssid | bytes8 |
| after | identity | text8 |
| after | server_name | text8 |
| after | key | text8 |
| after | ca_length | u16 |
| after | certificates | bytes |

Handles, in order: answer.

## JoinPassword (request 11)

Since version 5 (k218-auth-1): joins the Enterprise network `ssid` (802.1X) as `identity` with a password: `method` 1 PEAP (version 0, EAP-MS-CHAPv2 inside), 2 EAP-TTLS with PAP inside, 3 EAP-TTLS with MS-CHAPv2 inside. The network's server must show a certificate for `server_name` that chains to one of the CA certificates given: neither is optional, and the password goes nowhere until that certificate has been checked - then only inside TLS. `ca_and_password`: the CA certificates (DER, one after another) in its first `ca_length` bytes, the password (1 to 256 bytes) after them - never formatted, held by wlan for this join alone and wiped when the join ends, never said back or logged. Answered Answer as JoinEnterprise: OK; NOT_FOUND; FAILED with why (the server not the one pinned, the password refused, the server's MS-CHAPv2 proof wrong); REFUSED for settings that pin nothing, no password, or a method not 1-3. Not kept across boots, not joined again by itself.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 11 |
| 1 | ssid | bytes8 |
| after | identity | text8 |
| after | server_name | text8 |
| after | method | u8 |
| after | ca_length | u16 |
| after | ca_and_password | bytes (secret: never formatted) |

Handles, in order: answer.

