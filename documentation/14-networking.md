# 14. Networking

This chapter is about how TheTaaJ talks to other machines. It starts at the wire, with the frames a network card sends and receives, and climbs one layer at a time: addresses (ARP, IPv4, IPv6), the network's own messages (ICMP), datagrams (UDP), connections (TCP), and finally the things people actually use: a web server, names (DNS), an address from the network (DHCP), the time of day, and encrypted connections (TLS 1.3). Along the way it shows how the system was made faster (offloads, shared rings), safer (random sequence numbers, who may listen where, a packet filter) and more robust (sockets that outlive the network service).

Read first: [01-overview](01-overview.md) for the big picture, [07-ipc-and-capabilities](07-ipc-and-capabilities.md) because every socket in TheTaaJ is a *channel*, and [08-services-and-supervision](08-services-and-supervision.md) because the network stack is a supervised service. The card drivers themselves are described in depth in [09-drivers-and-devices](09-drivers-and-devices.md); here they get a short section. The cryptography under TLS is in [16-security](16-security.md), and the C library's side of sockets is in [12-the-c-library](12-the-c-library.md).

One naming note before we begin. The crate that holds the protocols is called `net` (in the directory `net/`). There is also a crate called `protocols`, but that one is different: it is the code generated from the interface descriptions in `idl/` (for example `idl/net.idl`, the messages a program sends to the network service). When this chapter says "the protocol crate with no machine in it", it means `net`.

## The layers and the Ethernet frame

### The idea

A network is built in **layers**. Each layer solves one problem and hands its result to the layer above. The bytes of a higher layer travel as the *payload* (the carried data) of the layer below, like a letter inside an envelope inside a parcel.

The four layers that matter here:

| Layer | Its question | Its address | Example |
|---|---|---|---|
| Link (Ethernet) | which card on this wire? | 6 bytes, the **MAC address** | `52:54:00:12:34:56` |
| Network (IPv4, IPv6) | which machine, anywhere? | 4 or 16 bytes, the **IP address** | `10.0.2.15`, `fec0::5054:ff:fe12:3456` |
| Transport (UDP, TCP) | which program on that machine? | a 16-bit **port** | `80` |
| Application (HTTP, DNS, TLS) | what does the program want? | names, paths | `GET /index.html` |

Two helper protocols sit between layers. **ARP** (Address Resolution Protocol) turns an IPv4 address into a MAC address by asking everyone on the wire "who has 10.0.2.2?". **ICMP** (Internet Control Message Protocol) carries the network's own messages, such as ping ("are you there?") and "nobody has that port".

What travels on a real cable is an **Ethernet frame**:

```
 0        6        12    14                          up to 1514
+--------+--------+-----+---------------------------+
|  to    |  from  |type |  payload                  |
+--------+--------+-----+---------------------------+
 6 bytes  6 bytes   2     46 .. 1500 bytes
```

- **to / from** are MAC addresses. Every card has one. `ff:ff:ff:ff:ff:ff` means "every card" (**broadcast**). An address whose first byte is odd means "a group of cards" (**multicast**).
- **type** (the *EtherType*) says what the payload is: `0x0800` IPv4, `0x0806` ARP, `0x86DD` IPv6.
- A frame on the wire is at least 60 bytes; a shorter one is filled up with zeroes (**padding**). The 1500 bytes of payload at most is the **MTU** (maximum transmission unit).

Every number in a network header is **big-endian**: the most significant byte first. x86 and AArch64 CPUs store numbers the other way round (little-endian), so every number read from or written to a packet must be turned round.

### An analogy

Layers are like sending a letter abroad. You write the letter (application) and put it in an envelope with a room number (port). The company mailroom puts that in a parcel addressed to the building (IP address). The courier only reads the street address of the next depot (MAC address) and never opens the parcel. The analogy stops being accurate at reliability: a postal service tries hard to deliver; a network layer is allowed to lose, double or reorder anything, and only TCP, far up, makes it reliable again.

### How TheTaaJ does it

Each layer's header has a small module in `net/src/wire.rs` that reads it from bytes and writes it to bytes. The Ethernet one is the shortest:

`net/src/wire.rs:59-84`
```rust
pub mod ethernet {
    use super::*;

    pub const HEADER: usize = 14;
    pub const TYPE_IPV4: u16 = 0x0800;
    pub const TYPE_ARP: u16 = 0x0806;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Frame<'a> {
        pub to: Mac,
        pub from: Mac,
        pub kind: u16,
        pub payload: &'a [u8],
    }

    pub fn parse(frame: &[u8]) -> Option<Frame<'_>> {
        (frame.len() >= HEADER).then(|| Frame { to: mac(frame, 0), from: mac(frame, 6), kind: be16(frame, 12), payload: &frame[HEADER..] })
    }

    /// Writes the header at the start of `frame`.
    pub fn write(frame: &mut [u8], to: Mac, from: Mac, kind: u16) {
        frame[..6].copy_from_slice(&to);
        frame[6..12].copy_from_slice(&from);
        frame[12..14].copy_from_slice(&kind.to_be_bytes());
    }
}
```

Rust notes for this snippet:

- `Frame<'a>` has a **lifetime parameter** `'a`. `payload: &'a [u8]` is a *borrowed slice*: a pointer and a length into the frame's own bytes, not a copy. The compiler checks that no `Frame` lives longer than the bytes it points into.
- `Option<Frame<'_>>` means "a frame, or nothing" (`Some(frame)` or `None`). A frame shorter than 14 bytes is no frame, and `parse` says so by returning `None` instead of crashing.
- `(condition).then(|| ...)` runs the closure (the `|| ...` part, a small anonymous function) only if the condition is true, and wraps the result in `Some`.
- `kind.to_be_bytes()` turns the number into its big-endian bytes; `be16` (a helper at the top of the file) does the opposite.

The layers are listed at the top of the crate:

`net/src/lib.rs:12-24`
```rust
//! The layers, outermost first - each is the payload of the one before:
//!
//!   Ethernet   from one card to another on the same wire
//!     ARP        "who has address 10.0.2.2?" - "I, card 52:55:..."
//!     IPv4       from one machine to another, across networks
//!       ICMP       the network's own messages: ping, "nobody there"
//!     IPv6       the same, with addresses of 16 bytes (K36)
//!       ICMPv6     ping and errors, and Neighbour Discovery: ARP's
//!                  work, and the router saying which network this is
//!       UDP        from one program to another: a port number each
//!       TCP        a connection: bytes that arrive, in order, or are
//!                  sent again (`tcp`)
//!         HTTP       a request for a page, and its answer (`http`)
```

Each layer reads one small number and picks who is next: the EtherType picks ARP, IPv4 or IPv6; the IP protocol number picks ICMP, UDP or TCP; the port picks the program. The stack's `receive_on` is the first of those decisions:

`net/src/stack.rs:2152-2158`
```rust
        let received = match ethernet::parse(frame) {
            Some(frame) if frame.kind == ethernet::TYPE_ARP => self.receive_arp(frame.payload, on, now, wire),
            Some(frame) if frame.kind == ethernet::TYPE_IPV4 => self.receive_ip(frame.payload, checked, now, wire),
            Some(frame) if frame.kind == ipv6::ETHERTYPE => self.receive_ip6(on, frame.from, frame.payload, checked, now, wire),
            Some(_) => Received::Dropped(Why::Unsupported),
            None => Received::Dropped(Why::Malformed),
        };
```

A `match` with `if` guards: each arm is tried in order, and the first whose pattern fits *and* whose guard is true is taken.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the protocols live | A crate with no I/O (`net`); the service is plumbing | In the service: nothing could be tested without booting (entry 063) |
| Numbers on the wire | Every one through `from_be_bytes` / `to_be_bytes` | Casting a header to a struct: the byte order and the alignment would be wrong on these CPUs (inferred; the crate never does it) |
| A frame that lies about its size | `None` / `Err(Bad)` | Trusting the length field: one bad packet could read past the buffer (entry 063: "never believe a length") |

### See it work

On the host, about a second (after the first build):

```
cd net && cargo test
```

The crate has 122 tests today (`test result: ok. 122 passed`). The journal counts grew along the way: 30 in entry 063, 72 in 064, 78 in 065, 120 in 319.

On TheTaaJ, `make run64`, and look at the boot log:

```
[net] this machine is 10.0.2.15/24 on card 52:54:00:12:34:56, with its router at 10.0.2.2
```

### Read more

- [063 On the network](../docs/journal/063-on-the-network.md)

## The network card drivers

### The idea

A disk only answers: nothing happens until the driver asks. A network card also **speaks first**: a frame arrives when someone out there sends it. So a card driver must always have empty buffers ready *before* frames arrive. The usual structure is a pair of **rings** (circular arrays) in memory shared with the card by **DMA** (direct memory access: the card reads and writes main memory without the CPU):

- a **receive ring** of empty buffers the card may fill; each filled one is handed back and offered again;
- a **transmit ring** of frames to send; the card marks each one done.

Each ring has two indexes: one the card moves (the **head**) and one the driver moves (the **tail**). One slot is always left empty, so that "head equals tail" can only mean "empty".

The second idea is **who waits for whom**. If a program does not read the frames given to it, the driver must not stop: it drops the frame and counts it. If the card has no room to send, the *sender* must wait. This is called **back-pressure**: the slow party slows down whoever feeds it, instead of memory filling up without limit.

### An analogy

The receive ring is a row of empty mailboxes outside a house: the postman (the card) puts letters in whichever box is next, and the resident (the driver) empties them and puts the boxes back. If the resident never comes, the postman finds the boxes full and throws the letters away. It stops being accurate in that a real postman would knock; a card can only signal with an interrupt, and it may not even do that (some cards here are polled).

### How TheTaaJ does it

There are two drivers, both ordinary ring-3 programs: `nic` for the virtio card (QEMU's own; PCI on the PC, memory-mapped on AArch64) and `e1000` for Intel's 82540EM and 82574L (entry 087). Everything that does not depend on the card is in one shared module, `taaj::nic_service`, and a driver only has to provide a `Card`:

`user/src/nic_service.rs:59-93`
```rust
pub trait Card {
    /// Its Ethernet address.
    fn address(&self) -> [u8; nic::ADDRESS];
    /// Whether it has a link: a cable, and something at the other end.
    fn link_up(&mut self) -> bool;
    /// Every frame the card has received since the last call, in order,
    /// to `pass` - the frame (without anything the card puts in front
    /// of it), or None for one that could not be used, and whether the
    /// card checked its checksums and found them right (K58). Each
    /// buffer goes back to the card after `pass` has seen it.
    fn receive(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool));
    /// Puts `frame` (FRAME_MIN to FRAME_MAX bytes: checked before this
    /// is called) on the wire, filled up to WIRE_MIN. False if the card
    /// has no room.
    fn send(&mut self, frame: &[u8]) -> bool;
```

A **trait** in Rust is a list of functions a type promises to have, like an interface. `&mut dyn FnMut(...)` is a *trait object*: "some function, decided at run time, that may change things it captured". The driver calls `pass` once per frame.

The e1000's receive loop shows the descriptor ring and the "DD" (descriptor done) bit the card sets:

`e1000/src/lib.rs:643-697`
```rust
    pub fn receive(&mut self, mut pass: impl FnMut(Option<&[u8]>, bool)) -> usize {
        let mut taken = 0;
        // The last descriptor given back: the card told once, at the end
        // (net-fast-1; a register write is an exit to the hypervisor, and
        // Linux's e1000 too writes RDT once for many) - with
        // `give_back_in_batches`, only once RX_TELL_AFTER are untold.
        let mut given = None;
        while taken < RX_DESCRIPTORS {
            let at = layout::RX_RING + self.rx_next * desc::SIZE;
            let status = self.dma.read8(at + desc::RX_STATUS);
            if status & desc::DD == 0 {
                break;
            }
            // The rest of the descriptor, and the buffer, are read only
            // after DD was seen.
            fence(Ordering::Acquire);
            let length = usize::from(self.dma.read16(at + desc::LENGTH)).min(BUFFER);
            let errors = self.dma.read8(at + desc::RX_ERRORS);
            let whole = status & desc::EOP != 0;
            // Checked: the card looked at both sums (it did not say to
            // ignore it), and found no error in either. A sum it found
            // wrong is not a reason to drop the frame: it goes on
            // unchecked, and is checked again in software - QEMU's
            // 82574L calls some right ones wrong (K58: losing them took
            // TCP in from 26 MB/s to 4).
            let sums_wrong = errors & (desc::RX_TCPE | desc::RX_IPE) != 0;
            let checked = !sums_wrong && status & desc::RX_IXSM == 0 && status & (desc::RX_TCPCS | desc::RX_IPCS) == desc::RX_TCPCS | desc::RX_IPCS;
            let errors = errors & !(desc::RX_TCPE | desc::RX_IPE);
            if whole && !self.rx_discarding && errors == 0 {
                pass(Some(self.dma.slice(layout::RX_BUFFERS + self.rx_next * BUFFER, length)), checked);
            } else if whole {
                // The last piece of a frame too big for a buffer, or a
                // damaged one: one frame lost.
                pass(None, false);
            }
            // Not the end of a frame: its other pieces follow.
            self.rx_discarding = !whole;

            // Given back: status cleared, then it is the card's again.
            self.dma.write8(at + desc::RX_STATUS, 0);
            given = Some(self.rx_next);
            self.rx_next = (self.rx_next + 1) % RX_DESCRIPTORS;
            taken += 1;
        }
        self.rx_untold += taken;
        if let Some(last) = given {
            if !self.rx_batching || self.rx_untold >= RX_TELL_AFTER {
                self.rx_untold = 0;
                // Every status cleared before the card may take them again.
                fence(Ordering::Release);
                self.bus.write(reg::RDT, last as u32);
            }
        }
        taken
    }
```

Two things to notice. The loop is bounded by `RX_DESCRIPTORS`: entry 087 found, by a planted fault, that an unbounded loop let a misbehaving card keep the driver there for ever. And the `fence` calls are **memory barriers**: they stop the CPU from reordering the reads of the descriptor before the read of the DD bit (Acquire), and the write of the tail register from moving before the status is cleared (Release). Without them a fast CPU could read a half-written descriptor.

Frames travel between the driver and its client (the network service) by the protocol `abi::nic`. In entry 062 a message held at most 1024 bytes, so a 1514-byte frame went as two messages, `PART` then `LAST`, with `DROP` to forget a half-sent frame. Messages are 16 KiB now (`abi::MESSAGE_MAX`, K63), and since entry 312 the service and the driver exchange frames through shared rings instead (see "Frames through shared rings" below); the message form is still there for a driver that does not take rings.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A slow listener | Drop the frame and count it | Wait for it: one stuck program would stop the card for everyone (062) |
| Card has no room to send | Stop reading requests; the client gets `QueueFull` | Refuse silently (the first version): TCP would see loss on a wire that lost nothing (062) |
| Shared client half | `taaj::nic_service`, used by `nic` and `e1000` | Copying ~250 lines into each driver: two copies drift apart (087) |
| e1000 interrupts | MSI, else polled; never MSI-X | MSI-X needs the IVAR register programmed; with it on, no interrupt ever came (087, mutation B3) |
| Bound on `receive` | At most one ring's worth per call | Unbounded: a card that keeps marking descriptors done starves the clients (087) |

### See it work

These boot TheTaaJ in QEMU and take a few minutes each; they run on the host and type into TheTaaJ:

- `make net64-test` (virtio on the PC) and `make aarch64-net-test`: the test program `niccheck` against a peer on the host (`kernel/kernel64/scripts/wire.py`). The test requires `[niccheck] N checks, all passed: card ...`, the peer's own `wire: ok: ...` verdict, and a second run where the driver is made to hang (`niccheck restart`) and init replaces it: `[init] nic has not answered for 2 s - stopping it`.
- `make e1000-64-test`: the same over the 82540EM (polled) and the 82574L (MSI).

By hand, `make run64 RUN_NIC=e1000` boots with an Intel card; the log shows `[e1000] Intel 82540EM at 00:04.0: address 52:54:00:12:34:56, link up, rings of 32 and 16, polled` (entry 087).

### Read more

- [062 A network card](../docs/journal/062-a-network-card.md)
- [087 Intel Ethernet: an e1000 driver, beside nic](../docs/journal/087-e1000-intel-ethernet.md)
- Chapter [09-drivers-and-devices](09-drivers-and-devices.md) for virtio queues, PCI, MSI and DMA.

## The protocol crate with no machine in it: Ethernet, ARP, IPv4, ICMP, UDP

### The idea

Above the card, a network stack is mostly **checking**: lengths that may lie, checksums that may not match, packets meant for someone else. The protocols themselves are arithmetic on bytes.

- **IPv4** (RFC 791) carries a packet from one machine to another, across networks. Its header (20 bytes without options) holds the version, the header length, the total length, an identification number, the fragment flags and offset, a **TTL** (time to live: how many routers it may still pass), the protocol inside (1 ICMP, 6 TCP, 17 UDP), a header checksum, and the two addresses.
- An address has a **prefix**: `10.0.2.15/24` means the first 24 bits name the network. Machines on the same network are **neighbours**: a packet for them goes straight to their card. A packet for anywhere else goes to the **router** (gateway), but with the far machine's address still in the IP header. That one sentence, *frame to the router, packet to the destination*, is all routing is at an end machine.
- **ARP** finds the neighbour's card: "who has 10.0.2.2? tell 10.0.2.15", sent to everyone; the owner answers to the asker alone.
- **ICMP** (RFC 792): echo request and reply (ping), "destination unreachable", "time exceeded".
- **UDP** (RFC 768): a **datagram** from a port to a port. No order, no promise that it arrives.
- The **Internet checksum** (RFC 1071): add the bytes as 16-bit numbers, fold the carries back in, invert. A receiver adds the same bytes *with* the checksum in place and must get zero. UDP's and TCP's checksums also cover a **pseudo-header** (the two addresses, the protocol, the length) that is not in their own header, so a packet delivered to the wrong machine fails its checksum.

A design idea from outside TheTaaJ is central here: **sans-I/O** (no input/output inside). The protocol code is given bytes and the time, and gives back bytes to send; it never touches a card, a clock or a channel. Then a host test can play the whole network.

### An analogy

The stack is a clerk at a sorting desk who is handed one parcel at a time and a clock reading. The clerk never walks to the door; whatever must go out is put in an out-tray (the `Wire`). A test can hand the clerk any parcel and any time it likes, and read the out-tray. Where it stops: a real clerk could look at a wall clock; this one only knows the time it is told, which is exactly what makes "wait three seconds and give up" testable in microseconds.

### How TheTaaJ does it

The checksum is one function, used for IPv4, ICMP, UDP and TCP:

`net/src/checksum.rs:28-75`
```rust
pub fn add(sum: u32, data: &[u8]) -> u32 {
    let even = data.len() & !1;
    let mut sum = sum + u32::from(sum_even(&data[..even]));
    if let Some(&last) = data.get(even) {
        sum += u32::from(last) << 8;
    }
    sum
}
// ...
fn sum_even(data: &[u8]) -> u16 {
    let (blocks, rest) = data.as_chunks::<32>();
    let (mut a, mut b) = (0u64, 0u64);
    for block in blocks {
        let (words, _) = block.as_chunks::<4>();
        a += u64::from(u32::from_le_bytes(words[0])) + u64::from(u32::from_le_bytes(words[1]));
// ...
    let mut s = (a & 0xFFFF_FFFF) + (a >> 32) + (b & 0xFFFF_FFFF) + (b >> 32);
    while s >> 16 != 0 {
        s = (s & 0xFFFF) + (s >> 16);
    }
    (s as u16).swap_bytes()
}

/// Folds the carries back in and inverts: the checksum to put in a
/// header - or, over data that includes its checksum, 0 if it is whole.
pub fn finish(mut sum: u32) -> u16 {
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}
```

`as_chunks::<32>()` splits a slice into 32-byte arrays plus a leftover; the sizes are known to the compiler, so no index can be out of range. The words are added eight 32-bit little-endian numbers at a time into two 64-bit sums, not one 16-bit big-endian word at a time (net-fast-1): the ones' complement sum is the same whichever order each word's two bytes are read in, with the result's two bytes swapped (RFC 1071 2(B)), and since 2^16 is 1 modulo 0xFFFF a 32-bit number counts as its two halves. Two bytes a step had made the sums a large part of the network service's time. The result is not the plain sum of the words but one equal to it modulo 0xFFFF, and zero only when every word is - all that `finish` reads. `if let Some(&last) = data.get(even)` takes the odd byte left over, if there is one.

Reading an IPv4 header follows the rule "never believe a length": every stated length is checked against the bytes really there before anything is sliced.

`net/src/wire.rs:176-206`
```rust
    pub fn parse(packet: &[u8]) -> Result<(Header, &[u8]), Bad> {
        if packet.len() < HEADER {
            return Err(Bad::Length);
        }
        if packet[0] >> 4 != 4 {
            return Err(Bad::Kind);
        }
        let header_length = usize::from(packet[0] & 0xF) * 4;
        let total = usize::from(be16(packet, 2));
        if header_length < HEADER || total < header_length || total > packet.len() {
            return Err(Bad::Length);
        }
        if checksum::of(&packet[..header_length]) != 0 {
            return Err(Bad::Checksum);
        }
        let flags_and_offset = be16(packet, 6);
        let header = Header {
            header_length,
            identification: be16(packet, 4),
            // Bit 13 is "more fragments"; the low 13 bits are where
            // this piece belongs.
            fragment: flags_and_offset & 0x3FFF != 0,
            offset: usize::from(flags_and_offset & 0x1FFF) * 8,
            more: flags_and_offset & 0x2000 != 0,
            ttl: packet[8],
            protocol: packet[9],
            source: ip(packet, 12),
            destination: ip(packet, 16),
        };
        Ok((header, &packet[header_length..total]))
    }
```

`Result<T, E>` is Rust's "a value or an error" type: `Ok(value)` or `Err(error)`. The payload returned ends at `total`, not at the end of the frame: a short packet arrives padded with zeroes, and those zeroes are not data.

`IPv4`'s writer sets "do not fragment" on every packet it sends whole (`net/src/wire.rs:210-215`), and UDP's writer handles an oddity of the checksum: zero means "no checksum", so a sum that comes out as zero is sent as `0xFFFF`, which adds up the same:

`net/src/wire.rs:773-777`
```rust
        let sum = checksum::finish(checksum::add(pseudo(source, destination, length), &segment[..length]));
        // Zero is taken: it means "no checksum". A sum that comes out
        // zero is sent as 0xFFFF, which adds up to the same.
        let sum = if sum == 0 { 0xFFFF } else { sum };
        segment[6..8].copy_from_slice(&sum.to_be_bytes());
```

The **stack** (`net/src/stack.rs`) is what behaves like a machine. Frames to send go out through a `Wire`:

`net/src/stack.rs:332-375`
```rust
pub trait Wire {
    fn send(&mut self, frame: &[u8]);

    /// A frame for the card of interface `interface` (K57). A wire with
    /// one card sends every frame on it.
    fn send_on(&mut self, interface: usize, frame: &[u8]) {
        let _ = interface;
        self.send(frame);
    }
    // ...
}

impl<F: FnMut(&[u8])> Wire for F {
    fn send(&mut self, frame: &[u8]) {
        self(frame)
    }
}
```

The trait has *default methods* (`send_on` has a body, so a type only has to write `send`). The `impl<F: FnMut(&[u8])> Wire for F` line is a **blanket implementation**: every closure that takes a frame is a `Wire`. So a test can write `stack.receive(&frame, now, &mut |f: &[u8]| sent.push(f.to_vec()))` and collect what the stack sent. In the real service the `Wire` is a struct, `Card`, that hands frames to the driver.

The stack's whole interface takes `now`, a number of milliseconds that is only ever compared:

`net/src/stack.rs:2114-2541` (four signatures from it, at lines 832, 1103, 1163 and 1332)
```rust
    pub fn receive<'a>(&mut self, frame: &'a [u8], now: u64, wire: &mut dyn Wire) -> Received<'a> {
    // ...
    pub fn send_udp(&mut self, from_port: u16, to: impl Into<Ip>, to_port: u16, payload: &[u8], now: u64, wire: &mut dyn Wire) -> Sent {
    // ...
    pub fn send_echo(&mut self, to: impl Into<Ip>, identifier: u16, sequence: u16, data: &[u8], now: u64, wire: &mut dyn Wire) -> Sent {
    // ...
    pub fn tick(&mut self, now: u64, wire: &mut dyn Wire, gave_up: &mut dyn FnMut(Ip)) {
```

`impl Into<Ip>` means "anything that can be turned into an `Ip`": an `Ipv4`, an `Ipv6`, or an `Ip` itself.

**ARP.** The stack answers "who has my address?" to the asker alone, and refuses to believe anyone else claiming its address:

`net/src/stack.rs:2170-2200`
```rust
    fn receive_arp<'a>(&mut self, payload: &[u8], on: usize, now: u64, wire: &mut dyn Wire) -> Received<'a> {
        let Some(packet) = arp::parse(payload) else {
            return Received::Dropped(Why::Malformed);
        };
        let config = self.tables.interfaces[on];
        // Someone else saying they have this interface's address: not
        // believed, and not answered.
        if packet.sender_ip == config.address {
            return Received::Dropped(Why::NotForUs);
        }
        let for_us = config.address != Ipv4::NONE && packet.target_ip == config.address;
        self.learn(Ip::V4(packet.sender_ip), packet.sender_mac, for_us, on, now, wire);
        if !for_us {
            return Received::Dropped(Why::NotForUs);
        }
        if packet.operation == arp::REQUEST {
            // ...
            answer.write(&mut frame[ethernet::HEADER..]);
            self.counters.arp_answered += 1;
            self.put(on, &frame, wire);
        }
        Received::Handled
    }
```

`let ... else { return ...; }` is Rust's "let-else": take the value apart, and if it does not fit the pattern, run the `else` block, which must leave the function.

Before sending to a neighbour whose card it does not know, the stack **holds the packet back** and asks:

```
send_udp(... to 10.0.2.2 ...)
   |
   +-- card address known?  yes -> frame goes out            Sent::Sent
   |
   no
   +-- the packet is held back (16 places)                   Sent::Waiting
   +-- "who has 10.0.2.2?" goes to every card
          |
          +-- answer comes  -> every packet held for it goes out, in order
          +-- no answer     -> asked again after 1 s, and again;
                               after 3 tries the packets are dropped
```

`net/src/stack.rs:92-98`
```rust
/// How often "who has this address?" is asked before giving up, and
/// how long each answer is waited for.
pub const ARP_TRIES: u8 = 3;
pub const ARP_RETRY_MS: u64 = 1000;
/// How long an answer is believed. Cards are replaced and addresses
/// move: after this, the question is asked again.
pub const ARP_KEEP_MS: u64 = 60_000;
```

**Ping.** A ping sent to everyone is not answered, because if every machine answered, one forged packet would make a whole network shout at one address:

`net/src/stack.rs:2242-2251`
```rust
                match message.kind {
                    // A ping to everyone is not answered: a way to make
                    // a whole network shout at one address.
                    icmp::ECHO_REQUEST if !to_everyone && message.data.len() <= ECHO_DATA_MAX => {
                        self.frame.out[INNER_AT + icmp::HEADER..][..message.data.len()].copy_from_slice(message.data);
                        let length = icmp::write(&mut self.frame.out[INNER_AT..], icmp::ECHO_REPLY, 0, message.rest, message.data.len());
                        self.counters.echoes_answered += 1;
                        self.dispatch(Ip::V4(header.source), ipv4::PROTOCOL_ICMP, length, now, wire);
                        Received::Handled
                    }
```

**UDP** arriving for a program comes back to the caller as `Received::Udp { from, from_port, to_port, payload, packet }`. If no program has that port, the service calls `Stack::refuse_udp`, which sends ICMP "port unreachable" quoting the start of the datagram (`net/src/stack.rs:1183-1197`).

Every dropped frame is counted by its reason (`Why::Malformed`, `BadChecksum`, `NotForUs`, `Fragment`, `Unsupported`, `Filtered`), and `netinfo` shows the counters.

### Why this way

From entry 063:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Time in the stack | A number passed in | Reading a clock inside: a test of "asked again after one second" would take a second |
| Unknown port | ICMP "port unreachable" | Silence: the sender waits for nothing, and tools that probe ports rely on the message |
| Ping to everyone | Not answered | Answered: it turns a network into an amplifier |
| Card address learned from | ARP only | Any IPv4 packet's source: one forged packet would redirect traffic |
| The peers in the tests | A hand-written router in Python, and QEMU's own network | Only host tests: the same misunderstanding on both sides passes |

The last row deserves a word. Entry 063 found that two checksums worked out by hand for a reference packet were both wrong, and the code was right. A test is only worth something if its expected value does not come from the code under test. So `kernel/kernel64/scripts/wire-ip.py` packs every header with Python's `struct`, sharing no line with TheTaaJ.

### See it work

Host: `cd net && cargo test`.

TheTaaJ (`make run64`), from the testing notes of entry 063:

| Type | You should see |
|---|---|
| `netinfo` | `address  10.0.2.15/24`, `router   10.0.2.2`, `card     52:54:00:12:34:56`, then counters |
| `ping 10.0.2.2` | four lines `56 bytes from 10.0.2.2: seq=1 ttl=255 time ...`, then `4 sent to 10.0.2.2, 4 answered` |
| `ping 10.0.2.99 1` | `10.0.2.99 cannot be reached: seq=1, nobody on this network has that address` |

Boot tests (a few minutes): `make ip64-test` and `make aarch64-ip-test`, against `wire-ip.py` and against QEMU's network (`udp-host.py`).

### Read more

- [063 On the network](../docs/journal/063-on-the-network.md)

## TCP: a connection with no machine in it

### The idea

IP gives packets that may be lost, doubled or reordered, and nobody is told. Almost everything people use the network for (a page, a file, a login) needs a **stream**: bytes that arrive, all of them, once, in order, or a clear "it failed". **TCP** (Transmission Control Protocol, RFC 9293) makes the second out of the first with one idea: **every byte has a number**.

- Each side picks where its numbering starts, the **initial sequence number** (ISN), and says it in its first segment, the **SYN**. The other answers with its own SYN and an **ACK** ("the next number I expect from you is N"). A third segment acknowledges that. This is the **three-way handshake**.
- Every later segment carries the number of its first byte (the **sequence number**) and acknowledges what has arrived from the other side.
- What is not acknowledged in time is sent again (**retransmission**). What arrives twice has a number already passed and is dropped. What arrives after a gap is kept aside until the gap is filled.
- Each side says how many more bytes it has room for: the **window**. The other sends no more than that (**flow control**: protecting the receiver).
- The sender also limits itself by its estimate of what the *network* carries: the **congestion window**. It starts small, roughly doubles every round trip while all is well (**slow start**), then grows by one segment per round trip, and is cut after a loss (**congestion control**: protecting the routers on the way).
- "I have no more to send" is a **FIN**, and it takes a number like a byte, so it is acknowledged and resent like one. Each direction closes by itself. A **RST** (reset) says "no such connection: forget it".

```
  machine (10.0.2.15:49153)                    host (10.0.2.2:47200)
         |  SYN  seq=1000                            |   "my numbering starts at 1000"
         |------------------------------------------>|
         |  SYN+ACK  seq=5000 ack=1001               |   "mine at 5000; I expect your 1001"
         |<------------------------------------------|
         |  ACK  seq=1001 ack=5001                   |   both know both numberings
         |------------------------------------------>|
         |  seq=1001 "hello\n" (6 bytes)             |
         |------------------------------------------>|
         |  ACK  ack=1007                            |   "everything before 1007 arrived"
         |<------------------------------------------|
         |  FIN  seq=1007                            |   "I have no more to send"
         |------------------------------------------>|
```

How long to wait before resending is the **retransmission timeout** (RTO). Too short, and a slow answer is taken for a lost one; too long, and a loss holds the connection up. RFC 6298 measures it: a smoothed average round-trip time and how much it varies. **Karn's rule**: never time a segment that was sent twice, because nobody knows which copy the acknowledgment answers. After a timeout the wait doubles (**exponential backoff**).

### An analogy

TCP is like sending a long book by post one numbered page per envelope. The reader sends back postcards: "I have everything up to page 41". Pages that never get a postcard are sent again; a page that arrives twice is thrown away; page 45 arriving before 42 waits on the table. The reader also writes "I have room for 20 more pages on my desk" (the window). Where it stops: the post office does not tell you when it is overloaded, and neither does the network; TCP has to *guess* from losses, which is what the congestion window is.

### How TheTaaJ does it

`net/src/tcp.rs` is one connection and nothing else. Like the rest of the crate it touches no card, clock or channel. Its whole interface:

```rust
let mut connection = Connection::connect(first_number, Buffers::default());
connection.poll(now, &mut payload)   // -> Some(Out { sequence, acknowledgment, flags, window, .. })
connection.segment(&segment, now)    // a segment arrived for it
connection.tick(now)                 // the clock
connection.write(data)               // the program's bytes, as many as there is room for
connection.read(&mut out)            // what arrived, in order
connection.shutdown()                // "no more from me"
```

(That block is the shape from entry 064's journal, not a quote of one file; the methods are `pub fn` in `net/src/tcp.rs`, for example `poll` at line 776 and `segment` at line 1009.)

`poll` is how anything leaves: it is called until it says `None`, after anything that may have changed what there is to send. That shape makes TCP testable: a host test is two connections and a loop that carries `poll`'s output to the other's `segment`, or drops it, or carries it twice, or later.

**Numbers that go round.** Sequence numbers are 32 bits; after 4294967295 comes 0. So "a is before b" cannot be `a < b`:

`net/src/tcp.rs:132-141`
```rust
/// `a` comes before `b`. The numbers go round - after 0xFFFFFFFF comes
/// 0 - so "before" means "less than half the circle behind": the
/// difference, read as a signed number, is negative.
fn before(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

fn after(a: u32, b: u32) -> bool {
    before(b, a)
}
```

`wrapping_sub` is Rust's way of saying "I mean arithmetic that goes round": plain `-` stops the program in a debug build when the result would be negative. Entry 064's mutation testing found a version with plain signed numbers that was wrong only across *halfway* round; a test (`a_connection_may_pass_halfway_round_too`) now crosses it.

**The state machine.** The states have RFC 9293's names:

`net/src/tcp.rs:26-43`
```rust
//! ```text
//!   connect()                         a SYN arrives for a listener
//!       | send SYN                        | send SYN+ACK
//!   SynSent                           SynReceived
//!       | SYN+ACK arrives, send ACK       | its ACK arrives
//!       +----------> Established <--------+
//!           shutdown() |        | FIN arrives
//!             send FIN |        | (acknowledged)
//!               FinWait1        CloseWait
//!     our FIN is  |    | FIN        | shutdown(): send FIN
//!   acknowledged  |    | arrives    |
//!          FinWait2   Closing     LastAck
//!     FIN arrives |    | our FIN    | our FIN is acknowledged
//!                 |    | is acked   |
//!                TimeWait         Closed
//!                    | ten seconds
//!                 Closed
//! ```
```

**TimeWait** is the odd one: the side that closed first remembers the connection for a while, because its last ACK may be lost and the other side's FIN may come again. Here it is `TIME_WAIT_MS = 10_000`; the standard asks for minutes.

**Measuring the wait.** Each acknowledgment of a timed segment feeds RFC 6298's formula:

`net/src/tcp.rs:1159-1172`
```rust
    fn measured(&mut self, took: u64) {
        match self.smoothed {
            None => {
                self.smoothed = Some(took);
                self.variation = took / 2;
            }
            Some(smoothed) => {
                self.variation = (3 * self.variation + smoothed.abs_diff(took)) / 4;
                self.smoothed = Some((7 * smoothed + took) / 8);
            }
        }
        let smoothed = self.smoothed.unwrap_or(took);
        self.rto = (smoothed + (4 * self.variation).max(10)).clamp(RTO_MIN_MS, RTO_MAX_MS);
    }
```

The wait used is `rto` doubled once per timeout since the last acknowledgment (`fn wait` at `net/src/tcp.rs:707-709`: `(self.rto << self.backoff.min(16)).min(RTO_MAX_MS)`), between 200 ms and 60 s. Karn's rule is in `sent` (`net/src/tcp.rs:745-756`): a segment is timed only if it goes past the highest number ever sent.

**A timeout** sends everything from the oldest unacknowledged byte again, and starts the congestion window again from one segment:

`net/src/tcp.rs:1115-1145`
```rust
        if self.timer.is_some_and(|timer| now >= timer) {
            self.timer = None;
            let limit = if matches!(self.state, State::SynSent | State::SynReceived) { SYN_RETRIES } else { DATA_RETRIES };
            if self.retries >= limit {
                // Tell the other side, in case it is there after all
                // and only its answers are lost.
                if self.state != State::SynSent {
                    self.reset_owed = Some(Reset::Abort);
                }
                return self.fail(Failure::TimedOut);
            }
            self.retries += 1;
            // Wait twice as long next time, and start again with one
            // segment at a time: if the network is losing packets
            // because it is full, sending as before makes it worse for
            // everyone. (Not for a shut window: that is the other
            // side's program being slow, not the network.)
            self.backoff += 1;
            self.sample = None;
            self.duplicates = 0;
            if self.window == 0 {
                self.probe = true;
            } else {
                self.slow_start_until = self.half_of_what_was_on_its_way();
                self.congestion_window = self.mss as u32;
            }
            // From the oldest unacknowledged number on (`poll` starts
            // the timer as it sends).
            self.next = self.unacknowledged;
        }
```

A SYN is tried 4 more times (1 + 2 + 4 + 8 + 16 = 31 seconds), data 6. When the window is shut (`window == 0`), the timer instead sends a one-byte **window probe**, so a lost "I have room again" cannot leave both sides waiting for each other for ever.

**Fast retransmit.** Waiting for the timer is slow when only one segment in the middle was lost. The receiver then answers every later segment with the *same* acknowledgment. Three such **duplicate ACKs** in a row and the missing segment is sent at once, and the congestion window is halved:

`net/src/tcp.rs:1459-1464`
```rust
                self.duplicates = self.duplicates.saturating_add(1);
                if self.duplicates == 3 {
                    self.resend_one = true;
                    self.recovery = Some(self.unacknowledged);
                    self.slow_start_until = self.half_of_what_was_on_its_way();
                    self.congestion_window = self.slow_start_until;
```

**Congestion window growth** on each acknowledgment, counted in bytes acknowledged (RFC 3465, K228): by the bytes acknowledged (at most two segments) during slow start, by one segment for each window's worth acknowledged after:

`net/src/tcp.rs:1250-1271`
```rust
        self.backoff = 0;
        let mss = self.mss as u32;
        // Counted in bytes acknowledged (K228, RFC 3465's appropriate
        // byte counting): an acknowledgment may cover many segments - a
        // receiver that answers every second one, or a batch, or a
        // segment the card cut up. In slow start, what it covers, up to
        // two segments (L = 2); after it, one segment for each window's
        // worth acknowledged, however many answers that took.
        let more = if data == 0 {
            0
        } else if self.congestion_window < self.slow_start_until {
            (data as u32).min(2 * mss)
        } else {
            self.bytes_acknowledged = self.bytes_acknowledged.saturating_add(data as u32);
            if self.bytes_acknowledged >= self.congestion_window {
                self.bytes_acknowledged -= self.congestion_window;
                mss
            } else {
                0
            }
        };
        self.congestion_window = (self.congestion_window + more).min(1 << 20);
```

It starts at 10 segments (`FIRST_SEGMENTS`, RFC 6928). This is roughly the classic "Reno" algorithm.

**What arrives ahead of a gap** is written straight into the receive buffer where it will belong, and up to four such pieces are tracked (`AHEAD = 4`). When the missing segment comes, everything it joins up with is delivered at once:

`net/src/tcp.rs:1519-1532`
```rust
        let taken = self.receive.push(payload);
        self.receive_next = self.receive_next.wrapping_add(taken as u32);
        let mut finished = segment.has(FIN) && taken == payload.len();
        // Did that fill a gap? Then what was kept past it has arrived
        // too.
        while self.ahead_count > 0 && !after(self.ahead[0].0, self.receive_next) {
            let (_, end) = self.ahead[0];
            if after(end, self.receive_next) {
                self.receive.extend(end.wrapping_sub(self.receive_next) as usize);
                self.receive_next = end;
            }
            self.ahead.copy_within(1..self.ahead_count, 0);
            self.ahead_count -= 1;
        }
```

```
expected: 1001
held:     [2461..3921) [3921..5381)  -> joined: [2461..5381)
arrives:  1001..2461   -> delivered 1001..5381, acknowledgment 5381
```

**Old segments must undo nothing.** Most conditions in `segment_synchronized` exist so that a late, old segment (an old ACK, an old window, an old FIN) changes nothing. A RST is believed only with exactly the number expected next (RFC 5961); a RST that is merely close is answered with where this side is:

`net/src/tcp.rs:1399-1406`
```rust
        if segment.has(RST) {
            if segment.sequence == expected {
                self.fail(if self.state == State::SynReceived { Failure::Refused } else { Failure::Reset });
            } else {
                self.acknowledgment_owed = true;
            }
            return;
        }
```

**The simulated network.** The test that matters most runs two connections through a network that loses, doubles and delays segments, using a seeded random number generator (`Dice`) so that any failure can be replayed:

`net/src/tcp.rs:2778-2787`
```rust
            for (to_b, sent) in outgoing {
                if dice.roll(100) < lost {
                    continue;
                }
                let late = if dice.roll(10) == 0 { 10 * dice.roll(8) } else { 0 };
                if dice.roll(25) == 0 {
                    wire.push((now + 10 + late + 20, to_b, sent.clone()));
                }
                wire.push((now + 10 + late, to_b, sent));
            }
```

`everything_arrives_once_and_in_order_over_a_network_that_loses_doubles_and_delays` (`net/src/tcp.rs:2409-2437`) sends 60000 and 45000 bytes both ways with 0, 5, 10 and 25 segments in a hundred lost, over many seeds, including tiny buffers whose windows shut and open all the time. Simulated time costs nothing, so "an hour of simulated time" runs in milliseconds.

The **stack** keeps up to 256 connections for the machine (`TCP_CONNECTIONS`; 64 before K203) and 64 listened ports (`TCP_LISTENERS`; 16 before), finds a segment's connection by its four numbers (both ports, the other address), makes a new connection when a SYN comes for a listened port (if fewer than `TCP_BACKLOG` = 16 are waiting there), and answers everything else with a RST made so that its sender believes it. A RST itself is never answered: two machines could say "no" to each other for ever (`Shard::receive` in net/src/stack.rs). A connection from this machine to a port of its own that is listened on is refused at once (ENOBUFS) when the other end would find no place, and a SYN from this machine itself that finds none is answered with a RST; before K203 such a SYN was dropped and the program waited out its tries, 31 seconds.

Since K203's first steps (entry k203-split-1) the stack is split in three, still served by one thread: `Tables` (interfaces, routes, routers, filter, offloads, IPv6's addresses: read-mostly, published as an `Arc`, changed only by the control path), `Neighbours` (ARP's and Neighbour Discovery's answers and the frames held for them), and `Shard`s, each owning its connections, their held-back acknowledgments, the frame being built for them and their counters. A connection is on the shard a keyed hash of its ends picks (`shard_of`: BLAKE2s with the stack's secret, so nobody outside can aim at one shard) from its first segment to its last; frames to this machine itself go on the queue of the shard of the connection they are for. The service uses one shard; `Stack::with_shards` makes up to `SHARDS_MAX` = 4, sharing the 256 places out, for the later steps (docs/design/net-per-connection.md on design-j78-k203-1).

Since K203 step 3 (entry k203-threads-1) the service has two threads: a **control thread** and a **shard thread**. The control thread keeps the cards, the requests, the UDP sockets, ARP and Neighbour Discovery, DHCP, the routes and the listeners. The shard thread keeps the connections: their streams to their programs, their rings, their clocks, and handing new ones to the listeners. The control thread splits its shard off (`Stack::split`) once DHCP has answered, and the shard thread serves it on a port of its own.
- **A TCP segment from a card** is checked by nobody on the control thread. Its ends are hashed (`away`) and the frame goes onto that shard's queue whole, with a doorbell (`Wire::wake`, a channel message that is sent once until it is heard). The shard thread takes its queue in batches (`serve`) and does the checksum and the connection's work. An ICMP error about a TCP segment goes the same way, and so do the two things only the control path learns: an address that never answered (`GaveUp`) and a port no longer listened on (`Unlisten`). A frame from this machine to itself goes onto the queue of the shard it is for.
- **What the threads share** is in `Common` (net/src/stack.rs): `Neighbours` behind a reader-writer lock (every send reads it; only a learned or forgotten address writes), the loopback queues, the listened ports, the ports in use, each shard's load, the published tables with a generation number, each shard's published counters, and the IPv4 identification counter (an atomic). The locks are spin locks of the crate's own (`net::sync`), which give the CPU away (`taaj::yield_now`) while they wait. None is held while a frame goes to the card, and none is taken inside another, so they cannot deadlock.
- **A frame waiting for an address** goes onto that address's wait list, whichever thread sent it. One question is asked. The answer, which the control thread takes, sends every frame on the list in the order they were held.
- **The tables** change only on the control thread. Every change is published (`TablesMut`), and a shard thread takes the new one at the start of its next turn (`refresh`).
- **A connection from a program**: the control thread picks the port and sets it aside in one step (`claim_tcp_port`), then gives the order to the shard thread, which makes the connection and answers the program. Since net-fast-4 a program asks a shard thread straight instead (below), and that thread picks the port the same way.
- `netinfo` says the shards and each one's connections (INFO's answer has them after its `Info`). With one shard thread the service uses up to two CPUs. `TAAJ_NET_SHARDS` at build time spreads the connections over 2 to 4 shard threads (step 4). It stays at one: with four, a loopback connection's two ends are usually on two threads, every segment crosses between them through a queue and a doorbell, and loopback was slower in total and per connection. That failed step 4's measured gate (entry k203-threads-1 has the numbers).

### Why this way

From entry 064:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where TCP lives | One `Connection` in the `net` crate, handed segments and time, with `poll` for output | Inside the service: untestable without a machine. The host tests found the worst bug of the entry in a simulation no boot would have reproduced |
| Out-of-order segments | Kept, up to four pieces | Dropped (the first version): one loss then cost everything after it, and with backoff a lossy simulation took longer than an hour |
| Congestion window | Slow start and halving, roughly Reno | None: worked on a perfect network, turned every loss into a burst of losses on the lossy one |
| First numbers | A mixing function of the ends, a secret and the clock | A counter: anyone could guess the next one and cut connections off (made a keyed BLAKE2s in entry 280, see below) |
| TimeWait | Ten seconds | Two minutes, as RFC 9293 asks: matters on the Internet; here it would only hold ports |

The bug that shaped the design (entry 064): with 10% loss one seed never finished. Three things together caused it: segments after a gap were dropped, so one loss meant resending everything after it; the doubled wait was stored as the wait itself, so an acknowledgment did not bring it back down; and with no congestion window each resend was a burst that lost part of itself again. The fixes were the three mechanisms above: `ahead`, a separate `backoff` reset by any acknowledgment, and the congestion window.

### See it work

Host, about a second: `cd net && cargo test tcp`. The lossy simulation is `everything_arrives_once_and_in_order_over_a_network_that_loses_doubles_and_delays`.

TheTaaJ: `make tcp64-test` and `make aarch64-tcp-test` (a few minutes each) boot with QEMU's user network, whose TCP (slirp) is not TheTaaJ's. Among many checks the host must report `host: ok: 5 checks; 3 connections from the machine served, 300029 bytes`, and the log must show `tcpsend: 300000 bytes back, sum ...` with the same sum as was sent, and `tcpecho: 1000000 bytes echoed to 10.0.2.2:...`.

By hand (entry 064's testing note): start `nc -l 127.0.0.1 5009` on the host, then in `make run64` type `tcpsend 10.0.2.2 5009 hello from taaj`; you should see `tcpsend: connected to 10.0.2.2:5009 from port 49152` and `nc` prints the line.

### Read more

- [064 Connections](../docs/journal/064-connections.md)

## The network service: sockets are channels

### The idea

Programs reach the network through **sockets**: an endpoint a program owns, with a port. In a monolithic kernel a socket is a kernel object found by a number (a file descriptor). In a microkernel the stack is a server process, and the question is how a program names "its" socket to that server, and what happens when the program dies.

### An analogy

A socket here is a private telephone line between the program and the network desk. Whatever the program says on it is "send this"; whatever the desk says is "this arrived". If the program hangs up, or dies, the line goes dead and the desk knows at once to free the port. Where it stops: a phone line is symmetric; this one carries different messages each way (data out, data in, and "it failed" only towards the program).

### How TheTaaJ does it

The service is `user/src/bin/net.rs`. It owns the card's frames of three kinds (IPv4, ARP, IPv6), runs the `Stack`, and serves requests from `abi::net` (described in `idl/net.idl`). A program asking for a UDP port (`UdpBind`) or a connection (`TcpConnect`, `TcpListen`) hands over one end of a **channel** with the request, and from then on that channel *is* the socket.

On a connection's channel, each message starts with one byte saying what it is:

`kernel/abi/src/lib.rs:9140-9152`
```rust
    /// `[STREAM_DATA, bytes...]`: the next bytes of the stream. From a
    /// program: to be sent. To a program: what arrived.
    pub const STREAM_DATA: u8 = 1;
    /// `[STREAM_END]`: no more will come this way. From a program: it
    /// has no more to send (the other direction stays open). To a
    /// program: the other side has no more to send.
    pub const STREAM_END: u8 = 2;
    /// `[STREAM_FAILED, status]`, to a program only, and the last
    /// message there will be: the connection ended, and not by both
    /// sides saying so.
    pub const STREAM_FAILED: u8 = 3;
    /// The most bytes in one STREAM_DATA message.
    pub const STREAM_DATA_MAX: usize = super::MESSAGE_MAX as usize - 1;
```

**Back-pressure in both directions.** Neither the network nor the program may make the service keep unlimited bytes. The service - the thread of the shard that has the connection (K203) - only *waits on* a stream's channel while the connection has room for a whole message, or while it is being made (to hear its program go):

`user/src/bin/net.rs:1942-1963`
```rust
    /// What to wait on: its streams (as `Service::watched` says of the
    /// rest), and its doorbell.
    fn watched(&self, wanted: &mut alloc::vec::Vec<(u64, Handle)>) {
        let streams = self.streams.iter().enumerate().filter_map(|(n, stream)| {
            let stream = stream.as_ref()?;
            let room = self.stack.tcp(n).map_or(0, |connection| connection.writable());
            let watched = match stream.ringed {
                // Its answer, then its doorbells and its going - never
                // its bytes, which are in the ring (K210). Once it has
                // gone, nothing: the channel is closed.
                Ringed::Offered => true,
                Ringed::Yes => self.rings[n].as_ref().is_some_and(|rings| !rings.gone),
                Ringed::No => stream.shut || room >= protocol::STREAM_DATA_MAX,
            };
            // A connection being made: its channel watched too, for its
            // program's going (k203-threads-2's review: unwatched, a
            // connect given up held its place until the SYN's 31 s of
            // tries were over). Nothing is taken from it until it is made
            // (`stream`).
            (stream.connecting.is_some() || watched).then_some((stream.channel, Watched::Stream(n)))
        });
        wanted.extend(streams.map(|(handle, what)| (what.key(), handle)));
        // ...
```

(A stream whose bytes go through rings, since K210, is held back by its rings instead: see "A stream's bytes through shared rings" below.)

So when the network is slow, the program's messages pile up in its channel, the channel fills, and the program's `send` says "full" and waits. The other way: when the program does not read, the service stops taking bytes out of the connection, the connection's receive buffer fills, the window it offers shrinks to zero, and the *machine across the network* stops sending. The program's slowness travels all the way back. Entry 064 says it plainly: back-pressure through a chain of queues works by *not reading*.

The `?` inside the closures is the "try" operator on `Option`: if the value is `None`, the closure returns `None` at once. Iterator adapters (`enumerate`, `filter_map`, `map`) build the list lazily without a loop written by hand.

When a program goes away, its channel closes, the service sees an error on receive, and the connection is closed in order by the stack alone:

`user/src/bin/net.rs:2061-2068`
```rust
            // The program has gone: what it wrote is still sent, and
            // the connection closed in order - by the stack alone.
            Err(_) => {
                let _ = taaj::close(stream.channel);
                self.streams[n] = None;
                self.rings[n] = None;
                self.stack.tcp_close(n, now * MS_PER_TICK, &mut wire);
            }
```

Since entry 278 (K55) the service waits on one **port** (a kernel object that gathers readiness from many channels, chapter [07-ipc-and-capabilities](07-ipc-and-capabilities.md)) with a key per socket, instead of one `object_wait` over at most 256 handles (entry 064 started with 32). Each turn it brings the port's bindings up to date with what it wants to wait on (`Bindings::update`, `user/src/bin/net.rs:181-193`).

The Rust programs use `taaj::net` (`user/src/net.rs`): `Net::find`, `tcp_connect`, `tcp_listen`, `udp_bind`, `TcpStream` (`read_until`, `write`, `shutdown`), `TcpListener` (`accept_until`). `TcpStream` closes its channel in `Drop`, the function Rust calls when a value goes out of scope, so a program cannot forget it on any path.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A socket | A channel, both ways | A port number in every request: anyone could send from anyone's port, and a dead program's ports would stay taken (063) |
| A connection to its program | A channel with three kinds of message | Shared memory rings: faster, but every program would need memory set up with the service (064; still open as K210, entry 312) |
| Back-pressure | Stop watching a channel while the connection has no room; stop reading from the connection while the program's channel is full | Buffering in the service: unlimited memory for a program that never reads (064) |
| Accepting | The program says "one more" on the listener; connections wait in the service until then | Handing every connection over at once: a busy program would get connections it cannot serve (064) |

### See it work

`make tcp64-test` covers it; one planted fault in entry 064 (taking a program's message without room) made the 1 MB echo come back corrupted, which is the rule doing its work.

### Read more

- [063 On the network](../docs/journal/063-on-the-network.md)
- [064 Connections](../docs/journal/064-connections.md)
- [278 Loopback, UDP and non-blocking sockets from C, poll on sockets, more sockets](../docs/journal/278-net-1.md)

## The web server httpd and its HTTP parser

### The idea

**HTTP/1.1** (RFC 9110, RFC 9112) is text over a TCP connection. The client writes a **request**: a request line (method, target, version), header lines (`Name: value`), and an empty line. The server answers in the same shape, a **status line**, headers, an empty line, then the **body**:

```
GET /index.html HTTP/1.1\r\n          request line: method, target, version
Host: 127.0.0.1:8080\r\n              headers: name, colon, value
User-Agent: curl/8.5.0\r\n
\r\n                                  empty line: the head is over

HTTP/1.1 200 OK\r\n
Server: TheTaaJ\r\n
Content-Type: text/html; charset=utf-8\r\n      what the bytes are
Content-Length: 1974\r\n                        how many follow
Connection: close\r\n                           and then the connection ends
\r\n
<!doctype html>...                              1974 bytes
```

`Content-Length` tells the client where the body ends. `Content-Type` tells a browser whether to show the bytes, use them as a style sheet, or offer to save them. **Keep-alive** keeps the connection for further requests, saving a handshake per file.

The oldest web-server bug is **directory traversal**: a target like `/../secret` (or `%2e%2e`, the same written in hex, since `%xx` is a byte in **percent-encoding**) that leads out of the site's directory. The defence must *decode first, then check*: checking first lets `%2e%2e` pass as harmless text and become `..` afterwards.

### An analogy

The server is a librarian behind a counter. A request slip says which shelf and book. The librarian reads the whole slip first (the head), refuses slips in a foreign script or with a shelf name like "the room behind me", and only then fetches the book, page by page through a hatch. Where it stops: a librarian can see the reader; the server only sees bytes, and must assume any slip may be crafted to trick it.

### How TheTaaJ does it

Everything about HTTP that can be decided without a connection or a disk is in `net/src/http.rs`, sans-I/O like TCP: `head_length`, `parse`, `path`, `content_type`, `response_head`. The request **borrows** from the bytes it was read from:

`net/src/http.rs:102-114`
```rust
/// A request, read: its parts point into the bytes it was read from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Request<'a> {
    pub method: Method,
    /// As sent: the method's name.
    pub method_name: &'a str,
    /// What is asked for: "/index.html?x=1", as sent.
    pub target: &'a str,
    /// 0 for HTTP/1.0, 1 for HTTP/1.1.
    pub minor: u8,
    /// Everything after the request line, up to the empty line.
    headers: &'a str,
}
```

Parsing allocates nothing; the compiler checks that no `Request` outlives its buffer. `parse` returns `Result<Request<'_>, Status>`: the error *is* the status to answer with.

`net/src/http.rs:159-183`
```rust
pub fn parse(head: &[u8]) -> Result<Request<'_>, Status> {
    // Only ASCII is allowed in a head; anything else is no request.
    let text = core::str::from_utf8(head).map_err(|_| Status::BadRequest)?;
    if !text.is_ascii() {
        return Err(Status::BadRequest);
    }
    // Empty lines before the request line are to be skipped (a client
    // may send one after the body of an earlier request).
    let text = text.trim_start_matches(['\r', '\n']);
    let (line, headers) = text.split_once('\n').ok_or(Status::BadRequest)?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    // Exactly three parts, one space between each.
    let mut parts = line.split(' ');
    let (Some(method_name), Some(target), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(Status::BadRequest);
    };
    if !is_token(method_name) || target.is_empty() || target.bytes().any(|byte| byte.is_ascii_control()) {
        return Err(Status::BadRequest);
    }
    let minor = match version {
        "HTTP/1.1" => 1,
        "HTTP/1.0" => 0,
        _ if version.starts_with("HTTP/") => return Err(Status::VersionNotSupported),
        _ => return Err(Status::BadRequest),
    };
```

The `?` after `map_err(...)` converts the UTF-8 error into a `Status` and returns it early. The rest of `parse` (lines 182-204) refuses a header line that starts with a space (old "folding", which two programs can read differently), turns unknown methods into `501`, and requires `Host` for HTTP/1.1.

The path check, with decoding first:

`net/src/http.rs:223-254`
```rust
pub fn path(target: &str) -> Result<String, Status> {
    // The absolute form ("http://host/path") is allowed by HTTP/1.1, and
    // the server must take it: the host is left off.
    let target = match target.strip_prefix("http://") {
        Some(rest) => rest.find('/').map_or("/", |at| &rest[at..]),
        None => target,
    };
    let target = target.split(['?', '#']).next().unwrap_or("");
    let rest = target.strip_prefix('/').ok_or(Status::BadRequest)?;
    let mut bytes = Vec::with_capacity(rest.len());
    let mut iter = rest.bytes();
    while let Some(byte) = iter.next() {
        if byte == b'%' {
            let (Some(high), Some(low)) = (iter.next().and_then(hex), iter.next().and_then(hex)) else {
                return Err(Status::BadRequest);
            };
            bytes.push(high << 4 | low);
        } else {
            bytes.push(byte);
        }
    }
    let path = String::from_utf8(bytes).map_err(|_| Status::BadRequest)?;
    if path.contains(['\0', '\\']) || path.bytes().any(|byte| byte.is_ascii_control()) {
        return Err(Status::BadRequest);
    }
    // A slash at the end means "the directory": the parts before it.
    let parts = path.strip_suffix('/').unwrap_or(&path);
    if !parts.is_empty() && parts.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
        return Err(Status::Forbidden);
    }
    Ok(String::from(parts))
}
```

| Target | Result |
|---|---|
| `/index.html` | `index.html` |
| `/about/` | `about` (a directory: its `index.html`) |
| `/a%20file.txt` | `a file.txt` |
| `/../welcome`, `/%2e%2e/welcome` | 403 |
| `//index.html`, `/./index.html` | 403 |
| `/a%00b`, `/a%5c..%5cb` | 400 |

The program `user/src/bin/httpd.rs` is the loop around the parser. For each connection: read the head into an 8 KiB buffer until `head_length` finds the empty line (a full buffer is `431`; the whole head must arrive within 10 s, one deadline for all of it, so a client sending a byte every nine seconds cannot hold the server); parse; refuse anything but GET and HEAD with `405` and `Allow: GET, HEAD`; find the file (a directory means its `index.html`); write the head and then the file a message at a time, so a 1 MiB file costs no more memory than a small one.

Closing is part of the answer. If a connection is closed while the client's bytes are still unread in it, TCP sends a reset instead of a FIN, and a reset can make the client's TCP throw away the answer it has not read yet. So `finish` reads and discards for up to 2 s first (a **linger**):

`user/src/bin/httpd.rs:233-242`
```rust
/// No more to write; reads what the client still sends, for a while,
/// so that the close that follows is a quiet one.
fn finish(stream: &mut TcpStream) {
    if stream.shutdown().is_err() {
        return;
    }
    let deadline = taaj::ticks() + LINGER;
    let mut rest = [0u8; 512];
    while let Ok(Some(1..)) = stream.read_until(&mut rest, deadline) {}
}
```

`Ok(Some(1..))` is a pattern with a *range*: it matches a read of one byte or more.

**More than one client (K38, entry 310).** httpd started out serving one connection at a time with one request each. Now each connection has a thread of its own, up to 8 (`WORKERS`), and keeps the connection for request after request while the client wants (`Request::keep_alive`), ending after 5 s of quiet or 100 requests:

`user/src/bin/httpd.rs:297-320`
```rust
    for _ in 0..count {
        while busy.load(Ordering::Acquire) >= WORKERS {
            taaj::sleep(1);
        }
        let stream = match listener.accept_until(u64::MAX) {
            Ok(Some(stream)) => stream,
            Ok(None) => continue,
            Err(_) => {
                eprintln!("httpd: the network service stopped");
                return 1;
            }
        };
        busy.fetch_add(1, Ordering::AcqRel);
        let (files, site, busy_too) = (Arc::clone(&files), Arc::clone(&site), Arc::clone(&busy));
        match taaj::thread::spawn(move || {
            serve_connection(stream, &files, &site);
            busy_too.fetch_sub(1, Ordering::AcqRel);
        }) {
            Ok(worker) => workers.push(worker),
            Err(_) => {
                busy.fetch_sub(1, Ordering::AcqRel);
                eprintln!("httpd: no thread for a connection");
            }
        }
```

Rust notes: `Arc` is a reference-counted pointer that several threads may share; `Arc::clone` makes another handle to the same value, not a copy of it. `AtomicUsize` is a number threads can change safely without a lock. `move ||` makes the closure take ownership of `stream` and the `Arc`s, so the new thread owns them. The keep-alive rule itself:

`net/src/http.rs:120-123`
```rust
    pub fn keep_alive(&self) -> bool {
        let said = |word: &str| self.header("connection").is_some_and(|value| value.split(',').any(|token| token.trim().eq_ignore_ascii_case(word)));
        if self.minor >= 1 { !said("close") } else { said("keep-alive") }
    }
```

**Least privilege.** httpd is given the network and the file service's *reading* channel only, so whatever bug there is in its request handling, a request cannot change the disk. In entry 065 this was a list in the shell (`WEB_PROGRAMS`); today it is the program's manifest:

`user/manifests/httpd.manifest:1-8`
```
# httpd: a web server: the network (as "net.admin", K56: port 80), and
# the files to read only - it gives files out and must never change one.
uses net from net.admin
uses files from files.look
uses tmp from tmp.look
uses mnt from mnt.look
uses dev
uses proc
```

**A bug found in VMware (entry 343).** Started after `cd bin`, httpd said `/www: no such file or directory`. `Files::resolve` gives a path without its leading `/` ("www"), and a slashless name given back to the file calls is read from the current directory: `/bin/www`. Every test had started httpd at the root, where the two are the same. The fix keeps the site as a whole path:

`user/src/bin/httpd.rs:262-268`
```rust
    // The site's directory as a whole path from the root, so a name from
    // a request is put after it and nothing else. With its '/' in front
    // (path::display): `resolve` gives "www" for /www, and "www" given
    // back to the file calls is a name in the directory httpd was
    // started in - after `cd bin`, /bin/www, "no such file or
    // directory" (found in VMware, 2026-12-04).
    let site = path::display(&files.resolve(arguments.get(1).map_or("/www", |text| text.as_str())));
```

`http-test.sh` now types `cd bin` before starting httpd, and fails on the old code.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where HTTP lives | A module of `net`, sans-I/O | Inside `httpd`: untestable without booting (065) |
| The request time limit | 10 s for the whole head | Per read: a client sending one byte every few seconds would never time out (065) |
| A directory | Its `index.html` | A generated listing: shows what was never meant to be linked (065) |
| Unknown methods | 501; known ones not done here 405 | Everything 400: hides whether the client erred or asked for something not done (065) |
| Files | The reading channel only | The full channel: a request-handling bug could change the disk (065) |
| Several at once | A thread per connection, 8 | One thread taking connections in turns: every read would have to be one that cannot wait (310) |
| A connection's end | 5 s quiet, 100 requests, the client's word | Kept for ever: one client could hold all eight threads (310) |

### See it work

`make http64-test` and `make aarch64-http-test` (a few minutes) type `httpd 0`, `httpd 80 nosuch`, `httpd 80 welcome`, then `cd bin` and `httpd 80 /www 22`, while `http-host.py` on the host makes 22 connections, most with `curl`. The host must report `host: ok: 19 checks`, and the log must show, among others, `httpd: serving /www on port 80`, `httpd: 10.0.2.2 "GET /big.bin" 200 1048576 bytes`, `httpd: 10.0.2.2 "GET /../welcome" 403`, `httpd: 10.0.2.2 "-" 408` and `httpd: 10.0.2.2 sent no request`.

By hand (from `docs/using-taaj.md`):

```
make run64 RUN_NET="-netdev user,id=n0,hostfwd=tcp::8080-:80 -device virtio-net-pci,netdev=n0"
```

Type `httpd` at TheTaaJ's prompt, then open `http://localhost:8080` on the host, or `curl -i http://127.0.0.1:8080/`: `HTTP/1.1 200 OK`, `Server: TheTaaJ`, and the page. To send a `..` to the server, curl needs `--path-as-is`; without it curl removes the `..` itself (entry 065).

Host: `cd net && cargo test http`.

### Read more

- [065 A page from TheTaaJ](../docs/journal/065-a-page-from-taaj.md)
- [310 The link noticed, a web server for more than one at a time, and a routing table](../docs/journal/310-net-5.md)
- [343 httpd and fileman, started in another directory](../docs/journal/343-whole-paths.md)

## Loopback, UDP and non-blocking sockets from C, and poll on sockets

### The idea

- **Loopback**: a machine must be able to reach itself. `127.0.0.0/8` (usually `127.0.0.1`, "localhost") and the machine's own addresses are delivered back in, without touching the card.
- The **Berkeley socket API** (1983) is how almost all network code in C is written: `socket`, `bind`, `connect`, `listen`, `accept`, `send`/`recv`, `sendto`/`recvfrom` for datagrams (`SOCK_DGRAM`), streams being `SOCK_STREAM`.
- A **non-blocking** socket never waits: a call that would wait fails with `EAGAIN` instead. A program serving many sockets then asks `poll` (or `select`) which sockets are **readable** (data or a connection waiting) or **writable** (room to send), and waits on all of them at once.

### An analogy

Non-blocking calls are like checking a row of letterboxes without standing in front of any one of them; `poll` is asking the concierge to ring you when any box has post. The analogy stops at timing: the concierge here answers "ready" from a snapshot, and by the time you look, the state may have changed, which is why a non-blocking read can still say `EAGAIN`.

### How TheTaaJ does it

**Loopback** is a route of its own inside the stack (entry 278, K33). A frame for this machine is not given to the card but queued and received back as if it came from the card:

`net/src/stack.rs:3333-3351`
```rust
        let next_hop = match route {
            // To this machine itself (K33): not to the card, but back in.
            Route::Local => {
                frame.out[..6].copy_from_slice(&mac);
                let mut copy = self.common.looped.buffer(queue);
                copy.extend_from_slice(&frame.out[..length]);
                if let Some(hint) = hint {
                    hint.finish(&mut copy);
                }
                // On the queue of the shard whose connection it is for
                // (`queue`), or the control path's (K203) - and its thread
                // woken, if another's (step 3).
                if !self.common.looped.push(queue, copy, unsummed) {
                    counters.undelivered += 1;
                    return Sent::NoRoom;
                }
                wire.wake(queue);
                return Sent::Sent;
            }
```

A packet to `127.x` comes *from* `127.0.0.1`, so the answer goes to the address that was asked and TCP recognises its replies:

`net/src/stack.rs:1255-1266`
```rust
    fn source_for4(&self, to: Ipv4, pinned: Option<usize>) -> Ipv4 {
        if to.0[0] == 127 {
            return LOOPBACK;
        }
        if self.is_mine(to) {
            return to;
        }
        match self.route4(to, pinned) {
            Route::Via(on, _) | Route::Everyone(on) => self.interfaces[on].address,
            _ => self.interfaces[0].address,
        }
    }
```

**C sockets** (`libc/src/sockets.rs`) are a thin layer in front of `taaj::net`: a socket is a descriptor in the same table as files, so `read`, `write` and `close` work on it. A socket is one of four things:

`libc/src/sockets.rs:76-82`
```rust
#[allow(clippy::large_enum_variant)]
pub enum Is {
    Fresh { port: u16, datagram: bool },
    Connected { stream: TcpStream, shut: bool },
    Listening(TcpListener),
    Datagram { socket: UdpSocket, peer: Option<(Ip, u16)> },
}
```

A Rust `enum` is a type whose value is exactly one of its variants, each with its own data; a `match` must handle every variant. The network service's reasons become Linux's `errno` numbers, so the same C source compiles and behaves the same on Linux:

`libc/src/sockets.rs:85-104`
```rust
fn reason(error: NetError) -> c_int {
    use abi::net as status;
    match error {
        NetError::Refused(status::REFUSED) => ECONNREFUSED,
        NetError::Refused(status::RESET) => ECONNRESET,
        NetError::Refused(status::TIMED_OUT) => ETIMEDOUT,
        NetError::Refused(status::UNREACHABLE) => EHOSTUNREACH,
        NetError::Refused(status::NO_ROUTE) => ENETUNREACH,
        NetError::Refused(status::IN_USE) => EADDRINUSE,
        // A port below 1024 without "net.admin" (K56): as on Unix.
        NetError::Refused(status::NOT_ALLOWED) => EACCES,
        NetError::Refused(status::NO_ROOM) => ENOBUFS,
        NetError::Refused(_) => EIO,
        NetError::Unreachable(Error::TimedOut) => ETIMEDOUT,
        // The network service is not there, or went away - and with it
        // every connection (K59): its sockets and listeners come back.
        NetError::Unreachable(Error::PeerClosed) => ENETDOWN,
        NetError::Unreachable(_) => EIO,
    }
}
```

Non-blocking comes from `SOCK_NONBLOCK` in `socket`'s type, `fcntl`'s `O_NONBLOCK`, or `MSG_DONTWAIT` for one call.

**poll on sockets (K49).** Before entry 278, libc's `poll` called every socket always ready; a program that polled a socket was told to read and then waited in the read. Now each socket says what it is and, if neither readable nor writable, which channel to wait on and for what:

`libc/src/sockets.rs:215-236`
```rust
    pub fn ready(&mut self) -> Readiness {
        let none = Readiness { readable: false, writable: false, hung_up: false, wait_on: None };
        match &mut self.is {
            Is::Connected { stream, shut } => {
                let readable = stream.readable();
                let writable = !*shut && stream.writable();
                let wait_on = if !readable {
                    Some([stream.channel(), abi::wait::READY])
                } else if !writable && !*shut {
                    // Room on the channel, or (K210) the service's
                    // doorbell saying there is room in the ring.
                    Some([stream.channel(), stream.write_wait()])
                } else {
                    None
                };
                Readiness { readable, writable, hung_up: false, wait_on }
            }
            Is::Listening(listener) => match listener.acceptable() {
                Ok(true) => Readiness { readable: true, ..none },
                Ok(false) => Readiness { wait_on: Some([listener.channel(), abi::wait::READY]), ..none },
                Err(_) => Readiness { hung_up: true, ..none },
            },
```

`Readiness { readable: true, ..none }` is *struct update syntax*: take every field not named from `none`. For a listener, `acceptable` first asks the service for one connection, then waits on the channel; the alternative (a message from the service at every connection) would tell listeners of connections nobody asked for.

**More sockets (K55).** With the port described above, the limits went from 16 TCP connections, 4 listeners and 10 UDP sockets to 64, 16 and 64.

### Why this way

From entry 278:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Loopback where | In the stack: a route of its own, frames queued and received back | In the service, before the stack: TCP's handshake and timers are the stack's and must see the packets |
| The source of a packet to 127.x | 127.0.0.1 | This machine's address: the answer would come from another address than the one asked, and TCP would not take it |
| Non-blocking connect | Not yet: it waits | `EINPROGRESS`: a protocol change with the service |
| A listener in poll | Ask the service for one connection, then wait on the channel | A message from the service at every connection |

### See it work

`cnet self` (a C program, `libc/programs/cnet.c`), typed in `make tcp64-test`: UDP and TCP to `127.0.0.1`, `EAGAIN` from `MSG_DONTWAIT` and `O_NONBLOCK`, poll for a datagram, a connection, bytes and room, and 24 datagram sockets with 12 connections at once. The test requires `cnet: self: N checks, all passed`. The same source passes on Linux (entry 278).

By hand: `make run64`, then type `cnet self`.

Host: `cd net && cargo test this_machine_reaches_itself`.

### Read more

- [278 Loopback, UDP and non-blocking sockets from C, poll on sockets, more sockets](../docs/journal/278-net-1.md)
- Chapter [12-the-c-library](12-the-c-library.md) for the descriptor table and `poll`.

## DHCP, DNS, and the network measured

### The idea

- **DHCP** (RFC 2131) gives a machine its address. A machine with no address broadcasts a **DISCOVER** from `0.0.0.0` (UDP port 68 to 67); a server **OFFER**s an address; the client **REQUEST**s it; the server **ACK**s with the network's mask, router, name server and the **lease** (how long it is yours). The **transaction id** (`xid`) ties the answers to the question.
- **DNS** (RFC 1035) turns a name into addresses. A query names the question (a name and a record type: **A** for an IPv4 address); the answer holds records, and a name may be an alias (**CNAME**) of another. Names in a message are labels (length, bytes), and to save space a later name may be a **pointer** to an earlier one.
- A **benchmark** measures throughput and latency; it must be taken *before* an optimisation, so the change can be judged against it.

### An analogy

DHCP is arriving at a hotel without a room: you shout at the lobby "is there a room for me?", the clerk offers 214, you say "I take 214", and the clerk hands the key with the checkout date. DNS is a phone directory you ask by telephone. Where it stops: a hotel clerk sees your face; on a network anyone on the wire can shout an offer first, which is why the `xid` must be random (entry 280).

### How TheTaaJ does it

The messages are bytes in `net/src/dhcp.rs` and `net/src/dns.rs`, tested on the host. The network service asks DHCP before its main loop, on each card:

`user/src/bin/net.rs` (`Service::ask_dhcp`)
```rust
    fn ask_dhcp(&mut self, card: &Cards, on: usize, frames: &mut Frames) -> Option<(dhcp::Lease, u64)> {
        let mac = self.stack.interfaces().get(on)?.mac;
        // Random (K29), so that another machine cannot answer first with
        // a lease of its own; else the clock and the card.
        let mut random = [0u8; 4];
        let xid = match taaj::random(&mut random) {
            Ok(()) => u32::from_le_bytes(random),
            Err(_) => (taaj::ticks() as u32).wrapping_mul(0x9E37_79B9) ^ u32::from_le_bytes([mac[2], mac[3], mac[4], mac[5]]),
        };
```

It sends a DISCOVER up to three times, half a second apart, and REQUESTs the first offer. With no answer in 1.5 s it takes the fixed address that QEMU's network gives (`10.0.2.15/24`, router `10.0.2.2`). The client sets BOOTP's broadcast flag, because a card with no address cannot take a reply sent to the address being offered:

`net/src/dhcp.rs` (`discover`)
```rust
pub fn discover(out: &mut [u8], mac: [u8; 6], xid: u32) -> usize {
    let at = header(out, mac, xid, Ipv4::NONE);
    let at = option(out, at, MESSAGE_TYPE, &[DISCOVER]);
    let at = option(out, at, PARAMETERS, &ASKED);
    end(out, at)
}
```

**Keeping the lease (dhcp-renew-1).** A lease is for so many seconds; after that the address is no longer this machine's, and another may be given it. `net::dhcp::Client` is RFC 2131's client state machine, by a clock the service gives it (milliseconds), with no cards or sockets, so every move is tested on the host with a fake clock:

| State | Sends | Until |
|---|---|---|
| BOUND | nothing | T1: the server's option 58, else half the lease |
| RENEWING | a REQUEST from the address (`ciaddr`), to the server that gave it | T2: option 59, else seven eighths |
| REBINDING | the same REQUEST to everyone: any server may answer | the lease's end |
| INIT, SELECTING, REQUESTING | DISCOVER, then REQUEST, from 0.0.0.0 | an ACK |
| REBOOTING (the link came back, K32) | a REQUEST naming the address (option 50), to everyone | an ACK or NAK; silence keeps the lease |

Each REQUEST in RENEWING and REBINDING is sent again after half of what is left until T2 or the end, a minute at least (RFC 2131 4.4.5); DISCOVER and the other REQUESTs after 4, 8, 16, 32 and then 64 s, each give or take a second (4.1). An ACK's times count from when its REQUEST first went (4.4.1). A lease under 20 s is taken as 20 (dhcpcd's floor); `0xffffffff`, or an ACK with no lease time, is for ever.

At the end, or at a NAK, the service drops the address, the interface's network and router, and the name server, and starts discovery at once. An admin's router (K209) is kept for the next lease, but no packet goes by way of an interface with no address. When a renewal gives another address, or the address goes, the TCP connections on the old one end at once and their programs get `ADDRESS_GONE` (C's `ECONNABORTED`), as Windows and Android's `SOCK_DESTROY` do: each connection remembers its own address (`Slot::local`), and a count of address changes in the shared tables makes each shard's thread look (`Shard::addresses_gone`). UDP sockets are bound to ports, not addresses, and go on from the new one. The lease is kept in the service's hold (`dhcp.N`), so a service started again (K59) goes on with it where it was, and asks to keep it (INIT-REBOOT) without waiting for the answer. A T1 or T2 under 10 s is not taken: a server saying 0 would have the client asking again the moment each ACK came.

DNS's name reader follows pointers only backwards, so a loop of pointers (a classic way to make a parser spin) is refused, and a name longer than 255 bytes is no name (dns6-1):

`net/src/dns.rs:128-160`
```rust
fn name_at(message: &[u8], mut at: usize) -> Option<(Vec<u8>, usize)> {
    let mut name = Vec::new();
    let mut end = None;
    // Pointers may only point back: each one moves `at` lower, so a loop
    // of them ends; the count is a second guard.
    for _ in 0..128 {
        let length = *message.get(at)?;
        match length {
            0 => return Some((name, end.unwrap_or(at + 1))),
            l if l & 0xC0 == 0xC0 => {
                let target = usize::from(u16::from_be_bytes([l, *message.get(at + 1)?]) & 0x3FFF);
                end.get_or_insert(at + 2);
                if target >= at {
                    return None;
                }
                at = target;
            }
            l if l & 0xC0 == 0 => {
                let label = message.get(at + 1..at + 1 + usize::from(l))?;
                if !name.is_empty() {
                    name.push(b'.');
                }
                name.extend(label.iter().map(u8::to_ascii_lowercase));
                if name.len() > WIRE_NAME_MAX {
                    return None;
                }
                at += 1 + usize::from(l);
            }
            _ => return None,
        }
    }
    None
}
```

`message.get(at)?` returns `None` instead of panicking when `at` is past the end: every read of an untrusted message is bounds-checked this way.

The lookup itself is in `taaj::net` (so Rust programs have it too), and libc's `getaddrinfo` (`libc/src/netdb.rs`) calls it. Since dns6-1 it asks for the records of the family wanted - A, AAAA, or both:

`user/src/net.rs:547-552`
```rust
        let kinds: &[u16] = match family {
            Family::V4 => &[dns::TYPE_A],
            Family::V6 => &[dns::TYPE_AAAA],
            Family::Both if self.prefers_ipv6() => &[dns::TYPE_AAAA, dns::TYPE_A],
            Family::Both => &[dns::TYPE_A, dns::TYPE_AAAA],
        };
```

Each question goes out over UDP twice at most, two seconds each, with a random id; an answer cut short (TC, more than UDP's 512 bytes) is asked for once more over TCP, its length in two bytes before it (RFC 7766). The answer must be to the question asked - its id, its name, its type - and every length and pointer in it is checked against the message. The C side also reads the environment variable `TAAJ_NAMESERVER` (`ADDRESS` or `ADDRESS:PORT`).

**Which family first (dns6-1).** For AF_UNSPEC both are asked; IPv6's addresses come first only if this machine has a route for IPv6 - a router, and an address of its own beyond the wire (`Net::prefers_ipv6`), RFC 6724's simplest rule, as glibc's AI_ADDRCONFIG has it. A program that tries the addresses in order then does not try first an IPv6 address it cannot reach.

**Addresses to names (dns6-1).** `getnameinfo` asks `/etc/hosts` first (the network service reads it: `HOSTS_NAME`, the first name on the first line with the address), `localhost` for a loopback address, then a name server: a PTR question for the address's bytes backwards under `in-addr.arpa`, or its nibbles under `ip6.arpa`. With no name it gives the numbers, unless NI_NAMEREQD. POSIX's older `gethostbyname` and `gethostbyaddr` (IPv4, a static answer, `h_errno`) are the same lookups.

**`/etc/hosts` (hosts-1).** Before any name server, the names this machine knows itself: `/etc/hosts`, the file every Unix has - an address, then a name and its aliases, `#` to the end of a line a comment. `taaj::net::hosts` gives a name's addresses from it, IPv4 and IPv6, in the file's order; `localhost` is both loopbacks when the file does not name it, so it works with no file at all. Both `Net::resolve` and libc's `getaddrinfo` look there first, glibc's own order (files, then DNS). Most programs given the network are given nothing else - `cnet`, `ping`, `netbench` have no files at all - so the *network service* reads the file for them, through the read-only `files.look`, and answers `HOSTS` (`abi::net` 16) with the name's addresses; a program with no network service reads it itself, if it has the files. The file is looked at again (one STAT, its change stamp and size) at each lookup, and read again only when it changed: an edit counts at once, and an unchanged file costs one round trip to the file service. The parsing is in the `net` crate, tested on the host; a line that is not one - no address, a wrong one, no name - is skipped, and the rest of the file still counts:

`net/src/hosts.rs:45-54`
```rust
pub fn entries(text: &str) -> impl Iterator<Item = (Ip, core::str::SplitAsciiWhitespace<'_>)> {
    text.lines().filter_map(|line| {
        let line = line.split_once('#').map_or(line, |(before, _)| before);
        let mut words = line.split_ascii_whitespace();
        let address = Ip::parse(words.next()?)?;
        // At least one name.
        words.clone().next()?;
        Some((address, words))
    })
}
```

Every disk the build makes gets a default file with localhost's two lines (`tools/put-hosts.sh`, from `tools/hosts.default`), unless it has one already: a run disk keeps what was written in it.

**The benchmark (K53).** `netbench` (`user/src/bin/netbench.rs`) against `netbench-host.py` measures TCP out and in, connections per second, ping round-trip, and TCP through loopback. The first numbers (entry 279, KVM, QEMU's user network): virtio 31 MB/s out, 39 in; loopback 468 MB/s. Loopback being 12 to 20 times the card said the stack was not the limit: the copies and messages between the service, the driver and the card were. That led to offloads (K58) and shared rings (K54) below. The test checks that each number was *measured*, not how fast, because a floor fails on a busy host.

A benchmark's first finding was about the thing measured *against*: the e1000e's 11 connections a second looked like a driver bug, and a packet capture showed QEMU's slirp answering SYNs 500 ms late.

### Why this way

From entry 279:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where DHCP runs | In the service, before its loop | A program of its own: it would need the network before the network has an address |
| No server | The fixed address, after 1.5 s | Waiting: the machine on QEMU's socket network has no server and must still work |
| Renewing the lease (dhcp-renew-1) | RFC 2131's whole state machine, in the net crate by a clock it is given | In the service's loop alone: testable only by booting (`dhcp64-test` boots against a server of its own); a lease for ever: a real network's leases end |
| Where the lookup is | `taaj::net` (Rust), which libc calls | In libc only: Rust programs would need their own |
| Which name server | `TAAJ_NAMESERVER`, else DHCP's, else QEMU's | `/etc/resolv.conf`: no such file yet |
| Names the machine knows itself (hosts-1) | `/etc/hosts` before DNS, read by the network service (read-only) and again when its stamp moves; `localhost` built in | Each program reading it: most are not given the files; `/etc/nsswitch.conf` to choose the order: one order is all anyone here needs; reading the file once: an edit would not count until a restart |
| What the benchmark checks | That each number was measured | A floor on each: flaky on a busy host |

### See it work

TheTaaJ (`make run64`), from entry 279's testing note:

| Type | You should see |
|---|---|
| (the boot log) | `[net] the address is DHCP's, from 10.0.2.2, for 86400 s; the name server is 10.0.2.3` |
| `netinfo` | a `dns      10.0.2.3` line |
| `cnet resolve localhost` | `cnet: localhost is 127.0.0.1, port 80` |
| `append /etc/hosts 127.0.0.1 here.test`, then `cnet loop here.test` | `cnet: loop here.test: 127.0.0.1, 15 bytes across` |

`make tcp64-test` runs `cnet resolve` against `dns-host.py`, a name server on the host, and requires `cnet: taaj.test is 10.0.2.99, port 80`, `cnet: alias.taaj.test is 10.0.2.99, port 80` and `cnet: nowhere.taaj.test: no such name`; then a name the name server does not know, written into `/etc/hosts`, found at once and connected to (`cnet loop`). `make netbench64-test` requires lines like `netbench: TCP out, 16 MiB: N MB/s` and `netbench: ping, 50 of 56 bytes: median N us, worst N us`.

### Read more

- [279 DHCP, DNS, and the network measured](../docs/journal/279-net-2.md)
- dhcp-renew-1: the lease renewed, rebound, dropped at its end; `make dhcp64-test` with a DHCP server of 30 s leases (`kernel64/scripts/dhcp-wire.py`) ([the journal's list](../docs/journal/README.md))
- Entry 504, hosts-1: `/etc/hosts` and `localhost` before DNS ([the journal's list](../docs/journal/README.md))
- Entry 505, dns6-1: IPv6's addresses (AAAA), names of addresses (PTR, getnameinfo), DNS over TCP ([the journal's list](../docs/journal/README.md))

## Random initial sequence numbers, IP fragments and ICMP errors, and who may listen where

### The idea

- **Unguessable ISNs.** Whoever can guess a connection's sequence numbers can forge segments into it, for example a RST that cuts it off. RFC 6528 says: ISN = a keyed hash (with a secret key) of the two addresses and ports, plus a clock. Different for every pair of ends, moving with time, and not guessable without the key. The same applies to DHCP's `xid` and DNS's id: a forged answer with the right number is believed.
- **IP fragmentation.** A packet larger than the link's MTU can be cut into **fragments**, all with the same identification, each saying its **offset** (in 8-byte units) and whether **more fragments** follow. The receiver puts them back together (**reassembly**). Overlapping fragments are dangerous: two different answers for the same bytes is how firewalls are bypassed (RFC 5722).
- **ICMP errors** ("port unreachable", "host unreachable", "time exceeded") quote the start of the packet they are about, so the sender can tell which one. Since anyone can send one, a stack must decide what an error may change. RFC 5927: believe it only if the quoted TCP sequence number is one you sent and is not yet acknowledged. RFC 1122: an error does not end an established connection ("soft error").
- **Privileged ports.** On Unix, ports below 1024 can be bound only by privileged programs, so an ordinary program cannot pretend to be the web server. A **packet filter** drops packets by rules.

### An analogy

The keyed-hash ISN is like a cloakroom that numbers its tickets with a secret code rather than 1, 2, 3: a thief who sees your ticket cannot print the next person's. Where it stops: a cloakroom ticket is checked by a person; a TCP number is checked only by arithmetic, so it must be unguessable among four billion.

### How TheTaaJ does it

**K29.** The first number is a BLAKE2s (from the `crypto` crate, see [16-security](16-security.md)) keyed with a 32-byte secret, of the two addresses and ports, plus the clock in four-microsecond steps:

`net/src/stack.rs:2982-3001`
```rust
fn first_number(tables: &Tables, secret: &[u8; SECRET], local_port: u16, remote: Ip, remote_port: u16, now: u64) -> u32 {
    // The two addresses, of either kind, then the two ports.
    let mut ends = [0u8; 36];
    let mut at = 0;
    for address in [tables.source_for(remote, None), remote] {
        let bytes: &[u8] = match &address {
            Ip::V4(v4) => &v4.0,
            Ip::V6(v6) => &v6.0,
        };
        ends[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
    }
    ends[at..at + 2].copy_from_slice(&local_port.to_be_bytes());
    ends[at + 2..at + 4].copy_from_slice(&remote_port.to_be_bytes());
    let mut hash = [0u8; 4];
    // (Only fails for a key or an output of a size BLAKE2s has not.)
    let _ = crypto::blake2::blake2s(&mut hash, secret, &ends[..at + 4]);
    // One step every four microseconds, as the standard has it.
    u32::from_le_bytes(hash).wrapping_add((now as u32).wrapping_mul(250))
}
```

The secret comes from the kernel's random numbers when the service starts (`taaj::random`, chapter [16-security](16-security.md)); without them the service falls back to the clock and the card, and says so:

`user/src/bin/net.rs:2695-2773`
```rust
    let mut secret = [0u8; net::stack::SECRET];
    if taaj::random(&mut secret).is_err() {
        println!("[net] no random numbers from the kernel: connections' first numbers can be guessed");
        secret[..8].copy_from_slice(&taaj::ticks().to_le_bytes());
        secret[8..14].copy_from_slice(&mac);
    }
    service.stack.seed(secret);
```

**K34, fragments.** The stack keeps the pieces of up to 4 packets at once, each up to 16 KiB plus a UDP header, for 30 s. A complete packet goes back in through the loopback queue as if it came in one frame. Pieces that overlap drop the whole packet:

`net/src/stack.rs:2443-2451`
```rust
        let blocks = header.offset / 8..end.div_ceil(8);
        let wrong = end > WHOLE_MAX
            || whole.have[blocks.clone()].iter().any(|&have| have)
            || whole.length.is_some_and(|length| end > length || !header.more)
            || (!header.more && whole.have[end.div_ceil(8)..].iter().any(|&have| have));
        if wrong {
            self.wholes[n] = None;
            return Received::Dropped(Why::Fragment);
        }
```

`have` is one `bool` per 8-byte block; any block already present means an overlap. Sending, a UDP datagram too big for a frame goes in pieces of 1480 bytes, but never to everyone (broadcast), since that would fill every machine's memory. A datagram for a program is now up to 16 KiB.

**K34, ICMP errors.** The stack reads the quoted header and finds whom the error concerns. A UDP program is told through a message on its socket's channel, marked as coming from `255.255.255.255:0`, which no real datagram can (the stack drops packets from a broadcast source). A TCP connection being made ends only if the quoted number is one it sent:

`net/src/tcp.rs:845-852`
```rust
    pub fn icmp_error(&mut self, sequence: u32, refused: bool) -> bool {
        let sent = !before(sequence, self.unacknowledged) && before(sequence, self.highest);
        if !sent || self.state != State::SynSent {
            return false;
        }
        self.fail(if refused { Failure::Refused } else { Failure::Unreachable });
        true
    }
```

In C, a *connected* UDP socket's next receive then fails with `ECONNREFUSED`, as on Linux.

**K56, who may listen where.** The service has a second name, `net.admin`: the same requests on a second channel, but only through it may a program bind or listen below port 1024, or set the filter's rules. (A third, `net.ssh`, adds listening on TCP port 22 alone, for sshd.) The rule is in `net/src/ports.rs`, so that it is host-tested:

`net/src/ports.rs:36-44`
```rust
/// Whether a UDP socket may be bound to `asked` (0: any free one).
pub fn may_bind(asked: u16, asker: Asker) -> bool {
    asker == Asker::Admin || asked == 0 || asked >= PORTS_FOR_ALL
}

/// Whether a TCP listener may be made on `asked` (0: any free one).
pub fn may_listen(asked: u16, asker: Asker) -> bool {
    may_bind(asked, asker) || (asker == Asker::Ssh && asked == SSH_PORT)
}
```

The service cannot tell programs apart, but it can tell its two channels apart. Who gets which is decided where every "who may" is decided: a program's manifest says `uses net from net.admin` (httpd, above) or `uses net` (`ping`, `cnet`). This is capability-based access control, chapter [07-ipc-and-capabilities](07-ipc-and-capabilities.md).

The **packet filter** (`Stack::set_filter`) holds up to 16 rules, each dropping packets from a network, of a protocol, to a port here:

`net/src/stack.rs:162-172`
```rust
impl Rule {
    /// Whether a packet from `source`, of `protocol`, whose payload is
    /// `payload`, is this rule's.
    fn matches(&self, source: Ipv4, protocol: u8, payload: &[u8]) -> bool {
        let from = self.prefix == 0 || self.from.same_network(source, self.prefix.min(32));
        let of = self.protocol == 0 || self.protocol == protocol;
        let to = self.port == 0
            || (matches!(protocol, ipv4::PROTOCOL_TCP | ipv4::PROTOCOL_UDP) && payload.len() >= 4 && u16::from_be_bytes([payload[2], payload[3]]) == self.port);
        from && of && to
    }
}
```

It looks at whole packets only, so fragments are checked once put together. `netfilter drop FROM [tcp|udp|icmp] [PORT]` adds a rule; `netfilter clear` removes them.

### Why this way

From entry 280:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The ISN hash | BLAKE2s keyed (the `crypto` crate's) | SipHash written here: a second implementation of something the tree already has, tested |
| Overlapping pieces | Drop the whole packet | Keep the first copy of each byte (RFC 791 allows either): two answers for the same bytes is an attack, never an accident |
| An error on a UDP socket | A message "from 255.255.255.255:0" | A first byte on every socket message saying what it is: every datagram's format would change |
| TCP and ICMP errors | End only a connection being made, and only with a quoted number sent and not acknowledged | Every error ending any connection: anyone could cut connections with one forged packet |
| Telling programs apart | A second name, `net.admin` | A list of program names in the service: it cannot know who sends a request; the grant is the only identity a program has |
| Which ports | Below 1024, as Unix | A table of port and program: can come with users (K108) |

### See it work

TheTaaJ (`make run64`), from entry 280's testing note:

| Type | You should see |
|---|---|
| `udpsend 10.0.2.2 9 hello` | `udpsend: 10.0.2.2:9: nothing is listening on that port there` |
| `cnet serve 80 1` | `cnet: port 80: this program was not given that (the files, or a port below 1024)` |
| `netfilter drop 10.0.2.2 icmp` | `netfilter: 1 rules` |
| `ping 10.0.2.2 1` | `no answer from 10.0.2.2: seq=1` |
| `netfilter clear`, then `ping 10.0.2.2 1` | the ping answered |

`make tcp64-test` checks the same: `cnet: port 7: this program was not given that`, `netfilter: drop from 10.0.2.2/32 icmp`, `filtered N packets dropped`. `make ip64-test` checks that 1200 and 5000 bytes come back in pieces, 17000 do not, and overlapping pieces are dropped.

### Read more

- [280 Random first numbers, IP fragments and ICMP errors, and who may listen where](../docs/journal/280-net-3.md)

## The card's own work (offloads) and time from the network

### The idea

- **Offloads** move per-packet work from the CPU to the card: **checksum offload** (the card finishes the TCP/UDP checksum on the way out, and checks it on the way in), and **TSO** (TCP segmentation offload: the stack hands one big segment, and the card cuts it into frames, copying the headers and fixing sequence numbers and checksums). Fewer, larger trips through the stack and the driver.
- **NTP/SNTP** (RFC 4330) sets the clock from a time server. The client sends the time it asked (`transmit`); the server copies it to `origin` (proving the answer is to this question) and adds when it received the question and when it answered. The **offset** is the average of the two legs, so a symmetric network delay cancels out: offset = ((received - sent) + (answered - back)) / 2. NTP's seconds count from 1900 and wrap in 2036.

### An analogy

Checksum offload is letting the post office weigh and stamp your parcels instead of doing it at home. TSO is handing the post office one big box and letting it split it into standard parcels, each labelled "part n". For NTP: you phone a friend, note when you dialled and when you hung up, and they tell you what their clock said when they picked up and when they spoke; the call's delay is split evenly. It stops being accurate if the line is faster one way than the other, which NTP cannot see.

### How TheTaaJ does it

**K58.** The driver says in its INFO what the card does (`OFFLOAD_CHECKSUM`, `OFFLOAD_CHECKED`, `OFFLOAD_SEGMENT`); the stack is told with `set_offloads`. A frame to send may then carry a `Hint`: where the TCP/UDP header begins, where its checksum goes, and for TSO how much data per frame. The packet carries only the pseudo-header's sum, which the card completes. A wire that cannot do the work gets it done in software, in the `Wire` trait's default method:

`net/src/stack.rs:348-360`
```rust
    /// A frame with a HINT for the card (K58). Without a card that does
    /// it, the checksum is finished here.
    fn send_hinted(&mut self, frame: &[u8], hint: Hint) {
        if hint.segment != 0 {
            for piece in hint.cut(frame) {
                self.send(&piece);
            }
            return;
        }
        let mut copy = frame.to_vec();
        hint.finish(&mut copy);
        self.send(&copy);
    }
```

A TCP connection may then send one segment of up to 16 KiB (`SEGMENT_MAX`) within both windows; retransmissions stay one segment. Packets that go back in to this machine are summed in software, because there is no card to do it (`card_sums`, `net/src/stack.rs:531-535`).

The e1000 family uses context and extended data descriptors for this; it reports a received frame as checked only when the card looked at both sums and found no error. A frame the card calls wrong is *not* dropped, only passed on unchecked, because QEMU's 82574L calls some right ones wrong:

`e1000/src/lib.rs:662-669`
```rust
            // Checked: the card looked at both sums (it did not say to
            // ignore it), and found no error in either. A sum it found
            // wrong is not a reason to drop the frame: it goes on
            // unchecked, and is checked again in software - QEMU's
            // 82574L calls some right ones wrong (K58: losing them took
            // TCP in from 26 MB/s to 4).
            let sums_wrong = errors & (desc::RX_TCPE | desc::RX_IPE) != 0;
            let checked = !sums_wrong && status & desc::RX_IXSM == 0 && status & (desc::RX_TCPCS | desc::RX_IPCS) == desc::RX_TCPCS | desc::RX_IPCS;
```

(The comment's "26 MB/s to 4" is told differently in entry 281's bugs: there the fall is put down to CHECKED once being a message of its own, which made a listener's 32-message queue hold a third fewer frames. CHECKED now ends the frame in place of LAST. Both fixes are in.)

The virtio half is written to the specification and has never run: QEMU offers these features only with a tap backend, which needs root.

Measured (entry 281, KVM, 16 MiB each way): the 82540EM went from 22 to 37 MB/s out, the 82574L from 20 to 30. A 16 KiB segment is one trip through the stack, two messages to the driver and ten descriptors; it used to be eleven segments, twenty-two messages and eleven descriptors.

**K156, network time.** `net::ntp` reads and writes SNTP's 48-byte messages, and takes an answer only if it is to this question, from a server whose own clock is set:

`net/src/ntp.rs:84-98`
```rust
pub fn answer(reply: &[u8], sent: u64) -> Option<Answer> {
    if reply.len() < MESSAGE {
        return None;
    }
    let (leap, version, mode) = (reply[0] >> 6, (reply[0] >> 3) & 7, reply[0] & 7);
    let stratum = reply[1];
    let stamp = |at: usize| u64::from_be_bytes([reply[at], reply[at + 1], reply[at + 2], reply[at + 3], reply[at + 4], reply[at + 5], reply[at + 6], reply[at + 7]]);
    if mode != SERVER || !(1..=4).contains(&version) || leap == UNSYNCHRONIZED || !(1..=15).contains(&stratum) {
        return None;
    }
    if stamp(24) != to_timestamp(sent) || stamp(40) == 0 {
        return None;
    }
    Some(Answer { received: from_timestamp(stamp(32)), answered: from_timestamp(stamp(40)), stratum })
}
```

`net/src/ntp.rs:73-77`
```rust
    pub fn offset(&self, sent: u64, back: u64) -> i64 {
        let there = self.received as i128 - sent as i128;
        let here = self.answered as i128 - back as i128;
        ((there + here) / 2) as i64
    }
```

(`i128` is used so that the subtraction of two 64-bit nanosecond counts can never overflow.)

When the card does none of this - QEMU's virtio card on its own network offers no offloads at all - two things still cut the work a frame costs (net-fast-1). The driver rings the card's doorbell once a batch, not once a frame, and agrees on virtio's **event index** (`VIRTIO_F_EVENT_IDX`): the card asks for a doorbell only when it has stopped looking at a queue, and is asked for an interrupt only when the driver has stopped looking at one. Each doorbell and each interrupt is an exit to the hypervisor; one a frame had been almost half of the CPUs' time sending. And the network card service joins one connection's TCP segments that arrive together into one (`net/src/gro.rs`, what Linux calls GRO): only data after data in order, with the same headers but the lengths, checksums checked first, at most 16 KiB of data, let go at the end of each batch from the card. The stack then sees one segment and acknowledges it once, as Linux does with its own.

Who may *set* the clock is the real question. The kernel's new system call `CLOCK_SET` needs a handle to the system with WRITE rights; init has one, and gives one to the network service (its manifest says `grant system write`, `user/services/net.service`). The service asks a time server at boot if DHCP named one (option 42), or when a `net.admin` program asks (`timesync`). The kernel also writes the new time to the real-time clock, so it survives a power-off.

### Why this way

From entry 281:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a frame says what the card is to do | A HINT message before it; CHECKED in place of LAST | A header on every frame: every client and listener would change, for frames that need nothing |
| A frame under 60 bytes | Summed in the driver, sent padded the ordinary way | Offloaded: QEMU's 82574L sums an offloaded padded frame wrong (2 off on a SYN) |
| A frame the card calls wrong | Passed on unchecked; the stack sums it | Dropped: QEMU's 82574L calls some right ones wrong |
| TSO's size | 16 KiB of data | 64 KiB as Linux: a message is 16 KiB and the rings hold about this |
| Who may set the clock | The system handle with WRITE | A new kind of object for the clock: the system handle already says "init's, and what it hands on" |
| How the clock moves | A step, at once | Slewing: right for a running machine; a step is what a first setting needs |

### See it work

TheTaaJ: `make run64 RUN_NIC=e1000e` (an Intel card; QEMU's virtio card offers no offloads on its own network). The log shows `[net] the card finishes checksums, checks them, cuts segments`.

`make tcp64-test` types `timesync 10.0.2.2:PORT` against `ntp-host.py`, whose clock says 2030, and requires `timesync: the clock is now 2030-01-02 03:...` and the kernel's `[clock] set to 2030-01-02 ... by process N ...; the CMOS clock now says ...`. A date of 2030 cannot happen by chance.

Host: `cd net && cargo test ntp`; `cd e1000 && cargo test`.

### Read more

- [281 The card's own work, and the time from the network](../docs/journal/281-net-4.md)

## The link noticed, and a routing table

### The idea

- **Link state**: whether a cable is plugged in and something answers at the other end. When the link comes back, it may be a *different* network, so the address should be asked for again.
- A **routing table** lists routes: "packets for network N/prefix go out of interface I, to router R (or straight to the machine)". When several match, the **longest prefix match** wins: the most specific route. A machine with two cards (**interfaces**) has a network on each, and a packet must leave by the right one, from that card's address.

### An analogy

A routing table is a set of signposts at a junction: "Town centre (this district) - left; Old Street (this exact street) - right; everywhere else - motorway". The most specific sign wins. Where it stops: signposts are fixed; here the "everywhere else" sign appears only when DHCP names a router.

### How TheTaaJ does it

**K32.** The service asks each card's driver for its link once a second (`LINK_LOOK = 100` ticks) and says what changed:

`user/src/bin/net.rs` (`Service::link`)
```rust
            if !info.link_up {
                println!("[net] the link is down{which}: nothing reaches the network until it is back");
                continue;
            }
            println!("[net] the link is back{which}: asking DHCP again");
            // A lease: asked to be kept (INIT-REBOOT, dhcp-renew-1) - or,
            // with none left, asked for anew - by its client, without
            // holding the loop up; `dhcp_event` says how it went.
            if let Some(client) = self.dhcp[on].as_mut() {
                client.link_up(now * MS_PER_TICK);
                continue;
            }
```

With a lease, the client asks to keep it (INIT-REBOOT, RFC 2131 3.2): an ACK keeps it, a NAK (another network) ends it and discovery starts, and silence keeps it for what is left. A machine on the fixed address asks as at boot. Without an answer the address stays: a cable put back into the same network should not lose every connection.

**K57.** The stack has interfaces (a card each, with address, prefix and router) and a list of routes set. The choice is the longest match; between two equally long, a route set wins over a network, a network over a default, and an earlier interface over a later one:

`net/src/stack.rs:1294-1319`
```rust
        // (prefix, rank: 2 set, 1 a network, 0 a default; the route.)
        let mut best: Option<(u8, u8, usize, Ipv4)> = None;
        let mut consider = |prefix: u8, rank: u8, on: usize, via: Ipv4| {
            if best.is_none_or(|(p, r, _, _)| (prefix, rank) > (p, r)) {
                best = Some((prefix, rank, on, via));
            }
        };
        for route in &self.routes {
            if route.network.same_network(to, route.prefix) && self.interfaces[route.interface].address != Ipv4::NONE {
                consider(route.prefix, 2, route.interface, route.via);
            }
        }
        for (on, config) in self.interfaces.iter().enumerate() {
            if config.address != Ipv4::NONE && config.address.same_network(to, config.prefix) {
                consider(config.prefix, 1, on, Ipv4::NONE);
            }
        }
        for (on, config) in self.interfaces.iter().enumerate() {
            if config.gateway != Ipv4::NONE {
                consider(0, 0, on, config.gateway);
            }
        }
        match best {
            Some((_, _, on, via)) => Route::Via(on, Ip::V4(if via == Ipv4::NONE { to } else { via })),
            None => Route::None,
        }
```

Rust note: comparing tuples `(prefix, rank) > (p, r)` compares the first elements, and only if they are equal the second: exactly "longest first, then rank". `consider` is a closure that *mutably borrows* `best`; Rust allows that because nothing else touches `best` while `consider` is alive.

ARP and the packets held while it asks are kept per interface (the same address on two networks is two machines), and a packet leaves from the address of the card it leaves by. init drives a second card (card.service's second place, `card2`, registered as `nic.2`: card.service is a file of places, one service per card the device table drives - K76 step 2).

**A card that comes and goes (net-usb-1).** A USB network adapter (`usbnet`, MaK-WSL's, registered as `nic.usb`) can be plugged in at any time, pulled out, and replaced by another. Its driver answers INFO only once an adapter is there, so the network service never waits for it: it asks, binds the answer's channel into its port, and goes on; the answer, when it comes, is read like a frame. What an answer means is decided by a little state machine in the `net` crate, tested on the host:

`net/src/hotplug.rs:81-91`
```rust
    pub fn answered(&mut self, mac: Mac, link_up: bool) -> Change {
        let change = match self.attached {
            None => Change::Attach { mac, link_up },
            Some((was, _)) if was != mac => Change::Replace { mac, link_up },
            Some((_, was_up)) if was_up == link_up => Change::Nothing,
            Some(_) if link_up => Change::LinkUp,
            Some(_) => Change::LinkDown,
        };
        self.attached = Some((mac, link_up));
        change
    }
```

The stack keeps interface numbers stable, so a replaced adapter gets the same interface back, cleared of everything the old one had - its routes, neighbours, held frames and IPv6 (`Stack::reset_interface`). A machine with no other card keeps its first interface empty for the adapter, and `net.service` says `when card usb`: a `when` of several facts holds if any does.

**Routes from a program (K209).** `netinfo` shows each interface (its card, address, router, MTU, link, frames in and out) and the routing table, in the order a lookup prefers its lines, each with where it came from - `link` (an interface's own network), `dhcp` (a lease's router) or `admin`. The `route` program changes the table: `route add NETWORK/PREFIX via ROUTER`, `route del NETWORK/PREFIX`, `route default ROUTER|none|dhcp`. Only the service decides who may: the five requests (`INTERFACES`, `ROUTES`, `ROUTE_ADD`, `ROUTE_REMOVE`, `GATEWAY_SET`) are on every channel, but the three that change something answer `NOT_ALLOWED` unless they came on `net.admin`, which `route`'s manifest asks for (`uses net from net.admin`) and `netinfo`'s does not.

As Linux and the BSDs keep a static route over what a DHCP client installs, an admin's router is kept over each new lease's; the lease's is remembered for when the admin lets theirs go (`route default dhcp`):

`net/src/stack.rs:1724-1733`
```rust
    pub fn set_interface(&mut self, n: usize, mut config: Config) {
        let mut tables = self.tables_mut();
        if n < tables.interfaces.len() {
            tables.learned_gateways[n] = config.gateway;
            if let Some(chosen) = tables.admin_gateways[n] {
                config.gateway = chosen;
            }
            tables.interfaces[n] = config;
        }
    }
```

Routes set are all an admin's (nothing learns routes from DHCP here), and stay until an admin takes them away or their card goes (`reset_interface`); a link that drops and comes back is not a card gone.

### Why this way

From entry 310:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How the link is learned | Asked of the card each second | The driver telling the service: a new message in the card protocol for one bit a second |
| When it comes back | DHCP asked again, the address kept without an answer | Dropping the address at once: a cable put back into the same network would lose every connection |
| One stack or one per card | One stack, interfaces in it | A stack per card: a socket would belong to a card, and a reply would go out of whichever card its socket happened to be on |
| Which route | The longest match, then set, network, default | The first that fits: a default before a network would send a neighbour's packets to a router |
| Who may change the routes (K209) | The service, by the channel a request came on: `net.admin` | A check in the `route` program: any program could send the same bytes |
| An admin's router and a new lease (K209) | The admin's kept, the lease's remembered under it, as Linux's `proto static` over `proto dhcp` | The lease's: a link that blinks would undo what an admin set |
| A card that comes and goes (net-usb-1) | INFO asked without waiting, one question at a time, its answer through the port; the interface number kept and cleared | Asking with `Nic::info` as for the others: the adapter's driver answers nothing until one is plugged in, and the loop would stop each time; removing interfaces: every other interface's number would move |

### See it work

- `make net64-test` pulls the cable out and puts it back through QEMU's monitor (`set_link`) and requires `[net] the link is down: nothing reaches the network until it is back`, `[net] the link is back: asking DHCP again`, and `[net] no DHCP server answered: still ...`.
- `make net-usb64-test` boots with QEMU's usb-net as the only card: DHCP and a TCP connection through it, then the adapter pulled out and another put in through QEMU's monitor (`device_del`, `device_add`), and used.
- `make netinfo64-test` and `make aarch64-netinfo-test` (K209) ping this host's own address, off QEMU's network, while the table changes: answered by way of the default; with `route default none`, `ping: that address is not on this network, and there is no way out of it`; `netinfo route add ...` refused (`only a program given net.admin may do that (a port below 1024, the filter, or the routes)`); with `route add HOST/32 via 10.0.2.2`, answered again; with it taken away, no route. On x86_64 the link is dropped and put back with `route default 10.0.2.3` set, and the log must show `[net] the router an admin set, 10.0.2.3, is kept over the lease's (10.0.2.2)`.
- `make route64-test` and `make aarch64-route-test` boot with two cards on two networks (`10.0.2.0/24` and `192.168.7.0/24`) and type `ping 10.0.2.2 2` and `ping 192.168.7.2 2`; each router is on one network only, so an answer proves the ping left by the right card. The log must show `[net] and 192.168.7.15/24 on a second card ..., with its router at 192.168.7.2`.

### Read more

- [310 The link noticed, a web server for more than one at a time, and a routing table](../docs/journal/310-net-5.md)
- [777 Routes and interfaces from a program](../docs/journal/777-netinfo-1.md)

## TCP window scale, timestamps, SACK and keepalive

### The idea

RFC 9293's TCP has limits every modern TCP extends, through **options** in the SYN that both sides must agree on:

- **Window scale** (RFC 7323): the window field is 16 bits (65535 bytes at most). The SYN says a **shift**; every later window is read shifted left by it. A shift of 7 allows 8 MiB.
- **Timestamps** (RFC 7323): every segment carries the sender's clock and echoes the other's latest. Every acknowledgment then times a round trip, even of a retransmitted segment (Karn's rule no longer gets in the way).
- **SACK**, selective acknowledgments (RFC 2018): the receiver says which blocks past a gap it already has, so the sender resends only the holes. RFC 6675 adds: count a hole as lost only once three segments' worth past it have arrived, because on a network that reorders, a hole is often only late.
- **Keepalive** (RFC 1122): a connection quiet for a long time is probed; if the other end has vanished, it ends.

### An analogy

SACK is the reader's postcard saying "I have pages 1-41, and also 45-60 and 70-80": the sender resends 42-44 and 61-69 only. A window scale is agreeing at the start that every "room for N" means N hundred pages. Where it stops: if the reader later says "room for 3 (hundred)" when it meant 290 pages, rounding has *shrunk* the promise, which TCP forbids; that exact rounding was the hardest bug here.

### How TheTaaJ does it

The options are read and written in `net/src/wire.rs` (`tcp::Options`), each used only if both SYNs ask:

`net/src/wire.rs:824-838`
```rust
    /// K35's options (RFC 7323, RFC 2018).
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
    pub struct Options {
        /// The sender's window is to be read shifted left this much,
        /// from the SYN on (only said in a SYN).
        pub window_scale: Option<u8>,
        /// The sender takes selective acknowledgments (only in a SYN).
        pub sack_permitted: bool,
        /// (the sender's clock, the last clock heard from the other
        /// side), in whatever unit the sender counts.
        pub timestamps: Option<(u32, u32)>,
        /// Blocks of numbers that arrived past a gap: (from, to).
        pub sack: [(u32, u32); SACK_MAX],
        pub sack_count: u8,
    }
```

A window said in the scale's steps can end before the last one did, and **what was promised is never taken back**:

`net/src/tcp.rs:886-899`
```rust
    fn out(&mut self, sequence: u32, flags: u8, payload: usize) -> Out {
        let window = self.window_offer();
        // What was promised is never taken back (RFC 9293): said in
        // steps of the scale (K35), the window said now can end before
        // the last one did - and what the other side sent up to there
        // must still be taken.
        let offering = self.receive_next.wrapping_add(window);
        if !before(offering, self.offered) {
            self.offered = offering;
        }
        self.acknowledgment_owed = false;
        let options = self.options();
        Out { sequence, acknowledgment: self.receive_next, flags, window: (window >> self.scale_receive) as u16, mss: None, options, payload }
    }
```

Before that rule, loopback crawled at under 1 MB/s (it had run at 468): segments already sent inside the old promise were refused, answered as duplicates and sent again. After it, 366 MB/s.

A hole counts as lost only with three segments' worth past it (RFC 6675):

`net/src/tcp.rs:1307-1313`
```rust
    /// Whether the hole at `start` is taken to be lost (RFC 6675): three
    /// segments' worth past it have arrived - less, and it may only be
    /// late, on a network that changes the order.
    fn lost(&self, start: u32) -> bool {
        let past: u32 = self.sacked[..self.sacked_count].iter().filter(|&&(from, _)| after(from, start)).map(|&(from, to)| to.wrapping_sub(from)).sum();
        past as usize >= 3 * self.mss
    }
```

Keepalive, RFC 1122's numbers, set by the stack on every connection:

`net/src/tcp.rs:122-125`
```rust
impl Keepalive {
    /// RFC 1122's: two hours of quiet, then nine probes 75 s apart.
    pub const USUAL: Keepalive = Keepalive { idle: 2 * 60 * 60 * 1000, interval: 75_000, probes: 9 };
}
```

A probe is an ACK with a number already acknowledged, which the other side must answer with where it is (`net/src/tcp.rs:822-827`).

To test all this, QEMU's network loses nothing, so the service can drop frames on purpose: `netfilter loss PERCENT` (net.admin's `LossSet` request) drops that many frames in a hundred each way, with a small xorshift random generator (`Card::send_with`, `user/src/bin/net.rs:261-271`).

### Why this way

From entry 311:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which options | Each only if both SYNs ask | Always: a peer that does not know one would read segments wrongly |
| The scale asked for | 7 (8 MiB) | 14, the most: the step grows to 16 KiB, and a window would be said in big lumps |
| When a hole is lost | Three segments' worth past it (RFC 6675) | Every duplicate after the third: with the test network's late segments, more was sent again with SACK (117) than without (96) |
| Keepalive | On for every connection, at two hours | A program's option: none asks yet, and a connection left for ever is a leak |
| Testing loss | The service drops frames on purpose | A program on the host between two machines: two TheTaaJ machines would need addresses of their own |

### See it work

`make lossy64-test` (and `aarch64-lossy-test`): types `netfilter loss 10` and `httpd 80 /www 4`, while the host fetches a 1 MiB file three times with curl. It requires `[net] 10 frames in a hundred dropped on purpose from now on, each way`, `host: 3 of 3 fetches whole`, and some segments sent again (entry 311 saw 322).

Host: `cd net && cargo test selective_acknowledgments_send_again_only_what_was_lost`, and `a_window_past_65535_with_a_scale`.

### Read more

- [311 TCP's window scale, timestamps, selective acknowledgments and keepalive](../docs/journal/311-net-6.md)

## Frames through shared rings

### The idea

A **ring buffer** (a circular queue) in memory that two programs both map lets one program hand data to the other without a system call per item. The **producer** writes records and moves its *head* position on; the **consumer** reads them and moves its *tail*. Both positions only ever grow (modulo 2^32), so `head - tail` is what is unread. When the consumer runs out of work it may sleep, and then the producer must wake it: a **doorbell**. The danger is the **lost wake-up**: the consumer decides to sleep just as the producer decides no one is asleep, and a record sits unread for ever.

### An analogy

A conveyor belt between two rooms. The cook puts plates on it and the waiter takes them off; neither has to knock on the other's door while both are busy. When the waiter goes for a nap, she hangs a sign "ring the bell" and *then looks at the belt once more*; the cook, after putting a plate down, *then* looks for the sign. Whatever the order, one of the two sees the other. Where the analogy stops: here neither trusts the other's sign or plate counts, and each checks them before believing them.

### How TheTaaJ does it

**K54.** Until entry 312 every frame between the network service and the card's driver was a message: a system call to send, one to receive, a copy in the kernel. The `ring` crate replaces that with records in memory both map. Its module comment is the whole design:

`ring/src/lib.rs:11-34`
```rust
//! The layout, in the memory both map (HEADER bytes, then the data):
//!   - byte 0: `head`, u32 - the bytes ever written, by the producer;
//!   - byte 64: `tail`, u32 - the bytes ever read, by the consumer;
//!   - byte 128: `asleep`, u32 - 1 while the consumer sleeps, or is
//!     about to; a producer that sees it rings, and sets it to 0;
//!   - byte 136: `waiting`, u32 - 1 while the producer waits for room
//!     (K210), or is about to; a consumer that sees it, having read,
//!     rings the other way, and sets it to 0.
//!
//! (each on a cache line of its own: the two sides do not take one line
//! back and forth for each other's position), then
//!   - the data, `capacity` bytes (a power of two), as records: a u32
//!     length, a u32 tag (what the record is: its users' own meaning),
//!     the bytes, padded to 8. A length of WRAP: the rest of the data is
//!     unused, and the next record is at its start.
//!
//! Neither side trusts the other. Each keeps its own position in its
//! own memory and only *publishes* it; what it reads of the other's is
//! checked - a position more than `capacity` ahead, a record longer
//! than what was written - and a ring found wrong is `Broken`: its users
//! give it up. A wrong peer can make its own records garbage; it cannot
//! make this side read or write outside the ring. A record is copied out
//! before it is looked at, so that a peer changing it meanwhile changes
//! only the copy's bytes, never where they are read from.
```

The producer writes the record *before* it publishes the new head, with `Release` ordering, so a consumer that sees the position (with `Acquire`) also sees the bytes:

`ring/src/lib.rs:241-247`
```rust
        self.shared.set_record(at, length as u32, tag);
        self.head = self.head.wrapping_add((skip + need) as u32);
        // The record before its position: a consumer that sees the
        // position sees the record.
        self.shared.word(HEAD).store(self.head, Ordering::Release);
        Ok(())
    }
```

The doorbell is two halves, each with a `SeqCst` fence, which is what rules out the lost wake-up: the consumer sets `asleep` then looks at `head`; the producer writes `head` then looks at `asleep`. With a full fence on both sides, at least one of them sees the other's write.

`ring/src/lib.rs:412-422`
```rust
    pub fn sleep(&self) -> bool {
        let asleep = self.shared.word(ASLEEP);
        asleep.store(1, Ordering::Relaxed);
        // Against Producer::wake_needed's.
        fence(Ordering::SeqCst);
        if self.shared.word(HEAD).load(Ordering::Relaxed) != self.tail {
            asleep.store(0, Ordering::Relaxed);
            return false;
        }
        true
    }
```

`ring/src/lib.rs:297-305`
```rust
    /// After writing: whether the consumer has said it sleeps, and must
    /// be woken - the caller rings the doorbell. True once a sleep.
    pub fn wake_needed(&self) -> bool {
        // Against Consumer::sleep's: either this sees its flag, or it
        // sees the record just written.
        fence(Ordering::SeqCst);
        let asleep = self.shared.word(ASLEEP);
        asleep.load(Ordering::Relaxed) != 0 && asleep.swap(0, Ordering::AcqRel) != 0
    }
```

The consumer checks everything it reads of the producer's before it touches memory: a position further ahead than the ring, a record longer than what was written, or one running past the end all make the ring `Broken` (`ring/src/lib.rs:242-277`).

The card protocol gains `LISTEN_RING` (`abi::nic`, 11): the client (the network service) makes the memory, `RING_MEMORY` bytes holding two rings of `RING_CAPACITY` (256 KiB) each, one each way, and gives it to the driver, which sets a word (`RING_TAKEN`) if it took it. An older driver simply closes the handles, and the client listens with messages as before. Since net-fast-2 a client may ask for rings of `RING_CAPACITY_LARGE` (1 MiB) instead, in a header word (`RING_CAPACITY_AT`) written before the driver has the memory, and the memory is laid out by `ring_memory(capacity)` and the functions after it; a driver that laid its rings out so says `RING_TAKEN_LARGE` in place of `RING_TAKEN`. The network service asks for them; a test's listener (`niccheck`) keeps the smaller rings, whose fill it tests against what the host's end of the wire can hold. The service asks for rings for as long as it takes (today, since K203 and K228, a ring each way for each shard's thread):

`user/src/bin/net.rs:2640-2659`
```rust
/// Asks the card's driver for this service's frames, for as long as it
/// takes: a driver being replaced answers when the new one runs. Both
/// ways through shared rings (K54), where the driver takes them.
///
/// With a ring to send through for each shard's thread (K203 step 5),
/// as many as the driver took: for `Cards::set_sends`; and a ring of
/// frames received for each (K228, k228-rest-1): for
/// `Shared::hand_receives` - the card asked to steer each connection to
/// its shard's queue pair by `key` (RSS) when there are several.
fn listen(card: &mut Nic, key: &[u8; net::stack::RSS_KEY]) -> Listened {
    loop {
        if let Ok(listened) = card.listen_rings(&TYPES, SHARDS, SHARDS, (SHARDS > 1).then_some(key)) {
            if listened.steered {
                println!("[net] the card steers each connection to its shard's queue pair (RSS)");
            }
            return listened;
        }
        taaj::sleep(10);
    }
}
```

Measured in entry 312 (`netbench64-test`, messages then rings, two runs each, MB/s):

| | messages (net-6) | rings (net-6b) |
|---|---|---|
| virtio, TCP out | 29, 23 | 52, 57 |
| virtio, TCP in | 35, 29 | 65, 74 |
| e1000e, TCP out | 23, 20 | 28, 43 |
| e1000e, TCP in | 16, 14 | 24, 28 |

### Why this way

From entry 312:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a ring holds | Records of any length up to half the ring | Slots of a frame's size: a TSO segment (16 KiB) would not fit one, and short frames would waste most of theirs |
| Waking | A doorbell only when the consumer said it sleeps | One per record: a system call per frame again, which is what this removes |
| Trust | Each side's positions its own, the other's checked; records copied out before they are read | Trusting the driver: a client should not be able to make a driver read outside the ring, nor the other way round |
| Where the memory comes from | The client makes it and gives it to the driver | The driver: then a client could not know it is fresh, and a driver restarted would have to hand out new memory to clients it does not know |
| An older driver | It closes both handles; the client listens with messages | A new answer to LISTEN_RING |
| Size | 256 KiB each way, some 170 whole frames; 1 MiB (some 690 frames, or 15 segments the card joined) when the client asks, as the network service does (net-fast-2) | 64 KiB: a burst from the host fills it before the service runs; 256 KiB for the service: with grown stream rings, TCP in on a tap about 2.0 against 2.7 GB/s; 1 MiB for every listener: a test's listener that fills its ring would send the host's end of the wire more than its socket holds, and every listener would pay 4 MiB a card |

### See it work

- Host: `cd ring && cargo test --release` (9 tests, among them two threads passing 200,000 records with a consumer that sleeps whenever it catches up: a lost doorbell would hang it). Entry 312 ran all 9 under Miri as well.
- `make net64-test` runs `niccheck` with a peer: `[niccheck] N checks, all passed`, the rings' among them.
- `make netbench64-test`: TCP out and in about twice what messages gave.

### Read more

- [312 Frames through shared rings](../docs/journal/312-net-6b.md)

## A stream's bytes through shared rings

### The idea

Entry 312 put the card's frames in rings; a program's TCP bytes still went to the network service as messages of 16 KiB, each a system call to send, one to receive, and a copy in the kernel. **K210** gives each connection two rings of its own, one each way, in memory the service and the program both map. The new difficulty is the second doorbell. A frame ring that fills drops the frame; a stream must never drop a byte, so a writer that finds the ring full has to *wait for room*, and someone has to wake it when there is some. That is the lost wake-up of the last section again, the other way round.

### An analogy

The conveyor belt again, but with a short belt and a cook who must not throw plates away. When the belt is full the cook hangs a second sign, "tell me when there is room", and *then looks at the belt once more*; the waiter, after taking a plate off, *then* looks for that sign. As before, whatever the order, one of them sees the other. Where it stops: a real kitchen has one belt; each connection here has two, one each way, and four signs.

### How TheTaaJ does it

The `ring` crate gains the second flag, `waiting`, on the consumer's cache line, and the same pair of fences as `sleep` and `wake_needed`:

`ring/src/lib.rs:282-295`
```rust
    /// Full, before waiting for room (K210): says so, then looks once
    /// more. True: wait - the consumer rings once it has read some.
    /// False: room came meanwhile (the flag is taken back), try again.
    pub fn wait_room(&self) -> bool {
        let waiting = self.shared.word(WAITING);
        waiting.store(1, Ordering::Relaxed);
        // Against Consumer::room_needed's.
        fence(Ordering::SeqCst);
        if self.shared.word(TAIL).load(Ordering::Relaxed) != self.seen {
            waiting.store(0, Ordering::Relaxed);
            return false;
        }
        true
    }
```

`ring/src/lib.rs:437-446`
```rust
    /// After reading: whether the producer has said it waits for room,
    /// and must be told there is some - the caller rings the doorbell
    /// the other way. True once a wait.
    pub fn room_needed(&self) -> bool {
        // Against Producer::wait_room's: either this sees its flag, or
        // it sees the position this side moved.
        fence(Ordering::SeqCst);
        let waiting = self.shared.word(WAITING);
        waiting.load(Ordering::Relaxed) != 0 && waiting.swap(0, Ordering::AcqRel) != 0
    }
```

`seen` is the consumer's position as the producer last read it, when it found the ring full: if it has moved since, room came, and there is nothing to wait for.

**Who makes the memory.** For frames the client made it (entry 312). For a stream the service does, because an accepted connection is the service's to start: it makes the memory, maps it, and sends it as the *first* message on the connection's channel, `[STREAM_RINGS]` with the memory's handle, before it answers `TCP_CONNECT` or hands the channel to a listener. So `TcpStream::new` finds it already there, with no wait, maps it, and answers `[STREAM_RINGS, 1]` (or `0`, and keeps to messages). Until that answer comes the service passes nothing on, so no byte can be in a message on one side and in a ring on the other.

**Fewer hops per connection** (net-fast-4). Making one connection used to cost a request to the control thread, an order and a doorbell to the shard thread, the rings in a message of their own, and the program's answer to them. On one CPU each of those is a switch. Three changes, borrowed from Linux, cut that down:
- **Straight to a shard thread.** A program asks once for `TCP_CONNECTOR` and keeps the answer: a copy of a channel whose other end a shard thread watches. Its `TCP_CONNECT_RINGED` requests go there, so the control thread is not in between. With several shards, each program is given the next shard's connector, as `SO_REUSEPORT` spreads connections over threads. The shard thread picks a port whose connection lands on itself (`claim_tcp_port`, which picks and sets aside under one lock, so two threads never pick the same port). A port that lands on another shard is ordered of that shard's thread.
- **The rings in the answer.** `TCP_CONNECT_RINGED` is answered `[OK, port]` with the rings' memory as its handle. The program takes them as given, as a program that answered `2` would; nothing about them goes on the channel, and nobody waits for an answer. Without memory for rings, the answer comes without a handle, and the stream uses messages.
- **Accepted with their rings.** A listener asked for with `TCP_LISTEN_RINGED` gets each connection with its rings as a second handle. It may say `[LISTENER_ACCEPT, count]` for up to `ACCEPT_AHEAD_MAX` connections at once, but `taaj::net` asks for one at a time: a connection handed over early is one the stack took off its queue of those waiting, so asking ahead would make more connections than the listener's backlog lets wait.

Requests on a connector are under K148's crash guard as the request channels' are: the record of the request in hand is shared by the threads behind one lock, and each request is served through `servicefile::crashes::guarded`. After a restart a program's connector is gone with the old process; its next connect finds it closed, asks the old way, and asks for a new connector the time after.

A service from before these answers `BAD_REQUEST` to `TCP_CONNECTOR` and `TCP_LISTEN_RINGED`, and `taaj::net` then asks as before. A program from before them is served as it was.

**Reading.** `take` brings in whatever has come: a record, or, with the ring empty, a message after saying it sleeps. It leaves the flag set when nothing comes, so that `poll`, which waits on the channel next, is woken by the service's doorbell:

`user/src/net.rs:1240-1257`
```rust
    /// Something from the service, if it comes by tick `deadline`: a
    /// record from the ring, or a message - its bytes held, the end or
    /// the failure noted, or only a doorbell. False if nothing came.
    fn take(&mut self, deadline: u64) -> Result<bool, NetError> {
        if let Some(rings) = self.rings.as_ref() {
            if rings.arrived.pending() {
                self.from_ring(None);
                return Ok(true);
            }
            // Said before looking a last time: from now on a record
            // rings the doorbell. Left said when nothing comes, so that
            // whoever waits on the channel next (poll) is woken by one.
            if !rings.arrived.sleep() {
                return Ok(true);
            }
        }
        self.receive_one(deadline)
    }
```

A read into a buffer that holds a whole record (`STREAM_RECORD_MAX`, 32 KiB) takes it straight from the ring; a smaller one goes through `held`, as a message did.

**The service's side.** What arrived on the connection goes into the program's ring while there is room - copied once, from the connection's buffer straight into the ring (net-fast-1; before, it went through a buffer of the service's first); a full ring makes it say it waits, and the program's next read rings `STREAM_ROOM`:

`user/src/bin/net.rs:356-405`
```rust
    /// Passes on to the program what arrived on connection `n`, while
    /// its ring has room - and the end, once all of that has gone. Ok(false)
    /// if the ring is full (the program says when it has read some); Err
    /// if the program's position in it is wrong.
    fn send_in(&mut self, stack: &mut Stack, wire: &mut Card<'_>, n: usize, stream: &mut Stream, channel: Handle, record: &mut [u8], ms: u64) -> Result<bool, ()> {
        // Not once either way has ended: the program would never read
        // the MOVED after its END, nor the service the program's after
        // the program's own END (`send_out` stops at `shut`).
        if !self.grown && self.moved >= protocol::STREAM_GROW_AFTER && !self.gone && !stream.end_told && !stream.shut {
            self.grow(channel);
        }
        let mut pushed = false;
        let mut room = Ok(true);
        loop {
            // Straight from the connection's buffer into the ring, in
            // its two pieces if it wraps (net-fast-1: no copy into
            // `record` first). A record is at most `record`'s length.
            let (first, second) = stack.tcp_peek_parts(n, record.len());
            let count = first.len() + second.len();
            let finished = count == 0 && !stream.end_told && stack.tcp(n).is_some_and(|connection| connection.finished());
            if count == 0 && !finished {
                break;
            }
            let tag = if count > 0 { protocol::STREAM_RECORD_DATA } else { protocol::STREAM_RECORD_END };
            match self.to_program.push(tag, &[first, second]) {
                Ok(()) if count > 0 => {
                    self.moved += count as u64;
                    stack.tcp_consume(n, count, ms, wire)
                }
                Ok(()) => stream.end_told = true,
                // Room came meanwhile: again.
                Err(ring::Error::Full) if !self.to_program.wait_room() => continue,
                Err(ring::Error::Full) => {
                    room = Ok(false);
                    break;
                }
                Err(_) => {
                    room = Err(());
                    break;
                }
            }
            pushed = true;
        }
        if pushed && self.to_program.wake_needed() {
            // A full or closed channel: the program has messages to
            // read, or has gone (`stream` finds out).
            let _ = taaj::send(channel, &[protocol::STREAM_READY], &[]);
        }
        room
    }
```

The other way, `send_out` takes the program's records while the connection has room: a record the connection has room for whole is copied once, from the ring straight into the connection's send buffer (`Stack::tcp_write_with`, net-fast-1); one it takes only part of, or none, waits in `carry` until acknowledgments make room. Either way each byte is read from the ring once: a program that changes its record meanwhile changes only what is sent, never where the service reads. Back-pressure is the same as before, with rings instead of channels: a program that does not read fills its ring, the service stops taking bytes out of the connection, and the window shrinks; a network slower than the program fills the other ring, and the program's `write` waits for `STREAM_ROOM`.

**Telling a writer there is room** (net-fast-2). The reader says so only once half the ring is free, Linux's rule for a writer blocked on a socket (`sock_writeable`). Told after every record, a writer waiting on a full ring was woken, wrote one record and waited again:

`ring/src/lib.rs:458-464`
```rust
    pub fn room_needed_half(&self) -> bool {
        let held = self.shared.word(HEAD).load(Ordering::Acquire).wrapping_sub(self.tail) as usize;
        if held > self.shared.capacity() / 2 {
            return false;
        }
        self.room_needed()
    }
```

**Rings that grow** (net-fast-2). How fast bytes come in depends on how much the ring holds while the program is being woken. On a tap with offloads, TCP in was 1.9 GB/s with 128 KiB, 2.4 GB/s with 256 KiB and 3.4 GB/s with 512 KiB. Memory is made whole and zeroed when it is created, so grown rings for every connection would cost 256 MiB for the service's 256 connections. Instead a connection starts with 128 KiB each way. Once 1 MiB has gone through, the service makes grown rings (`STREAM_GROWN_MEMORY`: 512 KiB each way), sends `[STREAM_RINGS]` again with them, and writes `STREAM_RECORD_MOVED` as the last record in the old ring of what arrived. This is how Linux grows only a busy connection's buffers. Only a program that answered the first rings with `2` gets grown rings; a program built before them answers `1` and keeps the first rings. Each way moves on its own. The ring of what is to be sent moves as soon as the grown memory is there (picked up from the channel at the latest when a write waits for room): the program writes `MOVED` as the last record of the old ring, then writes on in the grown one (`leave`), and the service reads the old ring up to that record before the grown one. A program that only sends never reads the other ring, so tying this way to the service's `MOVED` would have kept it in the small ring for good (measured: TCP out stayed at the small ring's speed). The ring of what arrived moves when the program reads the service's `MOVED`:

`user/src/net.rs:1162-1186`
```rust
    /// The service's MOVED read (net-fast-2): what arrives next is in
    /// the grown rings it sent before it - on the channel already, if
    /// not taken yet. What is to be sent moves too, if it has not.
    /// Without grown rings, or a second time, the service is wrong: cut
    /// off.
    fn move_rings(&mut self) {
        while self.grown.is_none() && !self.grew && self.failed.is_none() {
            if !matches!(self.receive_one(0), Ok(true)) {
                break;
            }
        }
        match (self.rings.as_mut(), self.grown.as_mut()) {
            (Some(rings), Some(grown)) if !self.in_moved => {
                core::mem::swap(&mut rings.arrived, &mut grown.arrived);
                self.in_moved = true;
                let _ = self.leave(false);
                self.moved_both();
            }
            _ => {
                self.failed.get_or_insert(net::RESET);
                self.rings = None;
                self.grown = None;
            }
        }
    }
```

When both ways have moved, the old memory is let go. Every switch happens at a record, so no byte is in two rings at once. A `MOVED` from a program that was sent no grown rings is a broken ring, and so is a second one from the service: the connection is cut off, as for any other. `netescape` writes such records, and it checks that grown memory is new, the right size, and holds nobody else's bytes.

**Goals kept** (K228's condition, the user's: never at the microkernel's cost):

| Goal | How it is kept |
|---|---|
| TCP stays in a restartable service | The rings are the service's and the program's alone; a service that dies closes the channel, and the program's mapping keeps the memory until it has read what was there |
| Both sides of every ring check the other | The `ring` crate's checks, unchanged; a ring found wrong cuts the connection off (`STREAM_FAILED`, RESET) on either side |
| A program gets the network only when handed it | The rings come on the connection's own channel, which only its program holds |

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who makes the memory | The service, sent first on the channel | The program, as for frames: an accepted connection has no program yet to make it, and the program's offer would come after bytes may already be in messages |
| Switching | The service passes nothing until the program answers | Switching while bytes flow: a message still in the channel and a record in the ring could be read in the wrong order |
| A full ring | A second flag and doorbell, `STREAM_ROOM` | Polling every tick, as for a full channel: a tick of delay each time, and work while idle |
| Record size | 32 KiB, rings of 128 KiB each way | 16 KiB like messages: twice the records; 256 KiB rings: 64 connections would take 32 MiB |
| Ring size for a busy connection | Grown after 1 MiB to 512 KiB each way (net-fast-2) | Big rings for every connection: TCP in on a tap went from 1.9 to 3.4 GB/s with 512 KiB, but 256 connections would then hold 256 MiB, zeroed when made; the memory is made whole (not page by page as touched), so only a connection that moves data pays for it, as Linux grows only a busy connection's buffers |
| Telling a writer waiting for room | Once half the ring is free (`room_needed_half`) | After every record read: a writer waiting on a full ring was woken for each record, wrote one, and waited again |
| A program that goes away | The service sends what its ring still holds, then closes | Closing at once: `httpd` writes a page and closes; the page must still arrive |

### See it work

- Host: `cd ring && cargo test --release` (11 tests; among them two threads passing 100,000 records through a ring of 1 KiB, the producer waiting for room and the consumer sleeping, either doorbell lost would hang one of them).
- `make netbench64-test`: each TCP line ends with what its bytes went through, `(rings)`, and the test checks it.
- `make http64-test`, `make tcp64-test`: every byte of their streams now goes through rings.

### Read more

- Entry 503, net-rings-1: a stream's bytes through shared rings ([the journal's list](../docs/journal/README.md))

## IPv6

### The idea

**IPv6** has 128-bit addresses, written as eight groups of hex with the longest run of zeros shortened to `::`. It has no ARP and no broadcast; its place is taken by **Neighbour Discovery** (RFC 4861), ICMPv6 messages sent to **multicast groups**:

- Every card gives itself a **link-local address**, `fe80::` plus an **interface id** made from its MAC address (**EUI-64**: `ff:fe` in the middle, and one bit flipped).
- Before using an address, it checks that no one else has it: **Duplicate Address Detection** (DAD), a question sent from `::`.
- It asks for **routers** (router solicitation); a router's advertisement says which prefixes are on the wire and which a machine may use to make its own address (**SLAAC**, stateless address autoconfiguration, RFC 4862).
- "Who has this address?" goes to the address's **solicited-node group** (`ff02::1:ffXX:XXXX`, its last three bytes), so only a few machines are woken.

### An analogy

Moving into a new street: you first make up a house number from your own name (link-local), shout "is anyone already number 42?" and wait a second; then ask whether there is a post office (router), which tells you the street's postcode, and you add your own number to it (SLAAC). When you want to find someone, you do not shout to the whole street: you call out only to the houses whose numbers end in the same three digits. Where it stops: on a real street the post office assigns numbers; here nobody does.

### How TheTaaJ does it

**K36.** The address type became an enum of the two kinds (`net/src/lib.rs:326-329`, `enum Ip { V4(Ipv4), V6(Ipv6) }`), so code that is IPv4's alone (ARP, IP pieces, DHCP) stays as it was. IPv6's own work is a module of the stack, `stack6.rs`:

`net/src/stack6.rs:4-19`
```rust
//! An interface speaks IPv6 once `enable_ipv6` is called for it:
//!   - it gives itself fe80:: and the card's interface id (its
//!     link-local address), and asks the wire once whether anyone has
//!     it already (Duplicate Address Detection, RFC 4862 5.4: a
//!     neighbour solicitation from "::"); nobody answering in a
//!     second, it is this machine's;
//!   - then it asks for routers (RFC 4861 6.3.7: up to three
//!     solicitations, four seconds apart). A router's advertisement
//!     says which networks are on the wire, and in which a machine may
//!     make its own address (SLAAC, RFC 4862): the prefix and the
//!     card's interface id, checked as the link-local one was. The
//!     router is the way out for everything not on the wire;
//!   - "who has fe80::1?" is a neighbour solicitation to the address's
//!     solicited-node group, answered by an advertisement, and kept in
//!     the same table as ARP's answers (`Neighbour`); packets wait for
//!     it as they wait for ARP's.
```

`net/src/stack6.rs:31-37`
```rust
/// How long to wait for an answer to "is this address taken?" (RFC
/// 4861's RetransTimer).
const DAD_WAIT_MS: u64 = 1000;
/// Router solicitations, at most, and the wait between them (RFC 4861
/// 10: MAX_RTR_SOLICITATIONS, RTR_SOLICITATION_INTERVAL).
const SOLICITS_MAX: u8 = 3;
const SOLICIT_WAIT_MS: u64 = 4000;
```

The addresses are made from the card's MAC:

`net/src/lib.rs:241-246`
```rust
    /// The last 64 bits made from a card's address (EUI-64, RFC 4291
    /// appendix A): ff:fe in its middle, and the bit that says "this
    /// address is the maker's" turned over.
    pub fn interface_id(mac: Mac) -> [u8; 8] {
        [mac[0] ^ 0x02, mac[1], mac[2], 0xFF, 0xFE, mac[3], mac[4], mac[5]]
    }
```

So QEMU's card `52:54:00:12:34:56` becomes `fe80::5054:ff:fe12:3456` (`0x52 ^ 0x02 = 0x50`), and with QEMU's advertised prefix `fec0::/64`, `fec0::5054:ff:fe12:3456`.

`net/src/lib.rs:264-271`
```rust
    /// ff02::1:ffXX:XXXX, with this address's last three bytes: where
    /// "who has this address?" is asked (RFC 4291 2.7.1), so that only
    /// the few machines whose addresses end the same are woken.
    pub fn solicited_node(self) -> Ipv6 {
        let mut bytes = [0xFF, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0xFF, 0, 0, 0];
        bytes[13..].copy_from_slice(&self.0[13..]);
        Ipv6(bytes)
    }
```

A card throws away multicast frames unless told, so the card protocol gained `Groups`: the e1000 driver sets their bits in its multicast table; frames that share a bit but were not asked for are kept back by the driver. The network service has new requests (`Ping6`, `UdpBind6`, `TcpConnect6`, `TcpListen6`, `Info6`, numbers 10-14 in `idl/net.idl`); the old IPv4 ones are unchanged. A socket asked for the IPv6 way is **dual**: it reaches IPv4 machines too, as `::ffff:a.b.c.d`.

The bug that hid all of it at first: the service listened to the card only for the frame types it knew, IPv4's and ARP's. Router advertisements were in the packet dump and reached nobody. The stack's host tests could not have found it, because they hand frames to the stack themselves. The fix is one entry in a list:

`user/src/bin/net.rs:86-87`
```rust
/// The frame types this service takes from the card (IPv6's too, K36).
const TYPES: [u16; 3] = [ethernet::TYPE_IPV4, ethernet::TYPE_ARP, net::wire::ipv6::ETHERTYPE];
```

A second bug was in a test, not the driver: on the 82540EM, the IPv4 group `01:00:5e:00:00:01` shares a bit of the multicast table with every IPv6 machine's group `33:33:00:00:00:01`, so the card let through a frame niccheck expected it to keep back.

### Why this way

From entry 319 (shortened):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| An address in the stack | `Ip`, an enum of the two | Everything as 16 bytes, IPv4 as `::ffff:a.b.c.d`: every IPv4 path would carry and check the mapping |
| Where IPv6 lives | A module of the stack (`stack6.rs`) | A second stack: TCP, the neighbour table, the connections - all would be twice |
| A program's socket | Dual (Linux's default) | IPv6-only: a program would need two of everything to reach both |
| The protocol | New requests, the old ones unchanged | Version 2 of `net`: every program changed at once |
| Addresses | SLAAC from routers' advertisements | DHCPv6: QEMU's network, and most, advertise |
| Neighbours | ARP's table and its timers | NUD's states and probes: more code for what an entry that runs out does too, a little later |
| Pieces | Dropped and counted | Reassembly: nothing here sends one, and IPv6's routers never cut |
| `IPV6_V6ONLY` | 0 taken, 1 refused | 1 pretended: a program that also binds IPv4's port would find it taken |

### See it work

`make ipv6-64-test` (also `aarch64-ipv6-test`, `e1000-64-ipv6-test`) requires at boot:

```
[net] IPv6: fe80::5054:ff:fe12:3456 on the wire
[net] IPv6: the router is fe80::2
[net] IPv6: this machine is fec0::5054:ff:fe12:3456/64, from a router's prefix
```

and types `net6check TCP UDP` (`[net6check] N checks, all passed`), `cnet six TCP` (the same from C: `cnet: six: N checks, all passed`), `ping fec0::2 1` (`56 bytes from fec0::2: seq=1`) and `netinfo` (`ipv6     fec0::5054:ff:fe12:3456/64`, `router6  fe80::2`). By hand: `make run64`, then `ping fec0::2`.

Host: `cd net && cargo test` (entry 319 brought it to 120 tests, among them two stacks on one wire making their addresses).

### Read more

- [319 IPv6](../docs/journal/319-net-7.md)

## Sockets that outlive the network service

### The idea

A **service restart** should not be a disaster for its clients. If a server crashes and a new one starts, the parts of its state that are cheap to keep (which ports are open, which channel belongs to which program) can be handed to the next one; the parts that change every millisecond (a TCP connection's sequence numbers and windows) cannot. The clients of the latter must be *told clearly* what happened.

### An analogy

A hotel changes receptionist mid-shift. The guest list and the room keys stay in the safe, and the new receptionist carries on; nobody needs to check in again. But a phone call the old receptionist was in the middle of is lost: the caller hears the line go dead and should understand "call again", not "wrong number".

### How TheTaaJ does it

**K59.** Entry 300 (K146) gave services a **hold**: named entries of a few bytes and some handles, kept by init across a service's restarts. The network service now leaves each UDP socket and each listener in it as it is made:

`user/src/bin/net.rs:849-865`
```rust
/// Socket `socket` left in the hold (K59): under its port, whether it is
/// IPv6's, and its channel.
fn keep_socket(hold: Option<&Hold>, socket: &Socket) {
    if let Some(hold) = hold {
        hold.keep(&alloc::format!("udp.{}", socket.port), &[u8::from(socket.six)], &[socket.channel]);
    }
}

/// Listener `listener` left in the hold (K59): under its port, whether
/// it is IPv6's and how many connections its program will take, and its
/// channel. Kept again whenever that number changes.
fn keep_listener(hold: Option<&Hold>, listener: &Listener) {
    if let Some(hold) = hold {
        let [a, b, c, d] = listener.wanted.to_le_bytes();
        hold.keep(&alloc::format!("listen.{}", listener.port), &[u8::from(listener.six), a, b, c, d], &[listener.channel]);
    }
}
```

A new service takes them all back before its first request. Note how it treats what it reads from the hold as untrusted bytes: the port must parse and not be 0, the data must have exactly the expected shape, the port must still be free; anything else is "gone", and its handles are closed:

`user/src/bin/net.rs:1100-1114`
```rust
        for (udp, name, (data, handles)) in held {
            let port = name.split_once('.').and_then(|(_, port)| port.parse::<u16>().ok()).filter(|&port| port != 0);
            let back = match (port, &data[..], &handles[..]) {
                (Some(port), &[six @ (0 | 1)], &[channel]) if udp => {
                    let free = !self.sockets.iter().flatten().any(|socket| socket.port == port);
                    match self.sockets.iter().position(Option::is_none).filter(|_| free) {
                        Some(slot) => {
                            let socket = Socket { port, channel, six: six == 1 };
                            self.sockets[slot] = Some(socket);
                            sockets += 1;
                            true
                        }
                        None => false,
                    }
                }
```

Rust note: `&[six @ (0 | 1)]` is a *slice pattern*: it matches a slice of exactly one element, and only if that element is 0 or 1, binding it to `six`. One `match` checks the shape and the values at once.

At the end it says what it did: `[net] taken back from the last one: sockets {sockets}, listeners {listeners}; gone {lost}` (`user/src/bin/net.rs:1058`).

A TCP connection cannot survive: its channel closes without a word. The client library now reads that as "no network": in Rust `NetError::Unreachable(PeerClosed)`, and in C:

`libc/src/sockets.rs:99-101`
```rust
        // The network service is not there, or went away - and with it
        // every connection (K59): its sockets and listeners come back.
        NetError::Unreachable(Error::PeerClosed) => ENETDOWN,
```

(Before this, libc said EIO.) To test a crash without crashing, net.admin may send `RESTART` (`abi::net` 15): the service answers and ends, and init starts another. And init now lets go of a service's hold once it gives up on it, so held channels no longer wait for a service that will never come.

### Why this way

From entry 323:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What survives a restart | Sockets and listeners: a port and a channel is all they are | Connections too: their sequence numbers, windows and unacknowledged bytes would have to be kept as they change, at every segment |
| How a lost connection is told | Its channel closed without a word, read as "the network went away" | A STREAM_FAILED from the new service: a hold message per connection, for a word the closed channel already says |
| A listener's count of connections wanted | Kept again each time it changes | Not kept: a program that had asked would wait for a connection never handed over |

### See it work

`make tcp64-test` (and `aarch64-tcp-test`) types `netsurvive` and requires:

```
[net] asked to end (K59...
[net] taken back from the last one: sockets 2, listeners 1; gone 0
[netsurvive] 13 checks, all passed
```

(the test's patterns allow 2 or more sockets, 1 or more listeners, and any number of checks; the numbers shown are entry 323's). netsurvive's checks: two sockets and a listener kept across a RESTART, both ends of a connection told the network went away at a read and a write, a datagram each way afterwards, and a new connection to the same port taken by the same listener without its program asking again.

### Read more

- [323 Sockets that outlive the network service, and TLS 1.3](../docs/journal/323-net-8.md)

## TLS 1.3

### The idea

**TLS** (Transport Layer Security, version 1.3 in RFC 8446) makes a TCP connection private and authentic. In one round trip:

- **Key exchange.** Each side makes a fresh key pair (here **X25519**, elliptic-curve Diffie-Hellman) and sends its public half in its hello. Each combines its own private half with the other's public half and gets the same **shared secret**, which an eavesdropper cannot compute.
- **Key schedule.** From the shared secret and a hash of every handshake message so far (the **transcript**), **HKDF** derives a tree of secrets: handshake traffic keys, then application traffic keys. Mixing in the transcript ties the keys to exactly this conversation.
- **Authentication.** The server sends its **certificate** (its public key, signed by an issuer, up a **chain** to a **trust anchor** the client already has) and signs the transcript with the certificate's key (**CertificateVerify**). The client checks the chain, the signature, and that the certificate names the host it meant to reach.
- **Finished.** Each side sends an HMAC over the transcript; if anything in the handshake was changed in flight, the HMACs differ.
- **Records.** Data then travels in records sealed with an **AEAD** cipher (here AES-128-GCM or ChaCha20-Poly1305): encrypted and authenticated together. Each record's **nonce** is the key's fixed IV XOR the record's sequence number, so a nonce is never used twice under one key.

```
  client (tlsget)                                     server
  ---------------                                     ------
  ClientHello: random, X25519 share,
     suites, server name           ------------->
                                                  ServerHello: random, X25519 share
                                     [handshake keys from here on]
                                                  {EncryptedExtensions}
                                                  {Certificate: leaf, intermediates}
                                                  {CertificateVerify: signature}
                                   <------------- {Finished}
  check chain, name, signature, Finished
  {Finished}                       ------------->
                                     [application keys from here on]
  [GET / HTTP/1.0]                 <------------> [HTTP/1.0 200 ok ...]
  {close_notify}                   <------------> {close_notify}

  {...} sealed with handshake keys; [...] sealed with application keys
```

### An analogy

Two people who have never met agree a secret by each mixing their own private paint colour into a shared public base and swapping the mixtures; each adds their private colour again and both end with the same colour, which an onlooker who saw only the swapped mixtures cannot make. The certificate is a passport: a photo (the key) stamped by an authority you trust (the chain), with the name you expected (the host name). Where it stops: a passport is checked by eye; here every byte is checked, and a passport stamped by someone who is not an authority must count for nothing (this was a real bug, below).

### How TheTaaJ does it

**K37.** The `tls` crate is **bytes in, bytes out**:

`tls/src/lib.rs:1-6`
```rust
//! TLS 1.3 (RFC 8446; K37): a connection's two ends, client and server,
//! as bytes in and bytes out - no channels, no clock, no randomness of
//! its own: whoever uses it gives it the bytes that came, sends the
//! bytes it has, and gives it random bytes and the time to start with.
//! So all of it runs on the host, against RFC 8448's trace and against
//! OpenSSL, and on the machine over `taaj::net`'s TCP.
```

This is the same *sans-I/O* shape as the `net` crate's TCP earlier in this chapter, and for the same reason: a test can feed it the exact bytes of RFC 8448's example trace and compare what comes out, byte for byte.

The handshake is a state machine; a message in the wrong state is an error:

`tls/src/lib.rs:266-283`
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    // A client's.
    WaitServerHello,
    WaitEncryptedExtensions,
    WaitCertificateOrRequest,
    WaitCertificate,
    WaitCertificateVerify,
    WaitServerFinished,
    // A server's.
    WaitClientHello,
    WaitClientFinished,
    // Either's.
    Connected,
    Failed(Error),
}
```

The key schedule (`tls/src/keys.rs`) is HKDF over HMAC-SHA-256, and every intermediate secret is wiped as soon as it has been used:

`tls/src/keys.rs:103-113`
```rust
/// The handshake secret, from the X25519 shared secret.
/// `shared`: the key exchange's secret - 32 bytes for X25519 and
/// P-256, 64 for X25519MLKEM768 (ML-KEM's and X25519's, mlkem-1).
pub fn handshake_secret<S: Suite>(shared: &[u8]) -> [u8; HASH] {
    let mut early = extract::<S>(&[0; HASH], &[0; HASH]);
    let mut derived = derive_secret::<S>(&early, b"derived", &S::sha256(&[]));
    let secret = extract::<S>(&derived, shared);
    wipe(&mut early);
    wipe(&mut derived);
    secret
}
```

Wiping must survive the optimiser, which would otherwise delete stores to memory that is never read again:

`tls/src/keys.rs:53-61`
```rust
/// Overwrites `bytes` with zeros in a way the compiler keeps: a secret
/// no longer needed is not left in memory.
pub fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: a valid, aligned, exclusive reference to one byte.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}
```

The connection's own secrets are wiped when it is dropped (`impl Drop for Side`, `tls/src/lib.rs:238-249`): Rust's `Drop` runs on every path out, so no early return can forget it.

Each record's nonce:

`tls/src/keys.rs:185-196`
```rust
    /// The nonce of the next record (5.3). None at the last number
    /// (2^64 - 1), which may not be used: the connection must end.
    fn nonce(&self) -> Option<[u8; 12]> {
        if self.sequence == u64::MAX {
            return None;
        }
        let mut nonce = self.iv;
        for (byte, number) in nonce[4..].iter_mut().zip(self.sequence.to_be_bytes()) {
            *byte ^= number;
        }
        Some(nonce)
    }
```

and the key is changed (KeyUpdate) well before AES-GCM's safe limit:

`tls/src/keys.rs:153-156`
```rust
/// Records protected with one key before its sender moves to a new one
/// (5.5: AES-GCM's limit is 2^24.5 full records; ChaCha20-Poly1305's far
/// above). A sender at this many sends KeyUpdate.
pub const RECORDS_PER_KEY: u64 = 1 << 24;
```

**Certificates** (`tls/src/x509.rs`) are DER read strictly, Ed25519 only. The host name is checked as RFC 6125 says, from the subject alternative names alone, with a wildcard only as the whole first label:

`tls/src/x509.rs:538-542`
```rust
    /// Whether `name` - a DNS name, or an IPv4 address written as one -
    /// is one of its subject alternative names (RFC 6125: no falling back
    /// on the common name; a wildcard only as the whole first label, for
    /// exactly one label, under at least two).
    pub fn names_host(&self, name: &str) -> bool {
```

The chain check holds the bug a second reader found. An anchor may be the server's own certificate (**pinned**); but the first version also let a pinned leaf act as an *issuer*, so its key could sign a certificate for any name and the client took it. Now a pinned leaf trusts only itself, and an anchor signs only if it is a CA allowed to sign certificates:

`tls/src/x509.rs:608-628`
```rust
        // A certificate pinned: the leaf itself is trusted.
        if self.roots.iter().any(|root| root == leaf_der) {
            return Ok(leaf.key);
        }
        let anchors: Vec<Certificate> = self.roots.iter().filter_map(|root| Certificate::parse(root).ok()).collect();
        let mut below = leaf;
        // How many intermediates are below the certificate looked at next.
        let mut intermediates = 0usize;
        let mut used = [false; INTERMEDIATES_MAX];
        loop {
            // An anchor that signed it.
            // As an issuer, an anchor must be a CA: a pinned leaf trusts
            // only itself (above), never what its key signs.
            let anchored = anchors.iter().any(|anchor| {
                anchor.subject == below.issuer
                    && anchor.ca
                    && anchor.key_usage.is_none_or(|(_, sign_certificates)| sign_certificates)
                    && anchor.current(now)
                    && anchor.path_length.is_none_or(|most| intermediates <= usize::from(most))
                    && below.signed_by::<S>(&anchor.key)
            });
```

The same review found that a record in the clear was allowed 256 bytes too many (that slack belongs to protected records only):

`tls/src/lib.rs:665-670`
```rust
            // A protected record may be 256 bytes longer than its
            // content; one in the clear, not (5.1, 5.2).
            let protected = header[0] == APPLICATION_DATA && self.read.is_some();
            if length > RECORD_MAX + if protected { 256 } else { 0 } {
                break Err(Alert::RecordOverflow);
            }
```

and that EncryptedExtensions were not checked: now an extension the client did not offer, or one that belongs only in the hellos (`NOT_ENCRYPTED`), is refused (`tls/src/lib.rs:649-660`).

The cryptography is a type parameter: `Connection<crypto::Ours>` or `Connection<crypto::Audited>` (chapter 16 explains the two). The program `tlsget` uses the audited libraries, as the rule for real secrets says, and gets its randomness from the kernel:

`user/src/bin/tlsget.rs:77-87`
```rust
    let mut random = [0u8; CLIENT_RANDOM];
    if taaj::random(&mut random).is_err() {
        eprintln!("tlsget: no random numbers from the kernel: no secret can be made");
        return 1;
    }
    let now = (taaj::realtime_ns() / 1_000_000_000) as i64;
    let config = ClientConfig { name: String::from(name), trust: Trust::Anchors(anchors), now, random };
    let Some(mut tls) = Connection::<crypto::Audited>::client(config) else {
        eprintln!("tlsget: {name} is not a name a certificate can have");
        return 2;
    };
```

Note `now`: certificate validity needs the right time, which is one more reason the network time of K156 matters.

### Why this way

From entry 323:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The crate's shape | Bytes in and out, no I/O | Over `taaj::net` directly: then neither the host tests nor RFC 8448's trace could drive it |
| Certificates | Ed25519 only, checked strictly | RSA and ECDSA now: big-number and P-256 arithmetic, not in either suite; such a server is refused with UnsupportedCertificate |
| HelloRetryRequest | Refused (HandshakeFailure) | Answered: the client offers X25519 with its share, so only a cookie could be asked for, and no server tested asks for one |
| A CertificateRequest | Answered with no certificate, as the standard allows | Refused: a server that would go on without one could not be reached |

### See it work

`make tcp64-test` (and `aarch64-tcp-test`) starts `openssl s_server -tls1_3` on the host with the Ed25519 chain in `tls/tests/certs`, types `tlsget 10.0.2.2 PORT taaj.test root.der`, and requires:

```
tlsget: TLS 1.3 with taaj.test, Aes128Gcm; its certificate checked
HTTP/1.0 200 ok
tlsget: N bytes, and the server closed it in order
```

(the cipher may be `Aes128Gcm` or `ChaCha20Poly1305`). Entry 323 also gives, by hand, `tlsget 10.0.2.2 4433 other.test root.der`, which must say `tlsget: refused: a certificate that is not good, or not for this name`.

Host: `cd tls && cargo test --features audited`: RFC 8448's trace byte for byte, a client and a server of the crate talking, refused chains, every byte of a ServerHello and a leaf flipped, and, in `tls/tests/openssl.rs`, both directions against OpenSSL.

### Read more

- [323 Sockets that outlive the network service, and TLS 1.3](../docs/journal/323-net-8.md)
- Chapter 16, [Security](16-security.md), for the two crypto suites and constant-time code.

## SSH: running a command on another machine

### The idea

SSH is how one machine runs a command on another over a network that nobody trusts. Three layers, each in its own RFC: the **transport** (RFC 4253) agrees on algorithms, makes shared keys by a key exchange, and from then on seals every packet; **authentication** (RFC 4252) proves who the user is, here by a signature with the user's private key; the **connection** (RFC 4254) carries channels inside the one connection, each with its own flow control, and the first of them, a *session*, runs one command and brings back its output, its errors and its exit status.

The server proves who it is by signing the key exchange with its host key. That proves the key, not the machine: the client has to know which key belongs to which host. OpenSSH keeps that list in `known_hosts`, and so does TheTaaJ's `ssh`: a host it has not seen is refused unless told to take the key and write it down, and a host whose key has changed is refused always. It reads the file as OpenSSH writes it: names as they are, patterns with `*`, `?` and `!`, and hashed names (`|1|salt|hash`, an HMAC-SHA1 of the name, which Debian and Ubuntu write by default so that the file does not list where its owner goes).

A server may ask for a **new key exchange** part way through, at its RekeyLimit: an exchange like the first, under the keys in use, that gives new keys. `ssh` takes part whenever asked; the server must sign it with the same host key, and what the program has to send meanwhile waits for the new keys.

### An analogy

A sealed envelope service between two offices. First the two clerks agree on a cipher and, by a trick that nobody watching can follow, on a key only they know; the far clerk stamps the agreement with the office seal, which the near clerk compares with a list of seals it keeps. Then the near clerk shows a signed letter of introduction for the person who wants the work done. Then the work goes back and forth in numbered envelopes, never more at a time than the other desk has said it has room for.

### How TheTaaJ does it

The `ssh` crate is bytes in and bytes out, as the `tls` crate is: `Client::new` takes the user, the command, an Ed25519 identity and 32 random bytes, and has its version line and KEXINIT ready to send; `receive` takes what came; `take_output` gives what to send. Between the key exchange and anything else it stops: `host_key()` returns the server's key, already checked against its signature on the exchange hash, and nothing more is sent until the caller calls `trust_host_key()`. So the decision about known_hosts is the program's, and the crate can be driven on the host by tests and on the machine by `user/src/bin/ssh.rs`.

What it speaks: the key exchange `mlkem768x25519-sha256` (ML-KEM-768 and X25519 together, OpenSSH 9.9's default) and `curve25519-sha256`; the ciphers `chacha20-poly1305@openssh.com` and `aes256-gcm@openssh.com`, both AEAD, so no separate MAC; `ssh-ed25519` host keys and user keys. The strict key exchange that OpenSSH 9.6 added against the Terrapin attack is on: during the first exchange any message but its own ends the connection, and the packet counters start again at zero after NEWKEYS.

The ChaCha20 cipher is OpenSSH's own construction, not RFC 8439's AEAD: two keys, one for the 4-byte length alone and one for the rest, the packet's sequence number as Bernstein's 8-byte nonce, Poly1305 over the whole sealed packet. The crypto suites gained the two pieces it is built from, `chacha20_djb_xor` and `poly1305`, in ours and in the audited one (Monocypher's `crypto_chacha20_djb` and `crypto_poly1305`).

The channel has its window both ways. The server may send at most 2 MiB that the program has not yet taken; when the program takes its output and at least half the window is free again, the client sends WINDOW_ADJUST. Input goes no faster than the server's window, in pieces no larger than its maximum packet.

```
ssh [-v] [-n] [-i KEY] [-p PORT] [-o StrictHostKeyChecking=yes|accept-new] [-o UserKnownHostsFile=FILE] [-o SendEnv=NAME] [USER@]HOST COMMAND...
```

When `ssh`'s input is a file or another program, it goes to the command, and EOF follows its end. When the input is the keyboard, or with `-n`, the command gets EOF at once, because there is no terminal yet. That is enough for **git over SSH** (git-ssh-1). git starts `ssh HOST "git-upload-pack 'PATH'"` with its pack on ssh's input, and passes `-o SendEnv=GIT_PROTOCOL`, which `ssh` accepts and sends nothing for. On the other side, TheTaaJ's `sshd` runs `git-upload-pack`, `git-receive-pack` and `git-upload-archive` as `git upload-pack` and so on, as gitlab-shell and Gitea do, so git stays one program. One fix in the C library came with it. A program that has read part of its own standard input, as `git receive-pack` reads a pack's 12-byte header, passes the bytes it already holds to the program it starts on the same input, as it already did for a pipe.

**Which terminal name goes where (term-taaj-1).** TheTaaJ's own terminal is `TERM=taaj`, an entry only TheTaaJ has (chapter 11). So the two directions differ. Coming in to TheTaaJ's `sshd`, the client's TERM from pty-req is kept: the output is drawn by the client's terminal, and its own name says what that terminal understands. A client that sends no name gets `taaj`. Going out, TheTaaJ's `ssh` is to send `xterm-256color` (`ssh::REMOTE_TERM`), because the far machine's terminfo will not have `taaj`, and TheTaaJ's terminal does xterm's sequences (line drawing shows as letters: `NCURSES_NO_UTF8_ACS=1` there draws boxes as UTF-8). `ssh` asks for no terminal yet, so that name waits for its pty-req.

### Why this way

From the ssh-1 journal entry:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The crate's shape | Bytes in and out, stopping for the host key | Over `taaj::net` directly: no host tests; a callback for the host key: the program would have to give the crate its file service |
| Ciphers | Two AEADs only | CTR with HMAC: more code, and every OpenSSH since 6.5 has ChaCha20 |
| Unknown host | Refused, unless `accept-new` | Taking it silently: the first connection would be the one an attacker in the middle wants |
| Padding | Random, from a ChaCha20 generator seeded once | Zeros: allowed for AEADs, but OpenSSH sends random and so does this |

### See it work

`make ssh64-test` starts an sshd of its own on the host (no root: a configuration, host key and authorized_keys in a temporary directory, on a free port), and types on the machine an `ssh` to a host it does not know (refused), the same with `-o StrictHostKeyChecking=accept-new` (the key added, `uname -s` run), again now that the key is known, with a key sshd does not have (refused), and to a second sshd whose key is not the one known_hosts has for its port (refused, even with `accept-new`). Without an sshd it says so and passes over.

`make git-ssh64-test` (and `aarch64-git-ssh-test`) does both directions. TheTaaJ's git and `ssh` clone, push and fetch at an OpenSSH sshd on the host. The host's git pushes 300 KB of random bytes to TheTaaJ's `sshd`, then clones, runs `ls-remote` and `archive --remote` there. The host's `git fsck --strict` checks both repositories.

Host: `cd ssh && cargo test --release --features audited`: the client against a server made in the tests from the crate's pieces (every method and cipher, the windows, strictness, refusals, streams changed at random), known answers made by `ssh/tests/make-vectors.py` with Python's `cryptography`, and in `ssh/tests/openssh.rs` the client against sshd.

### Read more

- The ssh-1 journal entry in [docs/journal](../docs/journal/).
- Chapter 16, [Security](16-security.md), for the two crypto suites and constant-time code.

## Settings kept across a boot: /etc/network

### The idea

An address set by hand (settings-net-1's `route address N ...`, the Settings app's Network page) lives in the network service's memory. Started again, or after a boot, the machine would ask DHCP again. Since net-keep-1, an administrator can **keep** an interface's setting: it is written to `/etc/network`, one line per card, and the service applies it at every start.

### An analogy

A note taped inside a desk drawer, saying "this desk's phone is extension 250". A new person at the desk reads it, and does not ask the switchboard for a number. The note names the desk, not the person: a card is found by its MAC address, whatever slot it is in.

### How TheTaaJ does it

- **The file.** `/etc/network` holds lines like `interface 52:54:00:12:34:56 address 10.0.2.50/24 router 10.0.2.2 dns 10.0.2.3 route 10.77.0.0/16 via 10.0.2.2`. `net::kept` reads it strictly. A line that does not read (an unknown word, an address twice, a control character, more than 8 KiB) makes the whole file **damaged**. A line that reads but that no machine can have (a router off its network) is **invalid**: only that line is skipped.
- **Written as `/etc/firewall` is.** The writer is `taaj::net::keep_interface`, used by `route` and the Settings page. It:
  1. asks the service (KeepReady, 44) whether it has read the file;
  2. takes the interface's setting from the service;
  3. merges it into the file (`Kept::keep_card`);
  4. reads the new text back with the service's parser;
  5. writes the last good copy `/etc/network.good`, then the file, each as `/etc/network.new` renamed.

  Only an administrator's session can write `/etc`, and only `net.admin` can change an address.
- **Read at start, and when a card comes.**
  - At start: the file, waiting at most 3 s for the file service. Damaged, its last good copy; that damaged too, nothing (every card DHCP's).
  - Each card's line is applied at that card's addressing point. The card gets its address, router, name server and routes, and **no DHCP client at all**: a kept interface is never renewed and never asked about.
  - A card whose line is missing or invalid asks DHCP (the invalid line is said in the log).
  - A USB adapter plugged in later: the file is read again for it.
  - The Wi-Fi station's line is always skipped, since one address would be taken on every network it joins.
- **Not read yet.**
  - If the file service did not answer, the service tries again every 10 s, and gives up after 2 minutes.
  - Until then, address and route changes are refused (TIMED_OUT); otherwise the late read would overwrite them.
- **A restart of the service** (K59) keeps what was live, not what the file says. Each fixed card's way is in init's hold as `manual.N`: by hand (with the setting) or DHCP's. It is checked again when taken back.
- **Commands.**
  - `route address N A/P [via R] [dns S] trial 0 --keep`: set at once, untried. If this cuts the machine off, it does so at every boot: the way back is a recovery start and `rm /etc/network /etc/network.good`.
  - `route address N keep --keep`: a trial confirmed, then kept.
  - `route address N dhcp trial 0 --keep`: the line taken away.
  - `route address N save`: the live setting kept.
  - `route add|del ... --keep`: routes are kept with an address by hand.
  - `--keep` on a trial is refused.
  - The Settings page's Keep (after the 20 s trial) keeps the setting in the file too.

### Why this way

| Choice | Taken | Not taken |
|---|---|---|
| Where | A file in `/etc`, as `/etc/firewall` | A guarded setting: a value is 256 bytes at most, and a file gives the strict parse with a last good copy |
| Keyed by | The card's MAC | The interface number: a USB adapter's number depends on when it was plugged in |
| Damage | The last good copy, else DHCP | No network: a typo must never cut a machine off |
| Kept interfaces | No DHCP client | DHCP alongside: a renewal must never touch an address set by hand |

### See it work

`make netkeep64-test` (kernel64/scripts/netkeep-test.sh) runs five boots on one disk, wired to `netkeep-wire.py`, a router, name server and DHCP server written in Python that notes what it was asked:

1. The address is kept. `netsurvive` restarts the service, and the address comes back from the hold.
2. After a reboot the address is back by hand: `ping 10.0.2.2` is answered, `cnet resolve taaj.test` resolves through 10.0.2.3, and DHCP is never asked. The Wi-Fi station's line is skipped, and keeping its address is refused.
3. The host damages the file and gives the last good copy an invalid line: the machine says so and takes DHCP's address. The address is kept again, then the interface goes back to DHCP.
4. After a reboot the interface is DHCP's.
5. A USB adapter plugged in after the start gets the line the host wrote for it.

### Read more

- [net-keep-1: network settings kept across a boot](../docs/journal/NNN-net-keep-1.md)
- `docs/design/net-keep.md`

## Summary

- The `net` crate is the whole protocol stack (Ethernet, ARP, IPv4, IPv6, ICMP, UDP, TCP, DHCP, DNS, NTP, HTTP parsing) with no I/O and no clock of its own, so it is tested on the host, two stacks on one simulated wire. The network service (`user/src/bin/net.rs`) is the only program that drives it.
- Card drivers (virtio-net, e1000 family) are ordinary programs speaking `abi::nic`; frames pass through shared rings with a doorbell only when the consumer sleeps, and each side checks the other's positions.
- A socket is a channel to the network service. Back-pressure is "not reading": a full channel or ring holds the sender up, and TCP's window tells the other machine.
- TCP follows RFC 9293 with RFC 6298's timer, Reno's congestion window, window scale, timestamps, SACK with RFC 6675's loss rule, and keepalive. A promised window is never taken back.
- Offloads (checksums, 16 KiB TSO) are hints next to the frame; a wire without them does the work in software. What QEMU's cards actually do differed from what the manuals say, and each bug was found in packet dumps.
- The link is checked each second; DHCP is asked again when it returns. Routing picks the longest prefix, then set routes, networks and defaults, across up to four interfaces.
- IPv6 lives beside IPv4 through `enum Ip`: link-local and SLAAC addresses from EUI-64, DAD, router solicitations, solicited-node groups, dual sockets.
- Sockets and listeners survive a restart of the network service through init's hold; connections cannot, and clients are told "the network went away" (ENETDOWN in C).
- The time can be set from NTP, but only by a holder of the system handle with WRITE.
- TLS 1.3 is a bytes-in, bytes-out crate checked against RFC 8448 and OpenSSL; its certificates are Ed25519, its secrets are wiped, and a second reader's review found real bugs in the chain check.
- SSH is a bytes-in, bytes-out client: ML-KEM-768 with X25519, ChaCha20-Poly1305 or AES-256-GCM, Ed25519 keys, one command per connection, known_hosts checked strictly.

## Glossary

- **ACK**: a TCP segment, or flag, saying how far the receiver has everything.
- **AEAD**: a cipher that encrypts and authenticates in one step (AES-GCM, ChaCha20-Poly1305).
- **ARP**: asks "who has this IPv4 address?" on the local wire, and remembers the MAC address that answers.
- **Back-pressure**: a slow receiver slowing the sender, here by not reading its channel.
- **Certificate chain**: a server's certificate, the intermediates that signed it, up to a trust anchor.
- **Checksum offload**: the card finishes or checks TCP/UDP checksums.
- **Congestion window**: how much TCP lets be in flight because of the network, apart from the receiver's window.
- **DAD**: Duplicate Address Detection, IPv6's "does anyone already have this address?".
- **DHCP**: the protocol that gives a machine its address, router and DNS server.
- **Doorbell**: a message that wakes a ring's consumer, sent only when it said it sleeps.
- **Dual socket**: an IPv6 socket that also reaches IPv4 machines, as `::ffff:a.b.c.d`.
- **EUI-64**: an IPv6 interface id made from a MAC address, with `ff:fe` in the middle.
- **Hold**: what init keeps for a service across its restarts (K146), used here for sockets and listeners.
- **HKDF**: the key-derivation function TLS 1.3 builds its key schedule from.
- **Interface**: one card with its address, prefix and router, in the stack.
- **Karn's rule**: never time a round trip on a segment that was sent again.
- **Keepalive**: probes on a long-quiet TCP connection, to find a peer that has gone.
- **Link-local address**: an IPv6 address in `fe80::/64`, valid on one wire only.
- **Longest prefix match**: the routing rule that the most specific route wins.
- **MSS**: maximum segment size, the most TCP data one segment carries.
- **Neighbour Discovery**: IPv6's replacement for ARP and router finding, over ICMPv6.
- **Nonce**: a number used once per key; in TLS 1.3, the IV XOR the record number.
- **NTP/SNTP**: the protocol that gets the time from a server; the offset is the average of the two legs.
- **Pinned certificate**: a server's own certificate trusted directly; it trusts only itself.
- **Ring**: a circular buffer in memory two programs share, with a head and a tail position.
- **RTO**: TCP's retransmission timeout, from the measured round trip and its variation.
- **SACK**: selective acknowledgment, the blocks a receiver has past a gap.
- **Sans-I/O**: a protocol library that does no I/O itself; the caller feeds it bytes and time.
- **SLAAC**: stateless address autoconfiguration, an IPv6 address made from a router's prefix and the interface id.
- **Solicited-node group**: the multicast group `ff02::1:ffXX:XXXX` where "who has this address?" is asked.
- **Timestamps option**: each TCP segment carries the sender's clock and echoes the other's.
- **TLS 1.3**: the protocol that makes a TCP connection private and authentic (RFC 8446).
- **Trust anchor**: a certificate the client already trusts, given to `tlsget` as a file.
- **TSO**: TCP segmentation offload, the card cutting one large segment into frames.
- **Window scale**: a shift, said in the SYN, by which every later TCP window is read.
- **X25519**: the elliptic-curve Diffie-Hellman key exchange TLS uses here.
