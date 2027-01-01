//! The crate's tests: the published examples (Microsoft's Open
//! Specifications blog for SMB 3.1.1's pre-authentication integrity and
//! encryption, and SMB 3.0's keys; MS-NLMP 4.2.4's NTLMv2 values); a
//! server in memory that speaks the protocol and can be made to lie;
//! deterministic fuzzing of every decoder and of the client; and, with
//! SMB_TEST_SERVER set, a real server (the design's interop test).

use crate::client::{Link, Options, Session, CIPHERS};
use crate::keys::{kdf, Preauth, Sealer, Signer, C2S_LABEL, S2C_LABEL, SIGNING_LABEL};
use crate::wire::{self, command, flags, status, Header, HEADER};
use crate::{name, ntlm, spnego, Error, Result};
use std::collections::VecDeque;
use std::string::String;
use std::vec::Vec;

fn hex(text: &str) -> Vec<u8> {
    let text: String = text.split_whitespace().collect();
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

// ---------------------------------------------------------------------
// The published examples.

/// "SMB 3.1.1 Pre-authentication integrity in Windows 10", appendix A.1.
const A1_NEGOTIATE: &str = "FE534D4240000100000000000000800000000000000000000100000000000000FFFE000000000000
00000000000000000000000000000000000000000000000024000500000000003F000000ECD86F32
6276024F9F7752B89BB33F3A70000000020000000202100200030203110300000100260000000000
010020000100FA49E6578F1F3A9F4CD3E9CC14A67AA884B3D05844E0E5A118225C15887F32FF0000
0200060000000000020002000100";
const A1_NEGOTIATE_HASH: &str = "DD94EFC5321BB618A2E208BA8920D2F422992526947A409B5037DE1E0FE8C7362B8C47122594CDE0CE26AA9DFC8BCDBDE0621957672623351A7540F1E54A0426";
const A1_NEGOTIATE_REPLY: &str = "FE534D4240000100000000000000010001000000000000000100000000000000FFFE000000000000
000000000000000000000000000000000000000000000000410001001103020039CBCAF329714942
BDCE5D60F09AB3FB2F000000000080000000800000008000D8DAE5ADCBAED00109094AB095AED001
80004001C00100006082013C06062B0601050502A08201303082012CA01A3018060A2B0601040182
3702021E060A2B06010401823702020AA282010C048201084E45474F455854530100000000000000
60000000700000007C7CC0FD06D6362D02DDE1CF343BFE292900F49750B4AA97934D9C4296B26E51
FD370471B235E15A50DAE15BD5489C87000000000000000060000000010000000000000000000000
5C33530DEAF90D4DB2EC4AE3786EC3084E45474F4558545303000000010000004000000098000000
7C7CC0FD06D6362D02DDE1CF343BFE295C33530DEAF90D4DB2EC4AE3786EC3084000000058000000
3056A05430523027802530233121301F06035504031318546F6B656E205369676E696E6720507562
6C6963204B65793027802530233121301F06035504031318546F6B656E205369676E696E67205075
626C6963204B6579010026000000000001002000010060A3C3B95C3C7CCD51EC536648D9B3AC74C4
83CA5B65385A251117BEB30712E50000020004000000000001000200";
const A1_NEGOTIATE_REPLY_HASH: &str = "324BFA92A4F3A190E466EBEA08D9C110DC88BFED758D9846ECC6F541CC1D02AE3C94A79F36011E997E13F841B91B50957AD07B19C8E2539C0B23FDAE09D2C513";
const A1_SETUP_1: &str = "FE534D4240000100000000000100800000000000000000000200000000000000FFFE000000000000
00000000000000000000000000000000000000000000000019000001010000000000000058004A00
0000000000000000604806062B0601050502A03E303CA00E300C060A2B06010401823702020AA22A
04284E544C4D5353500001000000978208E200000000000000000000000000000000060380250000
000F";
const A1_SETUP_1_HASH: &str = "AC0B0F2B9986257700365E416D142A6EDC96DF03594A19E52A15F6BD0D041CD5D432F8ED42C55E33197A50C9EC00F1462B50C592211B1471A04B56088FDFD5F9";
const A1_SETUP_1_REPLY: &str = "FE534D4240000100160000C00100010001000000000000000200000000000000FFFE000000000000
190000000010000000000000000000000000000000000000090000004800B300A181B03081ADA003
0A0101A10C060A2B06010401823702020AA281970481944E544C4D53535000020000000C000C0038
00000015828AE20D1D8BA31179D008000000000000000050005000440000000A0092270000000F53
005500540033003100310002000C0053005500540033003100310001000C00530055005400330031
00310004000C0053005500540033003100310003000C0053005500540033003100310007000800A1
A1F5ADCBAED00100000000";
const A1_SETUP_1_REPLY_HASH: &str = "2729E3440DFDDD839E37193F6E8F20C20CEFB3469E453A70CD980EEC06B88357 40A73760085633364C8989895ECE81BF102DEEB14D4B7D48AFA76901A7A38387";
const A1_SETUP_2: &str = "FE534D4240000100000000000100800000000000000000000300000000000000FFFE000000000000
1900000000100000000000000000000000000000000000001900000101000000000000005800CF01
0000000000000000A18201CB308201C7A0030A0101A28201AA048201A64E544C4D53535000030000
001800180090000000EE00EE00A80000000C000C00580000001A001A0064000000120012007E0000
001000100096010000158288E2060380250000000FECAC77A5F385A8BF9C38C706EEEDDCD3530055
005400330031003100610064006D0069006E006900730074007200610074006F0072004400520049
0056004500520033003100310000000000000000000000000000000000000000000000000063078E
B639FE03E20A231C3AE3BF23080101000000000000A1A1F5ADCBAED001BC4AD05F223CC90F000000
0002000C0053005500540033003100310001000C0053005500540033003100310004000C00530055
00540033003100310003000C0053005500540033003100310007000800A1A1F5ADCBAED001060004
00020000000800300030000000000000000000000000300000B61FEFCAA857EA57BF1EDCEBF8974B
8E0EBA5A6DFD9D07A31D11B548F8C9D0CC0A00100000000000000000000000000000000000090016
0063006900660073002F005300550054003300310031000000000000000000000000003B9BDFF38F
5EE8F9663F11A0F4C03A78A31204100100000063775A9A5FD97F0600000000";
const A1_SETUP_2_HASH: &str = "0DD13628CC3ED218EF9DF9772D436D0887AB9814BFAE63A80AA845F36909DB7928622DDDAD522D9751640A459762C5A9D6BB084CBB3CE6BDADEF5D5BCE3C6C01";
const A1_SETUP_2_REPLY: &str = "FE534D4240000100000000000100800009000000000000000300000000000000FFFE000000000000
1900000000100000EBE146DA120BA25FC3376A49DFE31BC10900000048001D00A11B3019A0030A01
00A3120410010000003B453CDC3524164200000000";

#[test]
fn preauth_integrity_as_published() {
    let mut connection = Preauth::new();
    connection.update(&hex(A1_NEGOTIATE));
    assert_eq!(connection.0.to_vec(), hex(A1_NEGOTIATE_HASH));
    connection.update(&hex(A1_NEGOTIATE_REPLY));
    assert_eq!(connection.0.to_vec(), hex(A1_NEGOTIATE_REPLY_HASH));
    let mut session = connection.clone();
    session.update(&hex(A1_SETUP_1));
    assert_eq!(session.0.to_vec(), hex(A1_SETUP_1_HASH));
    session.update(&hex(A1_SETUP_1_REPLY));
    assert_eq!(session.0.to_vec(), hex(A1_SETUP_1_REPLY_HASH));
    session.update(&hex(A1_SETUP_2));
    assert_eq!(session.0.to_vec(), hex(A1_SETUP_2_HASH));
    // The signing key from the session key and that hash, and the last
    // reply's AES-CMAC signature under it (Windows 10 signs with CMAC).
    let signing = kdf(&hex("270E1BA896585EEB7AF3472D3B4C75A7"), SIGNING_LABEL, &session.0, 128);
    assert_eq!(signing, hex("73FE7A9A77BEF0BDE49C650D8CCB5F76"));
    let signer = Signer::new(wire::AES_CMAC, &signing).unwrap();
    let reply = hex(A1_SETUP_2_REPLY);
    assert!(signer.verify(&reply).unwrap());
    let mut forged = reply.clone();
    forged[70] ^= 1;
    assert!(!signer.verify(&forged).unwrap());
    // The published reply decodes as a reply; its SPNEGO says completed
    // with a mechListMIC.
    let header = Header::decode(&reply).unwrap();
    assert_eq!(header.flags & flags::SIGNED, flags::SIGNED);
    let (session_flags, blob) = wire::session_setup_reply(&reply).unwrap();
    assert_eq!(session_flags, 0);
    let response = spnego::parse_response(blob).unwrap();
    assert_eq!(response.state, Some(spnego::ACCEPT_COMPLETED));
    assert_eq!(response.mic.map(|mic| mic.len()), Some(16));
    // The first reply's NTLM CHALLENGE is read strictly and taken.
    let first = hex(A1_SETUP_1_REPLY);
    let (_, blob) = wire::session_setup_reply(&first).unwrap();
    let response = spnego::parse_response(blob).unwrap();
    let challenge = ntlm::parse_challenge(response.token.unwrap()).unwrap();
    assert_eq!(challenge.server_challenge, hex("0D1D8BA31179D008")[..]);
    assert!(challenge.pairs.iter().any(|(id, _)| *id == ntlm::AV_TIMESTAMP));
}

#[test]
fn the_published_negotiate_reply_is_refused_for_what_we_did_not_offer() {
    // Windows 10 chose AES-128-GCM, which we offer; it sent no signing
    // context, so AES-CMAC. Its SPNEGO offers NEGOEX and NTLMSSP.
    let reply = hex(A1_NEGOTIATE_REPLY);
    let negotiated = wire::negotiate_reply(&reply, &CIPHERS).unwrap();
    assert_eq!((negotiated.dialect, negotiated.cipher, negotiated.signing), (0x0311, wire::AES_128_GCM, wire::AES_CMAC));
    assert!(spnego::offers_ntlmssp(&negotiated.security_blob).unwrap());
    // Offered AES-256 alone, its choice is one we did not offer.
    assert!(matches!(wire::negotiate_reply(&reply, &[wire::AES_256_GCM]), Err(Error::Malformed(_))));
}

/// "SMB 3.1.1 Encryption in Windows 10": the keys and both directions.
#[test]
fn encryption_as_published() {
    let session_key = hex("419FDDF34C1E001909D362AE7FB6AF79");
    let hash = hex("B23F3CBFD69487D9832B79B1594A367CDD950909B774C3A4C412B4FCEA9EDDDBA7DB256BA2EA30E977F11F9B113247578E0E915C6D2A513B8F2FCA5707DC8770");
    assert_eq!(kdf(&session_key, SIGNING_LABEL, &hash, 128), hex("8765949DFEAEE105CE9118B45BE988F0"));
    let c2s = kdf(&session_key, C2S_LABEL, &hash, 128);
    let s2c = kdf(&session_key, S2C_LABEL, &hash, 128);
    assert_eq!(c2s, hex("A2F5E80E5D59103034F32E52F698E5EC"));
    assert_eq!(s2c, hex("748C50868C90F302962A5C35F5F9A8BF"));
    let client = Sealer::new(&c2s, &s2c, 0x1000_0000_0025).unwrap();
    let write = hex("FE534D4240000100000000000900010008000000000000000500000000000000FFFE000001000000
25000000001000000000000000000000000000000000000031007000170000000000000000000000
0600000004000000010000000400000000000000000000007000000000000000536D623320656E63
72797074696F6E2074657374696E67");
    let mut nonce = [0u8; 16];
    nonce[..12].copy_from_slice(&hex("C7D6822D269CAF48904C664C"));
    assert_eq!(
        client.seal_nonce(&write, nonce),
        hex("FD534D42BD73D97D2BC9001BCAFAC0FDFF5FEEBCC7D6822D269CAF48904C664C0000000087000000
0000010025000000001000006ECDD2A7AFC7B47763057A041B8FD4DAFFE990B70C9E09D36C084E02
D14EF247F8BDE38ACF6256F8B1D3B56F77FBDEB312FEA5E92CBCC1ED8FB2EBBFAA75E49A4A394BB4
4576545567C24D4C014D47C9FBDFDAFD2C4F9B72F8D256452620A299F48E29E53D6B61D1C13A19E9
1AF013F00D17E3ABC2FC3D36C8C1B6B93973253852DBD442E46EE8")
    );
    let read_reply = hex("FD534D427F714B3B9D8FA1198584E71C2BAA1CB6E16831DD2E8EB7B4000000000000000067000000
000001002500000000100000FECEDF4D03BB11A6CC5D8A53BE33D6D8701986342B4197D306E16F9C
BB218E92F7F8281F51CE68BB85A20D87DE90EBBF80538066D1C37513C0A58D70936D537B624F5500
202A612B6CD30D448A82791A0B2E049ED512AFAEFB06E98AB3D6F931D7D50DB2DBD36A");
    let opened = client.open(&read_reply).unwrap();
    assert_eq!(
        opened,
        hex("FE534D4240000100000000000800010001000000000000000600000000000000FFFE000001000000
25000000001000000000000000000000000000000000000011005000170000000000000000000000
536D623320656E6372797074696F6E2074657374696E67")
    );
    assert_eq!(wire::read_reply(&opened, 0x17).unwrap(), b"Smb3 encryption testing");
    // A bit changed anywhere - the tag, the AAD, the ciphertext - is
    // Forged; another session's id is refused before decrypting.
    for at in [4, 30, 60, read_reply.len() - 1] {
        let mut bad = read_reply.clone();
        bad[at] ^= 0x80;
        assert!(client.open(&bad).is_err(), "byte {at}");
    }
    let other = Sealer::new(&c2s, &s2c, 0x1000_0000_0026).unwrap();
    assert!(matches!(other.open(&read_reply), Err(Error::Malformed(_))));
}

/// "Encryption in SMB 3.0" and the multichannel example: SMB 3.0's KDF,
/// the same function with the old labels.
#[test]
fn smb30_key_derivation_as_published() {
    let key = hex("7CD451825D0450D235424E44BA6E78CC");
    assert_eq!(kdf(&key, b"SMB2AESCMAC\0", b"SmbSign\0", 128), hex("0B7E9C5CAC36C0F6EA9AB275298CEDCE"));
    assert_eq!(kdf(&key, b"SMB2AESCCM\0", b"ServerIn \0", 128), hex("FAD27796665B313EBB578F388632B4F7"));
    assert_eq!(kdf(&key, b"SMB2AESCCM\0", b"ServerOut\0", 128), hex("B0F0427F7CEB416D1D9DCC0CD4F99447"));
    assert_eq!(kdf(&key, b"SMB2APP\0", b"SmbRpc\0", 128), hex("BB23A4575AA26C721AF525AF15A87B4F"));
}

/// MS-NLMP 4.2.4 (NTLMv2): User "User", domain "Domain", password
/// "Password", server challenge 0123456789abcdef, client challenge
/// aa x 8, time 0, the AV pairs NbDomainName "Domain", NbComputerName
/// "Server".
#[test]
fn ntlmv2_as_ms_nlmp_gives_it() {
    let ntowf = ntlm::ntowf_v2("Password", "User", "Domain");
    assert_eq!(ntowf.to_vec(), hex("0c868a403bfd7a93a3001ef22ef02e3f"));
    let mut pairs = Vec::new();
    for (id, value) in [(2u16, "Domain"), (1, "Server")] {
        let value = wire::utf16(value);
        pairs.extend_from_slice(&id.to_le_bytes());
        pairs.extend_from_slice(&(value.len() as u16).to_le_bytes());
        pairs.extend_from_slice(&value);
    }
    pairs.extend_from_slice(&[0; 4]);
    let temp = ntlm::temp(0, &[0xaa; 8], &pairs);
    let (proof, response, base) = ntlm::ntlmv2_response(&ntowf, &hex("0123456789abcdef").try_into().unwrap(), &temp);
    assert_eq!(proof.to_vec(), hex("68cd0ab851e51c96aabc927bebef6a1c"));
    assert_eq!(&response[..16], &proof);
    assert_eq!(base.to_vec(), hex("8de40ccadbc14a82f15cb0ad0de95ca3"));
}

// ---------------------------------------------------------------------
// Names.

#[test]
fn names_are_parsed_strictly() {
    let share = name::parse("\\\\nas\\photos\\2026\\a.jpg").unwrap();
    assert_eq!((share.server.as_str(), share.share.as_str(), share.path.as_str(), share.port), ("nas", "photos", "2026/a.jpg", None));
    let share = name::parse("smb://ada@10.0.2.2:44445/share").unwrap();
    assert_eq!((share.server.as_str(), share.port, share.user.as_deref()), ("10.0.2.2", Some(44445), Some("ada")));
    let share = name::parse("smb://[fe80::1]:445/s/").unwrap();
    assert_eq!((share.server.as_str(), share.port), ("fe80::1", Some(445)));
    assert_eq!(name::parse("//nas/photos").unwrap().share, "photos");
    for bad in [
        "smb://ada:secret@nas/share", // a password in the URL
        "nas/share",
        "\\\\nas",
        "smb://nas",
        "smb://nas:0/share",
        "smb://nas:99999/share",
        "//nas/sha:re",
        "//nas/share/../etc",
        "//nas/share/a*b",
        "//n as/share",
        "//nas/share/a\u{1b}[2J",
    ] {
        assert!(name::parse(bad).is_err(), "{bad:?}");
    }
    assert!(name::smb_path("a/b/c").is_ok());
    assert_eq!(name::smb_path("").unwrap(), Vec::<u8>::new());
    for bad in ["a/../b", "a/./b", "a:stream", "x?", "a\\b", &"x".repeat(256)] {
        assert!(name::smb_path(bad).is_err(), "{bad:?}");
    }
    // 255 bytes of UTF-8, not 255 characters: 128 two-byte characters
    // are 256 bytes.
    assert!(name::check_component(&"é".repeat(127)).is_ok());
    assert!(name::check_component(&"é".repeat(128)).is_err());
}

// ---------------------------------------------------------------------
// A server in memory: the protocol as Samba speaks it, enough for the
// client's every call - NTLMv2 checked against its own password, the
// keys made from the same hash, replies signed or encrypted - and a
// hook to make it lie.

/// What the fake server does wrong, once, at its reply to the request
/// of this command with this MessageId's position (the nth reply).
#[derive(Clone, Copy, Debug)]
enum Lie {
    None,
    /// The reply's bytes changed after signing or sealing.
    FlipAfter(usize, usize),
    /// The plain reply's bytes changed before signing or sealing.
    FlipBefore(usize, usize),
    /// No reply at all, to the nth.
    Silent(usize),
    /// The connection closed at the nth.
    Close(usize),
    /// The nth reply sent plain (not encrypted), signed.
    Plain(usize),
    /// The nth reply's MessageId off by one.
    OtherId(usize),
    /// The nth reply preceded by endless STATUS_PENDING.
    EndlessPending(usize),
    /// The nth reply compounded (NextCommand set).
    Compound(usize),
    /// Credits: every reply grants none.
    NoCredits,
    /// The session set up as a guest.
    Guest,
    /// No cipher offered.
    NoCipher,
    /// A bad mechListMIC in the last SESSION_SETUP reply.
    BadMic,
    /// The last SESSION_SETUP reply unsigned.
    UnsignedSetup,
    /// The nth reply this status (an ERROR body), signed or sealed as
    /// the session is.
    Answer(usize, u32),
    /// The nth reply answered that many ms late (the clock moved on).
    Late(usize, u64),
    /// The nth reply this status, neither signed nor sealed.
    PlainAnswer(usize, u32),
    /// The nth reply a STATUS_PENDING without the async flag.
    SyncPending(usize),
}

struct Fake {
    password: String,
    cipher: u16,
    signing: u16,
    lie: Lie,
    replies: usize,
    inbox: Vec<u8>,
    outbox: VecDeque<u8>,
    closed: bool,
    preauth: Preauth,
    session_hash: Preauth,
    challenge_message: Vec<u8>,
    session_id: u64,
    signer: Option<Signer>,
    sealer: Option<Sealer>,
    now: u64,
    /// Whether the client closed the connection (`Link::close`).
    closed_by_client: bool,
    seed: u64,
    files: Vec<(String, Vec<u8>)>,
    opened: Vec<String>,
}

impl Fake {
    fn new(password: &str, lie: Lie) -> Fake {
        Fake {
            password: password.into(),
            cipher: if matches!(lie, Lie::NoCipher) { 0 } else { wire::AES_128_GCM },
            signing: wire::AES_GMAC,
            lie,
            replies: 0,
            inbox: Vec::new(),
            outbox: VecDeque::new(),
            closed: false,
            preauth: Preauth::new(),
            session_hash: Preauth::new(),
            challenge_message: Vec::new(),
            session_id: 0x1234_5678_9abc,
            signer: None,
            sealer: None,
            now: 0,
            closed_by_client: false,
            seed: 7,
            files: vec![("hello.txt".into(), b"hello, world\n".to_vec()), ("big.bin".into(), (0..200_000u32).map(|i| (i * 31 % 251) as u8).collect())],
            opened: Vec::new(),
        }
    }

    fn reply_header(request: &Header, status_code: u32, credits: u16) -> Header {
        Header { credit_charge: 1, status: status_code, command: request.command, credits, flags: flags::SERVER_TO_REDIR, next_command: 0, message_id: request.message_id, async_or_tree: request.async_or_tree, session_id: request.session_id, signature: [0; 16] }
    }

    fn error_body() -> Vec<u8> {
        vec![9, 0, 0, 0, 0, 0, 0, 0, 0]
    }

    /// The plain reply to `request` (a plain message).
    fn answer(&mut self, request: &[u8]) -> (Vec<u8>, bool) {
        let header = Header {
            credit_charge: 1,
            status: 0,
            command: u16::from_le_bytes([request[12], request[13]]),
            credits: 0,
            flags: 0,
            next_command: 0,
            message_id: u64::from_le_bytes(request[24..32].try_into().unwrap()),
            async_or_tree: u64::from_le_bytes(request[32..40].try_into().unwrap()),
            session_id: u64::from_le_bytes(request[40..48].try_into().unwrap()),
            signature: [0; 16],
        };
        // A tree's requests name it where MS-SMB2 puts it: bytes 36..40,
        // after 4 Reserved (Samba answered NETWORK_NAME_DELETED to the
        // TreeId in bytes 32..36 - the journal's Bug 4).
        // (Not when the replies are changed at random: a changed
        // TREE_CONNECT reply gives another TreeId, which the client
        // rightly uses.)
        if header.command > command::TREE_DISCONNECT && header.command != command::ECHO && !matches!(self.lie, Lie::FlipBefore(..)) {
            assert_eq!(request[32..40], [0, 0, 0, 0, 7, 0, 0, 0], "the TreeId's place");
        }
        let credits = if matches!(self.lie, Lie::NoCredits) && header.command > command::SESSION_SETUP { 0 } else { 8 };
        let mut status_code = status::SUCCESS;
        let sign = true;
        let body: Vec<u8> = match header.command {
            command::NEGOTIATE => {
                self.preauth.update(request);
                let mut body = Vec::new();
                body.extend_from_slice(&65u16.to_le_bytes());
                body.extend_from_slice(&1u16.to_le_bytes());
                body.extend_from_slice(&0x0311u16.to_le_bytes());
                body.extend_from_slice(&3u16.to_le_bytes());
                body.extend_from_slice(&[0x11; 16]);
                body.extend_from_slice(&0u32.to_le_bytes());
                for _ in 0..3 {
                    body.extend_from_slice(&(1u32 << 20).to_le_bytes());
                }
                body.extend_from_slice(&[0; 16]);
                body.extend_from_slice(&0u16.to_le_bytes());
                body.extend_from_slice(&0u16.to_le_bytes());
                body.extend_from_slice(&128u32.to_le_bytes());
                let contexts: [(u16, Vec<u8>); 3] = [
                    (1, [&[1u8, 0, 32, 0, 1, 0][..], &[0x5a; 32]].concat()),
                    (2, [1u16.to_le_bytes(), self.cipher.to_le_bytes()].concat()),
                    (8, [1u16.to_le_bytes(), self.signing.to_le_bytes()].concat()),
                ];
                for (kind, data) in contexts {
                    while (HEADER + body.len()) % 8 != 0 {
                        body.push(0);
                    }
                    body.extend_from_slice(&kind.to_le_bytes());
                    body.extend_from_slice(&(data.len() as u16).to_le_bytes());
                    body.extend_from_slice(&[0; 4]);
                    body.extend_from_slice(&data);
                }
                body
            }
            command::SESSION_SETUP => {
                let blob_offset = u16::from_le_bytes([request[HEADER + 12], request[HEADER + 13]]) as usize;
                let blob_length = u16::from_le_bytes([request[HEADER + 14], request[HEADER + 15]]) as usize;
                let blob = &request[blob_offset..blob_offset + blob_length];
                if self.challenge_message.is_empty() {
                    self.session_hash = self.preauth.clone();
                    self.session_hash.update(request);
                    status_code = status::MORE_PROCESSING_REQUIRED;
                    self.challenge_message = fake_challenge();
                    let token = der(0xa1, &der(0x30, &[der(0xa0, &der(0x0a, &[1])), der(0xa1, &der(0x06, &spnego::NTLMSSP_OID)), der(0xa2, &der(0x04, &self.challenge_message))].concat()));
                    let mut body = vec![9, 0, 0, 0];
                    body.extend_from_slice(&((HEADER + 8) as u16).to_le_bytes());
                    body.extend_from_slice(&(token.len() as u16).to_le_bytes());
                    body.extend_from_slice(&token);
                    let mut reply = Vec::new();
                    let mut h = Fake::reply_header(&header, status_code, credits);
                    h.session_id = self.session_id;
                    h.encode(&mut reply);
                    reply.extend_from_slice(&body);
                    self.session_hash.update(&reply);
                    return (reply, false);
                }
                self.session_hash.update(request);
                // The AUTHENTICATE inside, checked as a server would.
                let response = spnego::parse_response(blob).unwrap();
                let auth = response.token.unwrap();
                let field = |at: usize| {
                    let length = u16::from_le_bytes([auth[at], auth[at + 1]]) as usize;
                    let offset = u32::from_le_bytes(auth[at + 4..at + 8].try_into().unwrap()) as usize;
                    auth[offset..offset + length].to_vec()
                };
                let nt = field(20);
                let user = wire::from_utf16(&field(36)).unwrap();
                let domain = wire::from_utf16(&field(28)).unwrap();
                let ntowf = ntlm::ntowf_v2(&self.password, &user, &domain);
                let (proof, _, session_key) = ntlm::ntlmv2_response(&ntowf, &[0x42; 8], &nt[16..]);
                if proof[..] != nt[..16] {
                    let mut reply = Vec::new();
                    Fake::reply_header(&header, status::LOGON_FAILURE, credits).encode(&mut reply);
                    reply.extend_from_slice(&Fake::error_body());
                    return (reply, false);
                }
                // The MIC over the three messages, as a server checks it.
                let mut zeroed = auth.to_vec();
                zeroed[72..88].fill(0);
                let negotiate = ntlm::negotiate();
                let mic = crypto::legacy::md5::hmac_md5(&session_key, &[negotiate.as_slice(), &self.challenge_message, &zeroed].concat());
                if mic[..] != auth[72..88] {
                    let mut reply = Vec::new();
                    Fake::reply_header(&header, status::LOGON_FAILURE, credits).encode(&mut reply);
                    reply.extend_from_slice(&Fake::error_body());
                    return (reply, false);
                }
                let context = self.session_hash.0;
                let signing = kdf(&session_key, SIGNING_LABEL, &context, 128);
                self.signer = Some(Signer::new(self.signing, &signing).unwrap());
                if self.cipher != 0 {
                    let c2s = kdf(&session_key, C2S_LABEL, &context, 128);
                    let s2c = kdf(&session_key, S2C_LABEL, &context, 128);
                    self.sealer = Some(Sealer::new(&s2c, &c2s, self.session_id).unwrap());
                }
                let mut mic = ntlm::signature(&ntlm::sign_key(&session_key, false), 0, &spnego::mech_types()).to_vec();
                if matches!(self.lie, Lie::BadMic) {
                    mic[5] ^= 1;
                }
                let token = der(0xa1, &der(0x30, &[der(0xa0, &der(0x0a, &[0])), der(0xa3, &der(0x04, &mic))].concat()));
                let session_flags: u16 = if matches!(self.lie, Lie::Guest) { 1 } else { 0 };
                let mut body = vec![9, 0];
                body.extend_from_slice(&session_flags.to_le_bytes());
                body.extend_from_slice(&((HEADER + 8) as u16).to_le_bytes());
                body.extend_from_slice(&(token.len() as u16).to_le_bytes());
                body.extend_from_slice(&token);
                let mut reply = Vec::new();
                let mut h = Fake::reply_header(&header, status::SUCCESS, credits);
                h.flags |= flags::SIGNED;
                h.encode(&mut reply);
                reply.extend_from_slice(&body);
                if !matches!(self.lie, Lie::UnsignedSetup) {
                    let signature = self.signer.as_ref().unwrap().sign(&reply).unwrap();
                    reply[48..64].copy_from_slice(&signature);
                } else {
                    reply[16] &= !(flags::SIGNED as u8);
                }
                return (reply, false);
            }
            command::TREE_CONNECT => {
                let mut body = vec![16, 0, 1, 0];
                body.extend_from_slice(&0u32.to_le_bytes());
                body.extend_from_slice(&0u32.to_le_bytes());
                body.extend_from_slice(&0x1f01ffu32.to_le_bytes());
                let mut reply = Vec::new();
                let mut h = Fake::reply_header(&header, status::SUCCESS, credits);
                h.async_or_tree = Header::sync_tree(7);
                h.encode(&mut reply);
                reply.extend_from_slice(&body);
                return (reply, sign);
            }
            command::CREATE => {
                let offset = u16::from_le_bytes([request[HEADER + 44], request[HEADER + 45]]) as usize;
                let length = u16::from_le_bytes([request[HEADER + 46], request[HEADER + 47]]) as usize;
                let path = wire::from_utf16(&request[offset..offset + length]).unwrap();
                let disposition = u32::from_le_bytes(request[HEADER + 36..HEADER + 40].try_into().unwrap());
                let found = path.is_empty() || self.files.iter().any(|(name, _)| *name == path);
                if !found && disposition == wire::FILE_OPEN {
                    status_code = status::OBJECT_NAME_NOT_FOUND;
                    Fake::error_body()
                } else {
                    if !found {
                        self.files.push((path.clone(), Vec::new()));
                    }
                    let size = self.files.iter().find(|(name, _)| *name == path).map_or(0, |(_, data)| data.len() as u64);
                    self.opened.push(path.clone());
                    let mut body = vec![89, 0, 0, 0, 1, 0, 0, 0];
                    for _ in 0..4 {
                        body.extend_from_slice(&132_000_000_000_000_000u64.to_le_bytes());
                    }
                    body.extend_from_slice(&size.to_le_bytes());
                    body.extend_from_slice(&size.to_le_bytes());
                    body.extend_from_slice(&(if path.is_empty() { wire::ATTRIBUTE_DIRECTORY } else { wire::ATTRIBUTE_NORMAL }).to_le_bytes());
                    body.extend_from_slice(&0u32.to_le_bytes());
                    body.extend_from_slice(&((self.opened.len() - 1) as u64).to_le_bytes());
                    body.extend_from_slice(&0u64.to_le_bytes());
                    body.extend_from_slice(&0u64.to_le_bytes());
                    body
                }
            }
            command::CLOSE => {
                let mut body = vec![60, 0];
                body.resize(60, 0);
                body
            }
            command::READ => {
                let length = u32::from_le_bytes(request[HEADER + 4..HEADER + 8].try_into().unwrap()) as usize;
                let offset = u64::from_le_bytes(request[HEADER + 8..HEADER + 16].try_into().unwrap()) as usize;
                let id = u64::from_le_bytes(request[HEADER + 16..HEADER + 24].try_into().unwrap()) as usize;
                let path = self.opened[id].clone();
                let data = &self.files.iter().find(|(name, _)| *name == path).unwrap().1;
                if offset >= data.len() {
                    status_code = status::END_OF_FILE;
                    Fake::error_body()
                } else {
                    let piece = &data[offset..(offset + length).min(data.len())];
                    let mut body = vec![17, 0, 0x50, 0];
                    body.extend_from_slice(&(piece.len() as u32).to_le_bytes());
                    body.extend_from_slice(&[0; 8]);
                    body.extend_from_slice(piece);
                    body
                }
            }
            command::WRITE => {
                let length = u32::from_le_bytes(request[HEADER + 4..HEADER + 8].try_into().unwrap()) as usize;
                let offset = u64::from_le_bytes(request[HEADER + 8..HEADER + 16].try_into().unwrap()) as usize;
                let id = u64::from_le_bytes(request[HEADER + 16..HEADER + 24].try_into().unwrap()) as usize;
                let path = self.opened[id].clone();
                let data = &mut self.files.iter_mut().find(|(name, _)| *name == path).unwrap().1;
                let bytes = &request[HEADER + 48..HEADER + 48 + length];
                if data.len() < offset + length {
                    data.resize(offset + length, 0);
                }
                data[offset..offset + length].copy_from_slice(bytes);
                let mut body = vec![17, 0, 0, 0];
                body.extend_from_slice(&(length as u32).to_le_bytes());
                body.extend_from_slice(&[0; 8]);
                body
            }
            command::QUERY_DIRECTORY => {
                if request[HEADER + 3] & wire::RESTART_SCANS == 0 {
                    status_code = status::NO_MORE_FILES;
                    Fake::error_body()
                } else {
                    let mut entries = Vec::new();
                    let names: Vec<(String, u64)> = [(".".into(), 0), ("..".into(), 0)].into_iter().chain(self.files.iter().map(|(n, d)| (n.clone(), d.len() as u64))).collect();
                    for (n, (name, size)) in names.iter().enumerate() {
                        let name = wire::utf16(name);
                        let start = entries.len();
                        entries.extend_from_slice(&0u32.to_le_bytes());
                        entries.extend_from_slice(&0u32.to_le_bytes());
                        for _ in 0..4 {
                            entries.extend_from_slice(&132_000_000_000_000_000u64.to_le_bytes());
                        }
                        entries.extend_from_slice(&size.to_le_bytes());
                        entries.extend_from_slice(&size.to_le_bytes());
                        entries.extend_from_slice(&(if n < 2 { 0x10u32 } else { 0x80 }).to_le_bytes());
                        entries.extend_from_slice(&(name.len() as u32).to_le_bytes());
                        entries.extend_from_slice(&name);
                        if n + 1 < names.len() {
                            while entries.len() % 8 != 0 {
                                entries.push(0);
                            }
                            let next = (entries.len() - start) as u32;
                            entries[start..start + 4].copy_from_slice(&next.to_le_bytes());
                        }
                    }
                    let mut body = vec![9, 0];
                    body.extend_from_slice(&((HEADER + 8) as u16).to_le_bytes());
                    body.extend_from_slice(&(entries.len() as u32).to_le_bytes());
                    body.extend_from_slice(&entries);
                    body
                }
            }
            command::SET_INFO => vec![2, 0],
            command::FLUSH | command::ECHO | command::LOGOFF | command::TREE_DISCONNECT => vec![4, 0, 0, 0],
            _ => {
                status_code = status::NOT_SUPPORTED;
                Fake::error_body()
            }
        };
        let mut reply = Vec::new();
        Fake::reply_header(&header, status_code, credits).encode(&mut reply);
        reply.extend_from_slice(&body);
        if header.command == command::NEGOTIATE {
            self.preauth.update(&reply);
        }
        (reply, sign)
    }

    fn frame(&mut self, mut reply: Vec<u8>, sign: bool, n: usize) -> Option<Vec<u8>> {
        if let Lie::FlipBefore(at, m) = self.lie {
            if m == n {
                let at = at % reply.len();
                reply[at] ^= 0x5a;
            }
        }
        if let Lie::OtherId(m) = self.lie {
            if m == n {
                reply[24] ^= 1;
            }
        }
        if let Lie::Compound(m) = self.lie {
            if m == n {
                reply[20] = 0x40;
            }
        }
        let plain = matches!(self.lie, Lie::Plain(m) if m == n);
        let mut out = if sign && self.sealer.is_some() && !plain {
            self.sealer.as_mut().unwrap().seal(&reply).unwrap()
        } else if sign && self.signer.is_some() {
            reply[16] |= flags::SIGNED as u8;
            let signature = self.signer.as_ref().unwrap().sign(&reply).unwrap();
            reply[48..64].copy_from_slice(&signature);
            reply
        } else {
            reply
        };
        if let Lie::FlipAfter(at, m) = self.lie {
            if m == n {
                let at = at % out.len();
                out[at] ^= 0x5a;
            }
        }
        Some(out)
    }
}

fn der(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    if value.len() < 0x80 {
        out.push(value.len() as u8);
    } else {
        out.extend_from_slice(&[0x82, (value.len() >> 8) as u8, value.len() as u8]);
    }
    out.extend_from_slice(value);
    out
}

fn fake_challenge() -> Vec<u8> {
    let mut pairs = Vec::new();
    for (id, value) in [(2u16, wire::utf16("SAMBA")), (1, wire::utf16("FAKE")), (7, 133_000_000_000_000_000u64.to_le_bytes().to_vec())] {
        pairs.extend_from_slice(&id.to_le_bytes());
        pairs.extend_from_slice(&(value.len() as u16).to_le_bytes());
        pairs.extend_from_slice(&value);
    }
    pairs.extend_from_slice(&[0; 4]);
    let mut out = Vec::new();
    out.extend_from_slice(b"NTLMSSP\0");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0, 56, 0, 0, 0]);
    out.extend_from_slice(&(ntlm::FLAGS | ntlm::KEY_EXCH).to_le_bytes());
    out.extend_from_slice(&[0x42; 8]);
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&(pairs.len() as u16).to_le_bytes());
    out.extend_from_slice(&(pairs.len() as u16).to_le_bytes());
    out.extend_from_slice(&56u32.to_le_bytes());
    out.extend_from_slice(&[6, 1, 0, 0, 0, 0, 0, 15]);
    out.extend_from_slice(&pairs);
    out
}

impl Link for Fake {
    fn send(&mut self, data: &[u8], _deadline: u64) -> Result<()> {
        if self.closed {
            return Err(Error::Closed);
        }
        self.inbox.extend_from_slice(data);
        while self.inbox.len() >= 4 {
            let length = u32::from_be_bytes(self.inbox[..4].try_into().unwrap()) as usize;
            if self.inbox.len() < 4 + length {
                break;
            }
            let frame: Vec<u8> = self.inbox.drain(..4 + length).skip(4).collect();
            let message = if frame.starts_with(&wire::TRANSFORM) {
                let sealer = self.sealer.as_ref().expect("an encrypted request with no keys");
                sealer.open(&frame).expect("the client's encryption")
            } else {
                if let Some(signer) = &self.signer {
                    assert!(frame[16] & flags::SIGNED as u8 != 0 && signer.verify(&frame).unwrap(), "the client's signature");
                }
                frame
            };
            let n = self.replies;
            self.replies += 1;
            match self.lie {
                Lie::Silent(m) if m == n => continue,
                Lie::Close(m) if m == n => {
                    self.closed = true;
                    continue;
                }
                Lie::EndlessPending(m) if m == n => {
                    for _ in 0..40 {
                        let request = Header::decode(&{
                            let mut r = message.clone();
                            r[16] |= 1;
                            r
                        })
                        .unwrap();
                        let mut pending = Vec::new();
                        let mut h = Fake::reply_header(&request, status::PENDING, 1);
                        h.flags |= flags::ASYNC_COMMAND;
                        h.encode(&mut pending);
                        pending.extend_from_slice(&Fake::error_body());
                        let framed = if let Some(sealer) = self.sealer.as_mut() { sealer.seal(&pending).unwrap() } else { pending };
                        self.outbox.extend(wire::frame_prefix(framed.len()));
                        self.outbox.extend(framed);
                    }
                    continue;
                }
                Lie::Answer(m, code) if m == n => {
                    let request = Header::decode(&{
                        let mut r = message.clone();
                        r[16] |= 1;
                        r
                    })
                    .unwrap();
                    let mut reply = Vec::new();
                    Fake::reply_header(&request, code, 8).encode(&mut reply);
                    reply.extend_from_slice(&Fake::error_body());
                    if let Some(out) = self.frame(reply, true, n) {
                        self.outbox.extend(wire::frame_prefix(out.len()));
                        self.outbox.extend(out);
                    }
                    continue;
                }
                Lie::PlainAnswer(m, _) | Lie::SyncPending(m) if m == n => {
                    let (code, sign) = match self.lie {
                        Lie::PlainAnswer(_, code) => (code, false),
                        _ => (status::PENDING, true),
                    };
                    let request = Header::decode(&{
                        let mut r = message.clone();
                        r[16] |= 1;
                        r
                    })
                    .unwrap();
                    let mut reply = Vec::new();
                    Fake::reply_header(&request, code, 8).encode(&mut reply);
                    reply.extend_from_slice(&Fake::error_body());
                    let out = if sign { self.frame(reply, true, n) } else { Some(reply) };
                    if let Some(out) = out {
                        self.outbox.extend(wire::frame_prefix(out.len()));
                        self.outbox.extend(out);
                    }
                    continue;
                }
                Lie::Late(m, ms) if m == n => self.now += ms,
                _ => {}
            }
            let (reply, sign) = self.answer(&message);
            if let Some(out) = self.frame(reply, sign, n) {
                self.outbox.extend(wire::frame_prefix(out.len()));
                self.outbox.extend(out);
            }
        }
        Ok(())
    }

    fn receive(&mut self, out: &mut [u8], deadline: u64) -> Result<usize> {
        if self.outbox.is_empty() {
            if self.closed {
                return Ok(0);
            }
            self.now = self.now.max(deadline);
            return Err(Error::TimedOut);
        }
        let n = out.len().min(self.outbox.len());
        for byte in out.iter_mut().take(n) {
            *byte = self.outbox.pop_front().unwrap();
        }
        Ok(n)
    }

    fn now(&mut self) -> u64 {
        self.now += 1;
        self.now
    }

    fn close(&mut self) {
        self.closed_by_client = true;
    }

    fn random(&mut self, out: &mut [u8]) {
        for byte in out {
            self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *byte = (self.seed >> 33) as u8;
        }
    }

    fn filetime(&mut self) -> u64 {
        133_000_000_000_000_000
    }
}

fn options<'a>(password: &'a str) -> Options<'a> {
    Options { server: "fake", share: "share", user: "ada", domain: "", password, allow_unencrypted: false, ciphers: &CIPHERS }
}

#[test]
fn the_fake_server_is_read_written_and_listed() {
    let mut session = Session::connect(Fake::new("secret", Lie::None), &options("secret")).unwrap();
    assert!(session.encrypted());
    assert_eq!(session.cipher, wire::AES_128_GCM);
    let (root, info) = session.open("", wire::access::LIST_DIRECTORY, wire::FILE_OPEN, wire::FILE_DIRECTORY_FILE).unwrap();
    assert!(info.is_directory());
    let names: Vec<String> = session.list(&root).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["hello.txt", "big.bin"]);
    let (id, info) = session.open("big.bin", wire::access::READ_DATA, wire::FILE_OPEN, wire::FILE_NON_DIRECTORY_FILE).unwrap();
    assert_eq!(info.end_of_file, 200_000);
    let mut all = Vec::new();
    loop {
        let piece = session.read(&id, all.len() as u64, 65536).unwrap();
        if piece.is_empty() {
            break;
        }
        all.extend_from_slice(&piece);
    }
    assert_eq!(all, (0..200_000u32).map(|i| (i * 31 % 251) as u8).collect::<Vec<u8>>());
    session.close(&id).unwrap();
    let (id, _) = session.open("new.txt", wire::access::WRITE_DATA, wire::FILE_OPEN_IF, 0).unwrap();
    assert_eq!(session.write(&id, 0, b"written").unwrap(), 7);
    assert_eq!(session.link().files.last().unwrap().1, b"written");
    assert!(matches!(session.open("missing", wire::access::READ_DATA, wire::FILE_OPEN, 0), Err(Error::Status(status::OBJECT_NAME_NOT_FOUND))));
    // A status is an answer: the session goes on.
    assert!(session.down().is_none());
    session.echo().unwrap();
    session.end();
    assert!(matches!(session.echo(), Err(Error::Down(_))));
}

#[test]
fn a_wrong_password_is_refused() {
    let error = Session::connect(Fake::new("secret", Lie::None), &options("guess")).err().unwrap();
    assert_eq!(error, Error::LoggedOff(status::LOGON_FAILURE));
}

#[test]
fn what_a_lying_server_gets() {
    let open_and_read = |lie: Lie| -> Result<()> {
        let mut session = Session::connect(Fake::new("secret", lie), &options("secret"))?;
        let (id, _) = session.open("hello.txt", wire::access::READ_DATA, wire::FILE_OPEN, 0)?;
        assert_eq!(session.read(&id, 0, 100)?, b"hello, world\n");
        Ok(())
    };
    // Replies: 0 NEGOTIATE, 1 and 2 SESSION_SETUP, 3 TREE_CONNECT,
    // 4 CREATE, 5 READ.
    assert!(matches!(open_and_read(Lie::Guest), Err(Error::Unsupported(_))));
    assert!(matches!(open_and_read(Lie::NoCipher), Err(Error::Unsupported(_))));
    assert!(matches!(open_and_read(Lie::BadMic), Err(Error::Forged)));
    assert!(matches!(open_and_read(Lie::UnsignedSetup), Err(Error::Forged)));
    for n in 3..6 {
        assert!(matches!(open_and_read(Lie::FlipAfter(30, n)), Err(Error::Forged | Error::Malformed(_))), "flip after, {n}");
        assert!(matches!(open_and_read(Lie::Plain(n)), Err(Error::Malformed(_))), "plain, {n}");
        assert!(matches!(open_and_read(Lie::OtherId(n)), Err(Error::Malformed(_))), "id, {n}");
        assert!(matches!(open_and_read(Lie::Compound(n)), Err(Error::Malformed(_))), "compound, {n}");
        assert!(matches!(open_and_read(Lie::Silent(n)), Err(Error::TimedOut)), "silent, {n}");
        assert!(matches!(open_and_read(Lie::Close(n)), Err(Error::Closed)), "closed, {n}");
        assert!(matches!(open_and_read(Lie::EndlessPending(n)), Err(Error::Malformed(_))), "pending, {n}");
    }
    for n in 0..3 {
        assert!(open_and_read(Lie::FlipAfter(70, n)).is_err(), "setup flip, {n}");
        assert!(matches!(open_and_read(Lie::Silent(n)), Err(Error::TimedOut)));
    }
    // Credits: a server that grants none runs the client out, and the
    // client says so rather than sending anyway or waiting.
    let mut session = Session::connect(Fake::new("secret", Lie::NoCredits), &options("secret")).unwrap();
    let mut echoes = 0;
    while session.echo().is_ok() {
        echoes += 1;
        assert!(echoes < 100);
    }
    assert_eq!(session.down(), Some("the server left no credits"));
    // After any of them the session is down, and says so at once.
    let mut session = Session::connect(Fake::new("secret", Lie::Silent(4)), &options("secret")).unwrap();
    assert!(session.open("hello.txt", wire::access::READ_DATA, wire::FILE_OPEN, 0).is_err());
    assert!(matches!(session.echo(), Err(Error::Down("the server did not answer in time"))));
}

/// A seeded generator, for the fuzzing.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn the_client_survives_replies_changed_at_random_before_signing() {
    // Every reply's plain bytes changed one at a time, then signed or
    // sealed as the server would: the parsers see what a hostile server
    // can send. Any result but a panic is right.
    let mut rng = Rng(0x5eed);
    for round in 0..3000 {
        let n = (rng.next() % 7) as usize;
        let at = (rng.next() % 400) as usize;
        let result = (|| -> Result<()> {
            let mut session = Session::connect(Fake::new("secret", Lie::FlipBefore(at, n)), &options("secret"))?;
            let (root, _) = session.open("", wire::access::LIST_DIRECTORY, wire::FILE_OPEN, wire::FILE_DIRECTORY_FILE)?;
            let _ = session.list(&root)?;
            let (id, _) = session.open("hello.txt", wire::access::READ_DATA, wire::FILE_OPEN, 0)?;
            let _ = session.read(&id, 0, 100)?;
            Ok(())
        })();
        let _ = (round, result);
    }
}

#[test]
fn every_decoder_survives_random_and_mutated_input() {
    let mut rng = Rng(0xdec0de);
    let samples: Vec<Vec<u8>> = [A1_NEGOTIATE_REPLY, A1_SETUP_1_REPLY, A1_SETUP_2_REPLY].iter().map(|s| hex(s)).collect();
    let (_, blob) = wire::session_setup_reply(&samples[1]).unwrap();
    let challenge = spnego::parse_response(blob).unwrap().token.unwrap().to_vec();
    let mut inputs = samples.clone();
    inputs.push(challenge);
    for round in 0..200_000 {
        let base = &inputs[round % inputs.len()];
        let mut input = if round % 11 == 0 {
            (0..rng.next() % 300).map(|_| rng.next() as u8).collect::<Vec<u8>>()
        } else {
            base.clone()
        };
        for _ in 0..1 + rng.next() % 4 {
            if input.is_empty() {
                break;
            }
            let at = (rng.next() as usize) % input.len();
            match rng.next() % 4 {
                0 => input[at] = rng.next() as u8,
                1 => input[at] ^= 1 << (rng.next() % 8),
                2 => input.truncate(at),
                _ => input[at] = [0, 0xff, 0x7f, 0x80][(rng.next() % 4) as usize],
            }
        }
        let _ = Header::decode(&input);
        let _ = wire::negotiate_reply(&input, &CIPHERS);
        let _ = wire::session_setup_reply(&input);
        let _ = wire::tree_connect_reply(&input);
        let _ = wire::create_reply(&input);
        let _ = wire::read_reply(&input, 65536);
        let _ = wire::write_reply(&input, 100);
        let _ = wire::query_directory_reply(&input, 65536, &mut Vec::new());
        let _ = wire::check_error(&input);
        let _ = wire::TransformHeader::decode(&input);
        let _ = spnego::parse_response(&input);
        let _ = spnego::offers_ntlmssp(&input);
        let _ = ntlm::parse_challenge(&input);
        if input.len() > HEADER {
            let _ = spnego::parse_response(&input[HEADER..]);
        }
    }
}

#[test]
fn refused_shapes() {
    // SMB1, a request, a compound, an unknown context, cipher 0.
    let mut smb1 = hex(A1_NEGOTIATE_REPLY);
    smb1[0] = 0xff;
    assert_eq!(Header::decode(&smb1), Err(Error::Malformed("SMB1")));
    assert!(Header::decode(&hex(A1_NEGOTIATE)).is_err());
    let mut compound = hex(A1_NEGOTIATE_REPLY);
    compound[20] = 0x80;
    assert!(Header::decode(&compound).is_err());
    // The frame prefix: NetBIOS's other kinds, and too long.
    assert_eq!(wire::frame_length([0x85, 0, 0, 0]), None);
    assert_eq!(wire::frame_length([0, 0x10, 0, 0]), None);
    assert_eq!(wire::frame_length([0, 0, 0x10, 0]), Some(4096));
    // SPNEGO: indefinite lengths, a mechanism not NTLMSSP, fields twice.
    assert!(spnego::parse_response(&[0xa1, 0x80, 0, 0]).is_err());
    let kerberos = der(0xa1, &der(0x30, &der(0xa1, &der(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x02]))));
    assert!(matches!(spnego::parse_response(&kerberos), Err(Error::Unsupported(_))));
    let twice = der(0xa1, &der(0x30, &[der(0xa2, &der(0x04, b"x")), der(0xa2, &der(0x04, b"y"))].concat()));
    assert!(spnego::parse_response(&twice).is_err());
    // NTLM: without extended session security; TargetInfo past the end.
    let mut weak = fake_challenge();
    weak[20..24].copy_from_slice(&(ntlm::FLAGS & !ntlm::EXTENDED_SESSIONSECURITY).to_le_bytes());
    assert!(matches!(ntlm::parse_challenge(&weak), Err(Error::Unsupported(_))));
    let mut long = fake_challenge();
    long[40] = 0xff;
    assert!(ntlm::parse_challenge(&long).is_err());
    let mut no_eol = fake_challenge();
    no_eol.truncate(no_eol.len() - 4);
    let n = no_eol.len() - 56;
    no_eol[40..42].copy_from_slice(&(n as u16).to_le_bytes());
    assert!(ntlm::parse_challenge(&no_eol).is_err());
}

// ---------------------------------------------------------------------
// A real server: SMB_TEST_SERVER=HOST:PORT, SMB_TEST_SHARE, SMB_TEST_USER,
// SMB_TEST_PASSWORD, and SMB_TEST_ENCRYPTED (a share with `smb encrypt =
// required`) - tools/smb-host-test.sh sets them for the Samba it starts.

struct Tcp {
    stream: std::net::TcpStream,
    start: std::time::Instant,
}

impl Link for Tcp {
    fn send(&mut self, data: &[u8], _deadline: u64) -> Result<()> {
        use std::io::Write;
        self.stream.write_all(data).map_err(|_| Error::Closed)
    }
    fn receive(&mut self, out: &mut [u8], deadline: u64) -> Result<usize> {
        use std::io::Read;
        let left = deadline.saturating_sub(self.now()).max(1);
        self.stream.set_read_timeout(Some(std::time::Duration::from_millis(left))).unwrap();
        match self.stream.read(out) {
            Ok(n) => Ok(n),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Err(Error::TimedOut),
            Err(_) => Err(Error::Closed),
        }
    }
    fn now(&mut self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    fn random(&mut self, out: &mut [u8]) {
        use std::io::Read;
        std::fs::File::open("/dev/urandom").unwrap().read_exact(out).unwrap();
    }
    fn filetime(&mut self) -> u64 {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
        since.as_nanos() as u64 / 100 + 116_444_736_000_000_000
    }
}

fn real(share: &str, password: &str, ciphers: &[u16]) -> Option<Result<Session<Tcp>>> {
    let server = std::env::var("SMB_TEST_SERVER").ok()?;
    let user = std::env::var("SMB_TEST_USER").unwrap();
    let stream = std::net::TcpStream::connect(&server).unwrap();
    let host = server.rsplit_once(':').unwrap().0.to_string();
    let options = Options { server: &host, share, user: &user, domain: "", password, allow_unencrypted: false, ciphers };
    Some(Session::connect(Tcp { stream, start: std::time::Instant::now() }, &options))
}

#[test]
fn a_real_server() {
    let Ok(share) = std::env::var("SMB_TEST_SHARE") else {
        eprintln!("SMB_TEST_SERVER not set: the real server's test is passed over");
        return;
    };
    let password = std::env::var("SMB_TEST_PASSWORD").unwrap();
    // The server picks by its own order (Samba 4.23: AES-128-GCM first),
    // so each cipher alone too.
    for ciphers in [&CIPHERS[..], &[wire::AES_128_GCM][..], &[wire::AES_256_GCM][..]] {
        let mut session = real(&share, &password, ciphers).unwrap().unwrap();
        eprintln!("real server: {} signing, {}", crate::client::signing_name(session.signing), crate::client::cipher_name(session.cipher));
        assert!(ciphers.contains(&session.cipher) && session.encrypted());
        // Written, listed, read back, renamed, removed.
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 253) as u8).collect();
        let (id, _) = session.open("smb-host-test.bin", wire::access::WRITE_DATA | wire::access::READ_DATA, wire::FILE_OVERWRITE_IF, wire::FILE_NON_DIRECTORY_FILE).unwrap();
        for (n, piece) in data.chunks(session.max_write as usize).enumerate() {
            assert_eq!(session.write(&id, (n * session.max_write as usize) as u64, piece).unwrap(), piece.len());
        }
        session.flush(&id).unwrap();
        let mut back = Vec::new();
        loop {
            let piece = session.read(&id, back.len() as u64, 65536).unwrap();
            if piece.is_empty() {
                break;
            }
            back.extend_from_slice(&piece);
        }
        assert!(back == data, "read back");
        session.close(&id).unwrap();
        let (root, _) = session.open("", wire::access::LIST_DIRECTORY, wire::FILE_OPEN, wire::FILE_DIRECTORY_FILE).unwrap();
        assert!(session.list(&root).unwrap().iter().any(|e| e.name == "smb-host-test.bin" && e.info.end_of_file == 300_000));
        session.close(&root).unwrap();
        let (id, _) = session.open("smb-host-test.bin", wire::access::DELETE, wire::FILE_OPEN, 0).unwrap();
        session.rename(&id, "smb-host-test.renamed").unwrap();
        session.close(&id).unwrap();
        let (id, _) = session.open("smb-host-test.renamed", wire::access::DELETE, wire::FILE_OPEN, wire::FILE_DELETE_ON_CLOSE).unwrap();
        session.close(&id).unwrap();
        assert!(matches!(session.open("smb-host-test.renamed", wire::access::READ_DATA, wire::FILE_OPEN, 0), Err(Error::Status(_))));
        session.end();
    }
    assert!(matches!(real(&share, "not the password", &CIPHERS).unwrap(), Err(Error::LoggedOff(_))));
    assert!(matches!(real("no-such-share", &password, &CIPHERS).unwrap(), Err(Error::Status(status::BAD_NETWORK_NAME))));
    if let Ok(encrypted) = std::env::var("SMB_TEST_ENCRYPTED") {
        let mut session = real(&encrypted, &password, &CIPHERS).unwrap().unwrap();
        assert!(session.server_encrypts && session.encrypted());
        session.end();
    }
}

/// review round 3's tests: what takes a session down, and what does not.
#[test]
fn what_ends_a_session_and_what_does_not() {
    // A symbolic link or DFS referral: that request's answer; the
    // session goes on.
    for code in [status::STOPPED_ON_SYMLINK, status::PATH_NOT_COVERED] {
        let mut session = Session::connect(Fake::new("secret", Lie::Answer(4, code)), &options("secret")).unwrap();
        assert!(matches!(session.open("hello.txt", wire::access::READ_DATA, wire::FILE_OPEN, 0), Err(Error::Status(c)) if c == code));
        assert!(session.down().is_none());
        session.echo().unwrap();
    }
    // The server ending the session: down, said so, the link closed.
    for code in [status::NETWORK_SESSION_EXPIRED, status::USER_SESSION_DELETED, status::NETWORK_NAME_DELETED] {
        let mut session = Session::connect(Fake::new("secret", Lie::Answer(4, code)), &options("secret")).unwrap();
        assert!(session.open("hello.txt", wire::access::READ_DATA, wire::FILE_OPEN, 0).is_err());
        assert_eq!(session.down(), Some("the server ended the session"));
        assert!(session.link().closed_by_client);
        assert!(matches!(session.echo(), Err(Error::Down("the server ended the session"))));
    }
    // A request's budget spent: the next exchange is refused (TimedOut),
    // but the stream is in step, so the session stays up.
    let mut session = Session::connect(Fake::new("secret", Lie::Late(4, 5000)), &options("secret")).unwrap();
    session.limit(1000);
    let _ = session.open("hello.txt", wire::access::READ_DATA, wire::FILE_OPEN, 0);
    assert!(matches!(session.echo(), Err(Error::TimedOut)));
    assert!(session.down().is_none() && !session.link().closed_by_client);
    session.unlimit();
    session.echo().unwrap();
    // Said plain, as servers do once their keys are gone: down, with why.
    let mut session = Session::connect(Fake::new("secret", Lie::PlainAnswer(4, status::USER_SESSION_DELETED)), &options("secret")).unwrap();
    assert!(matches!(session.echo(), Err(Error::Down("the server ended the session"))));
    assert_eq!(session.down(), Some("the server ended the session"));
    // A PENDING that is not async: refused, never taken as final.
    let mut session = Session::connect(Fake::new("secret", Lie::SyncPending(4)), &options("secret")).unwrap();
    assert!(matches!(session.echo(), Err(Error::Malformed("a PENDING reply that is not async"))));
    // (Its real reply still owed: the stream is out of step, so down.)
    assert!(session.down().is_some() && session.link().closed_by_client);
    // A budget all but spent: refused before the exchange, still up.
    let mut session = Session::connect(Fake::new("secret", Lie::None), &options("secret")).unwrap();
    session.limit(crate::client::EXCHANGE_MIN_MS - 1);
    assert!(matches!(session.echo(), Err(Error::TimedOut)));
    assert!(session.down().is_none());
    // With exactly EXCHANGE_MIN_MS left (the fake clock moves 1 ms per
    // reading, and `limit` reads it once), the exchange is begun.
    session.limit(crate::client::EXCHANGE_MIN_MS + 1);
    session.echo().unwrap();
    session.unlimit();
    session.echo().unwrap();
    // A silent server: down, and the link closed.
    let mut session = Session::connect(Fake::new("secret", Lie::Silent(4)), &options("secret")).unwrap();
    assert!(session.echo().is_err());
    assert!(session.link().closed_by_client);
    // Names this client does not take are left out and counted.
    let mut session = Session::connect(Fake::new("secret", Lie::None), &options("secret")).unwrap();
    session.link().files.push(("bad:name".into(), b"x".to_vec()));
    session.link().files.push(("also\u{9b}bad".into(), b"x".to_vec()));
    let (root, _) = session.open("", wire::access::LIST_DIRECTORY, wire::FILE_OPEN, wire::FILE_DIRECTORY_FILE).unwrap();
    let listed = session.list(&root).unwrap();
    assert!(listed.iter().all(|entry| entry.name != "bad:name") && listed.iter().any(|entry| entry.name == "hello.txt"));
    assert_eq!(session.skipped, 2);
    assert!(session.down().is_none());
}
