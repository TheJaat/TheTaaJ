//! keyring (K182): every request and the answer, written and read back
//! as the same request - the test that would have found the generator's
//! `message` field shadowing `decode`'s input (Sign read as nothing).

use crate::keyring::*;

fn round(request: Request, out: &mut [u8]) {
    let n = match request {
        Request::Version(m) => m.encode(out),
        Request::Ping(m) => m.encode(out),
        Request::Make(m) => m.encode(out),
        Request::Open(m) => m.encode(out),
        Request::List(m) => m.encode(out),
        Request::Forget(m) => m.encode(out),
        Request::Unlock(m) => m.encode(out),
        Request::Lock(m) => m.encode(out),
        Request::State(m) => m.encode(out),
        Request::Hibernate(m) => m.encode(out),
        Request::Seal(m) => m.encode(out),
        Request::Unseal(m) => m.encode(out),
        Request::Sign(m) => m.encode(out),
        Request::Public(m) => m.encode(out),
        Request::Derive(m) => m.encode(out),
        Request::Describe(m) => m.encode(out),
        Request::SignBlock(m) => m.encode(out),
        Request::Import(m) => m.encode(out),
        Request::WaitUnlocked(m) => m.encode(out),
        Request::Session(m) => m.encode(out),
        Request::Rewrap(m) => m.encode(out),
        Request::Retire(m) => m.encode(out),
        Request::TpmSeal(m) => m.encode(out),
        Request::TpmForget(m) => m.encode(out),
        Request::TpmUnlock(m) => m.encode(out),
        Request::HibernateUser(m) => m.encode(out),
        Request::WaitUser(m) => m.encode(out),
        Request::VolumeKey(m) => m.encode(out),
        Request::WrapVolume(m) => m.encode(out),
        Request::UnwrapVolume(m) => m.encode(out),
        Request::Join(m) => m.encode(out),
        Request::Fresh(m) => m.encode(out),
        Request::SignMemory(m) => m.encode(out),
        Request::TpmNext(m) => m.encode(out),
        Request::KernelUp(m) => m.encode(out),
        Request::KernelBack(m) => m.encode(out),
        Request::TpmForgetNext(m) => m.encode(out),
        Request::KernelSettle(m) => m.encode(out),
    }
    .expect("fits");
    assert_eq!(Request::decode(&out[..n]), Some(request), "{request:?}");
    // One byte short is not the request (for those with a field), nor is
    // one byte more for those whose last field has a fixed size.
    assert_ne!(Request::decode(&out[..n.saturating_sub(1)]), Some(request));
}

#[test]
fn every_keyring_request_reads_back_as_itself() {
    let mut out = [0u8; 512];
    for request in [
        Request::Version(Version { version: 1 }),
        Request::Ping(Ping),
        Request::Make(Make { kind: 3, name: "disk" }),
        Request::Make(Make { kind: 1, name: "" }),
        Request::Open(Open { name: "disk" }),
        Request::List(List),
        Request::Forget(Forget { name: "old" }),
        Request::Unlock(Unlock { passphrase: b"a passphrase" }),
        Request::Lock(Lock),
        Request::State(State),
        // keyd-hibernate-1 (K245): its 16-byte salt (TheJat-WSL's yes,
        // mailbox 30).
        Request::Hibernate(Hibernate { salt: &[0x5A; 16] }),
        Request::Seal(Seal { aad: b"bound", data: b"secret" }),
        Request::Seal(Seal { aad: b"", data: b"" }),
        Request::Unseal(Unseal { aad: &[7; 255], sealed: &[1; 41] }),
        Request::Sign(Sign { data: b"a package" }),
        Request::Sign(Sign { data: b"" }),
        Request::Public(Public),
        Request::Derive(Derive { kind: 1, context: b"disk 1" }),
        Request::Describe(Describe),
        Request::SignBlock(SignBlock { context: "TheTaaJ package 1", digest: &[9; 32] }),
        Request::SignBlock(SignBlock { context: "", digest: b"" }),
        Request::Import(Import { kind: 1, name: "volume", secret: &[9; 32] }),
        Request::WaitUnlocked(WaitUnlocked { name: "volume" }),
        Request::WaitUnlocked(WaitUnlocked { name: "" }),
        // Version 3 (users-4): a ring per user.
        Request::Session(Session { user: 1001, password: b"ann's password" }),
        Request::Session(Session { user: u32::MAX, password: b"" }),
        Request::Rewrap(Rewrap { user: 1002, password: b"new" }),
        Request::Retire(Retire { user: 1001 }),
        Request::TpmSeal(TpmSeal),
        Request::TpmForget(TpmForget),
        Request::TpmUnlock(TpmUnlock),
        Request::HibernateUser(HibernateUser { salt: &[7; 16], user: 1001 }),
        Request::WaitUser(WaitUser { user: 1001 }),
        Request::VolumeKey(VolumeKey { user: 1001, volume: b"sixteen byte id!" }),
        Request::WrapVolume(WrapVolume { volume: b"sixteen byte id!", master: &[9; 32] }),
        Request::UnwrapVolume(UnwrapVolume { volume: b"sixteen byte id!", wrapped: &[9; 72] }),
        Request::Join(Join { user: 1001 }),
        Request::Fresh(Fresh { h: &[3; 32] }),
        Request::Fresh(Fresh { h: &[4; 64] }),
        Request::SignMemory(SignMemory { length: 12 << 20 }),
        // j102-reseal-1: a kernel's SHA-256.
        Request::TpmNext(TpmNext { kernel: &[0x9C; 32] }),
        // j102-kernel-1: a slot, and its file's SHA-256.
        Request::KernelUp(KernelUp { slot: b'b', kernel: &[0x9D; 32] }),
        Request::KernelBack(KernelBack { slot: b'a', kernel: &[0x9E; 32] }),
        Request::TpmForgetNext(TpmForgetNext),
        // j102-kernel-1, second review: as KernelUp.
        Request::KernelSettle(KernelSettle { slot: b'a', kernel: &[0x9F; 32] }),
    ] {
        round(request, &mut out);
    }
    let n = Answer { status: 12, data: b"x" }.encode(&mut out).unwrap();
    assert_eq!(Answer::decode(&out[..n]), Some(Answer { status: 12, data: b"x" }));
    // The numbers and handles idl/keyring.idl gives.
    assert_eq!((OP_SEAL, OP_SIGN, OP_DERIVE, Derive::HANDLES, Make::HANDLES, Sign::HANDLES), (16, 18, 20, 2, 2, 1));
    // Version 2: keyring-pq-1's SignBlock and K184's Import and
    // WaitUnlocked, one version.
    assert_eq!((OP_SIGN_BLOCK, SignBlock::HANDLES), (22, 1));
    assert_eq!((OP_IMPORT, OP_WAIT_UNLOCKED, Import::HANDLES, WaitUnlocked::HANDLES), (23, 24, 1, 1));
    // Version 3 (users-4): Session gives the answer and the ring's channel.
    assert_eq!((Session::OP, Rewrap::OP, Retire::OP, Session::HANDLES, Rewrap::HANDLES, Retire::HANDLES), (25, 26, 27, 2, 1, 1));
    // Version 4 (k182-3): the system ring's copy sealed to the TPM.
    // Version 10 (bt-keyring-1): keyring.bluetooth, no request new.
    // Version 11 (j102-reseal-1): keyring.kernels and TpmNext.
    // Version 12 (k218-wifi-1): keyring.wifi, no request new.
    // Version 13 (j102-kernel-1): KernelUp, KernelBack, TpmForgetNext
    // and KernelSettle, and status 14 NOT_YET.
    // Version 14 (ecdsa-keyd-1): kind 5, sign-p256; no request new.
    // Version 15 (k218-eap-2): keyring.wifi's wifi.eap.* keys P-256 too,
    // signing a TLS 1.3 client CertificateVerify's content alone; no
    // request new.
    assert_eq!(VERSION, 15);
    assert_eq!((TpmNext::OP, TpmNext::HANDLES), (39, 1));
    assert_eq!((KernelUp::OP, KernelBack::OP, TpmForgetNext::OP), (40, 41, 42));
    assert_eq!((KernelUp::HANDLES, KernelBack::HANDLES, TpmForgetNext::HANDLES), (1, 1, 1));
    assert_eq!(Request::decode(&[42]), Some(Request::TpmForgetNext(TpmForgetNext)));
    assert_eq!(TpmForgetNext::decode(&[42, 0]), None);
    // The second review's KernelSettle, in version 13 too.
    assert_eq!((KernelSettle::OP, KernelSettle::HANDLES), (43, 1));
    assert_eq!((TpmSeal::OP, TpmForget::OP, TpmUnlock::OP, TpmSeal::HANDLES, TpmForget::HANDLES, TpmUnlock::HANDLES), (28, 29, 30, 1, 1, 1));
    assert_eq!(Request::decode(&[30]), Some(Request::TpmUnlock(TpmUnlock)));
    assert_eq!(TpmSeal::decode(&[28, 0]), None);
    // Version 4 (k245-keyd-1): a user's hibernation key, and waiting for them.
    assert_eq!((HibernateUser::OP, WaitUser::OP, HibernateUser::HANDLES, WaitUser::HANDLES), (31, 32, 1, 1));
    assert_eq!(WaitUser::decode(&[32, 1, 0, 0]), None, "a user number is 4 bytes");
    // Version 5 (k184-2): a user's volume key.
    assert_eq!((VolumeKey::OP, VolumeKey::HANDLES), (33, 1));
    // Version 6 (k184-rest-2): a keyd-volume slot wrapped and opened.
    assert_eq!((WrapVolume::OP, UnwrapVolume::OP, WrapVolume::HANDLES, UnwrapVolume::HANDLES), (34, 35, 1, 1));
    // Version 7 (logind-2): Join gives the answer and the ring's channel.
    assert_eq!((Join::OP, Join::HANDLES), (36, 2));
    // Version 8 (keyhost-1): Fresh, the answer alone.
    assert_eq!((Fresh::OP, Fresh::HANDLES), (37, 1));
    // Version 9 (kernel-keyring-1): SignMemory, the answer and the memory.
    assert_eq!((SignMemory::OP, SignMemory::HANDLES), (38, 2));
    // A name that is not UTF-8, and additional data longer than its byte says.
    assert_eq!(Open::decode(&[3, 0xff]), None);
    assert_eq!(Seal::decode(&[16, 5, 1, 2]), None);
}
