//! Keyboard input: from the bytes a PS/2 keyboard sends to key events.
//!
//! A keyboard does not send characters. It sends a *scancode* for each
//! key pressed and another for each key released - "key 0x23 went down",
//! "key 0x23 came up". Which character that is depends on the layout and
//! on which modifier keys are held, and that is decided here, in
//! software.
//!
//! Scancode set 1, which the PS/2 controller translates every keyboard
//! to by default:
//!   - one byte per press; the same byte with bit 7 set on release
//!   - keys added after the original PC keyboard (arrows, right Ctrl, ...)
//!     are prefixed by 0xE0
//!
//! The decoder is a small state machine: it remembers a pending 0xE0 and
//! which modifiers are down.
//!
//! Its own crate because two sides use it: it began in the kernel, and
//! now runs in the user-mode keyboard driver. Pure logic, so it is tested
//! on the host.

#![cfg_attr(not(test), no_std)]

// For the SSH pty (`pty`): its queues are as long as the client and the
// shell make them, within its bounds. The crates this one uses have it.
extern crate alloc;

pub mod access;
pub mod access_kept;
pub mod asking;
pub mod discipline;
pub mod evdev;
pub mod hangul;
pub mod held;
pub mod ime;
pub mod kana;
pub mod kanji;
pub mod keyboard;
pub mod mousekeys;
pub mod pointer;
pub mod pty;
pub mod serial;
pub mod touch;
pub mod usb;
// The layouts as xkb keymaps, for WebKit (webkit-1): made on the host
// only, by examples/xkb-keymaps.rs and the tests.
#[cfg(any(test, feature = "xkb"))]
pub mod xkb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    Function(u8),
    Shift,
    Control,
    Alt,
    CapsLock,
    Unknown(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub pressed: bool,
}

/// The layouts' tables (K116, K234): for each set-1 scancode from 0x00
/// to 0x56 - the last the ISO keyboards' extra key beside the left
/// Shift - the character it makes, as a string of exactly `TABLE` chars.
/// `\0` where the key makes none. Without and with Shift, and, for the
/// layouts that have one, with AltGr (the right Alt).
///
/// A dead key (K234) is a combining mark (U+0300 grave, U+0301 acute,
/// U+0302 circumflex, U+0303 tilde, U+0308 diaeresis): it makes nothing
/// itself, but marks the next letter - `compose`.
///
/// Found by walking the string (`chars().nth`): under a hundred steps a
/// key press, at a person's typing speed - not worth a second copy of
/// every table as arrays.
const TABLE: usize = 0x57;
const US_PLAIN: &str = "\0\x1b1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
const US_SHIFTED: &str = "\0\x1b!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
const DVORAK_PLAIN: &str = "\0\x1b1234567890[]\x08\t',.pyfgcrl/=\n\0aoeuidhtns-`\0\\;qjkxbmwvz\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
const DVORAK_SHIFTED: &str = "\0\x1b!@#$%^&*(){}\x08\t\"<>PYFGCRL?+\n\0AOEUIDHTNS_~\0|:QJKXBMWVZ\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
const DE_PLAIN: &str = "\0\x1b1234567890ß\u{0301}\x08\tqwertzuiopü+\n\0asdfghjklöä\u{0302}\0#yxcvbnm,.-\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0<";
const DE_SHIFTED: &str = "\0\x1b!\"§$%&/()=?\u{0300}\x08\tQWERTZUIOPÜ*\n\0ASDFGHJKLÖÄ°\0'YXCVBNM;:_\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0>";
const DE_ALTGR: &str = "\0\0¹²³¼½¬{[]}\\\0\0\0@ſ€¶ŧ←↓→øþ\u{0308}~\0\0æſðđŋħ\0ĸł\0\u{0302}′\0’»«¢„“”µ·…–\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
const FR_PLAIN: &str = "\0\x1b&é\"'(-è_çà)=\x08\tazertyuiop\u{0302}$\n\0qsdfghjklmù²\0*wxcvbn,;:!\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0<";
const FR_SHIFTED: &str = "\0\x1b1234567890°+\x08\tAZERTYUIOP\u{0308}£\n\0QSDFGHJKLM%~\0µWXCVBN?./§\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0>";
const FR_ALTGR: &str = "\0\0¹~#{[|`\\^@]}\0\0æ«€¶ŧ←↓→øþ\u{0308}¤\0\0@ßðđŋħ\0ĸłµ\u{0302}¬\0\u{0300}ł»¢„“”\u{0301}•·\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
// layouts-1 (K234): the UK's, Spain's and Italy's, as Linux's xkb has
// them.
// k234-k232-rest-1 (K234): the AltGr tables of de, fr, uk, es and it
// (above and below) are xkb's whole third level, and each has its fourth
// (AltGr with Shift), generated as layouts-2's by `tools/xkb-tables.py`
// (libxkbcommon 1.13.1, xkeyboard-config 2.46: `de`, `fr`, `gb`, `es`,
// `it`); they were a hand-picked subset. The plain and Shift tables came
// back the same but for one key: French Shift+² is ~ (xkb's `fr(basic)`
// TLDE is `twosuperior, asciitilde`), which the hand table had left out.
// French AltGr+é and AltGr+è are xkb's plain ~ and `, no longer dead
// keys (`fr(basic)` has asciitilde and grave there; `fr(latin9)` the
// dead ones).
const GB_PLAIN: &str = "\0\x1b1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0#zxcvbnm,./\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\\";
const GB_SHIFTED: &str = "\0\x1b!\"£$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:@¬\0~ZXCVBNM<>?\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
const GB_ALTGR: &str = "\0\0¹²³€½¾{[]}\\\0\0\0@ſe¶ŧ←↓→øþ\u{0308}\u{0303}\0\0æßðđŋħ\0ĸł\u{0301}\u{0302}|\0\u{0300}«»¢„“”µ•·\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
const ES_PLAIN: &str = "\0\x1b1234567890'¡\x08\tqwertyuiop\u{0300}+\n\0asdfghjklñ\u{0301}º\0çzxcvbnm,.-\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0<";
const ES_SHIFTED: &str = "\0\x1b!\"·$%&/()=?¿\x08\tQWERTYUIOP\u{0302}*\n\0ASDFGHJKLÑ\u{0308}ª\0ÇZXCVBNM;:_\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0>";
const ES_ALTGR: &str = "\0\0|@#~½¬{[]}\\\0\0\0@ſ€¶ŧ←↓→øþ[]\0\0æßðđŋħ\0ĸł\u{0303}{\\\0}«»¢„“”µ•·\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
const IT_PLAIN: &str = "\0\x1b1234567890'ì\x08\tqwertyuiopè+\n\0asdfghjklòà\\\0ùzxcvbnm,.-\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0<";
const IT_SHIFTED: &str = "\0\x1b!\"£$%&/()=?^\x08\tQWERTYUIOPé*\n\0ASDFGHJKLç°|\0§ZXCVBNM;:_\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0>";
const IT_ALTGR: &str = "\0\0¹²³¼½¬{[]}`~\0\0@ſ€¶ŧ←↓→øþ[]\0\0æßðđŋħ\0ĸł@#¬\0\u{0300}«»¢“”ñµ\u{0301}·\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0«";
const DE_ALTGR_SHIFT: &str = "\0\0¡⅛£¤⅜⅝⅞™±°¿\0\0\0Ω§€®Ŧ¥↑ıØÞ\0¯\0\0ÆẞÐªŊĦ\0&Ł\0\0″\0\0›‹©‚‘’º×÷—\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
const FR_ALTGR_SHIFT: &str = "\0\0¡⅛£$⅜⅝⅞™±°¿\0\0\0Æ<¢®Ŧ¥↑ıØÞ\0\0\0\0ΩẞÐªŊĦ\0&Łº\0¬\0\0Ł>©‚‘’\0×÷\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0¦";
const GB_ALTGR_SHIFT: &str = "\0\0¡⅛£¼⅜⅝⅞™±°¿\0\0\0Ω§E®Ŧ¥↑ıØÞ\0\0\0\0ÆẞÐªŊĦ\0&Ł\0\0|\0\0<>©‚‘’º×÷\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0¦";
const ES_ALTGR_SHIFT: &str = "\0\0¡⅛£$⅜⅝⅞™±°¿\0\0\0Ω§¢®Ŧ¥↑ıØÞ\0\0\0\0ÆẞÐªŊĦ\0&Ł\0\0\\\0\0<>©‚‘’º×÷\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0¦";
const IT_ALTGR_SHIFT: &str = "\0\0¡\0\u{0303}⅛⅜⅝⅞™±\0¿\u{0302}\0\0Ω§¢®Ŧ¥↑ıØÞ{}\0\0ÆẞÐªŊĦ\0&Ł\0\0¦\0\0<>©‘’Ñº×\u{0308}÷\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0»";

// layouts-2 (K234): Colemak, Swedish, Finnish, Portuguese, Swiss German
// and Russian, from xkb's `us(colemak)`, `se`, `fi`, `pt`, `ch(de)` and
// `ru` (xkeyboard-config 2.46, /usr/share/X11/xkb/symbols). Generated,
// not typed: libxkbcommon compiled each layout and was asked, key by
// key, what Shift and AltGr (ISO_Level3_Shift, Mod5) make; the US
// tables gave the keys that make no character (Escape to Space, the
// keypad's *). Unlike the five above, the AltGr tables are xkb's whole
// third level, the signs `latin` adds included (ł æ ß ...): a key with
// no third level makes nothing with AltGr, as in the five above (xkb
// would give its plain character). xkb's dead keys other than the five
// `compose` knows (cedilla, ogonek, caron, ...) make nothing.
const COLEMAK_PLAIN: &str = "\0\x1b1234567890-=\x08\tqwfpgjluy;[]\n\0arstdhneio'`\0\\zxcvbkm,./\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0-";
const COLEMAK_SHIFTED: &str = "\0\x1b!@#$%^&*()_+\x08\tQWFPGJLUY:{}\n\0ARSTDHNEIO\"~\0|ZXCVBKM<>?\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0_";
const COLEMAK_ALTGR: &str = "\0\0¡ºª¢€ħðþ‘’–×\0\0äåãø\0đłúüö«»\0\0á\u{0300}ß\u{0301}\u{0308}\0ñéíóõ\u{0303}\0~æ\u{0302}çœ\0\0\0\0\0¿\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0–";
const SE_PLAIN: &str = "\0\x1b1234567890+\u{0301}\x08\tqwertyuiopå\u{0308}\n\0asdfghjklöä§\0'zxcvbnm,.-\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0<";
const SE_SHIFTED: &str = "\0\x1b!\"#¤%&/()=?\u{0300}\x08\tQWERTYUIOPÅ\u{0302}\n\0ASDFGHJKLÖÄ½\0*ZXCVBNM;:_\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0>";
const SE_ALTGR: &str = "\0\0¡@£$€¥{[]}\\±\0\0ωσ€®þ←↓→œπ\u{0308}\u{0303}\0\0ªßðđŋħ\0ĸłøæ¶\0´«»©„“”µ\0·\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
// Finland's (xkb's default `fi`, SFS 5966 "kotoistus"): Sweden's keys
// without and with Shift (`Layout::tables` uses SE_PLAIN, SE_SHIFTED),
// but an AltGr of its own: € on E only (Sweden has it on 5 too, where
// Finland has ‰), ə ʒ ı, more dead keys, and the plain letter on
// AltGr where Sweden has `latin(type2)`'s signs (AltGr+Q is q, not ω).
const FI_ALTGR: &str = "\0\0\0@£$‰‚{[]}\\\0\0\0qw€rþyuıœ\0\0\u{0303}\0\0əßðfghjĸ\0øæ\0\0\0ʒ×cvbŋµ’\0–\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
const PT_PLAIN: &str = "\0\x1b1234567890'«\x08\tqwertyuiop+\u{0301}\n\0asdfghjklçº\\\0\u{0303}zxcvbnm,.-\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0<";
const PT_SHIFTED: &str = "\0\x1b!\"#$%&/()=?»\x08\tQWERTYUIOP*\u{0300}\n\0ASDFGHJKLÇª|\0\u{0302}ZXCVBNM;:_\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0>";
const PT_ALTGR: &str = "\0\0¹@£§½¬{[]}\\\0\0\0@ſ€¶ŧ←↓→øþ\u{0308}\u{0303}\0\0æßðđŋħ\0ĸł\u{0301}\u{0302}¬\0\u{0300}«»¢„“”µ•·\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\\";
const CH_PLAIN: &str = "\0\x1b1234567890'\u{0302}\x08\tqwertzuiopü\u{0308}\n\0asdfghjklöä§\0$yxcvbnm,.-\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0<";
const CH_SHIFTED: &str = "\0\x1b+\"*ç%&/()=?\u{0300}\x08\tQWERTZUIOPè!\n\0ASDFGHJKLéà°\0£YXCVBNM;:_\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0>";
const CH_ALTGR: &str = "\0\0|@#¼½¬|¢]}\u{0301}\u{0303}\0\0@ſ€¶ŧ←↓→œþ[]\0\0æßðđŋħ\0ĸł\u{0301}{¬\0}«»¢„“”µ•·\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\\";
// Russian, ЙЦУКЕН. xkb's `ru` has no AltGr: its right Alt is Alt_R.
const RU_PLAIN: &str = "\0\x1b1234567890-=\x08\tйцукенгшщзхъ\n\0фывапролджэё\0\\ячсмитьбю.\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0/";
const RU_SHIFTED: &str = "\0\x1b!\"№;%:?*()_+\x08\tЙЦУКЕНГШЩЗХЪ\n\0ФЫВАПРОЛДЖЭЁ\0/ЯЧСМИТЬБЮ,\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
// k234-scripts-1 (K234): xkb's fourth level, AltGr with Shift, for the
// layouts whose AltGr is already xkb's whole third level (the five
// above, and Greek and Ukrainian below). Generated the same way as
// layouts-2's tables (libxkbcommon 1.13.1, xkeyboard-config 2.46; the
// generator, given Shift and Mod5 together, was asked the keysym and its
// level): a key whose type gives no third or fourth level for AltGr+Shift
// makes nothing, xkb's dead keys other than `compose`'s five make
// nothing. The generator gave layouts-2's plain, Shift and AltGr tables
// of these five again, character for character. Colemak's many `~` are
// xkb's (`us(colemak_base)` has asciitilde on a dozen fourth levels).
// The first five layouts (de, fr, uk, es, it) had a subset of AltGr and
// no fourth level until k234-k232-rest-1, which made them xkb's whole.
const COLEMAK_ALTGR_SHIFT: &str = "\0\0¹²³£¥ĦÐÞ“”—÷\0\0ÄÅÃØ~ĐŁÚÜÖ‹›\0\0Á~ẞ\0~~ÑÉÍÓÕ~\0~Æ~ÇŒ~~~~~~\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0—";
const SE_ALTGR_SHIFT: &str = "\0\0¹²³¼‰√÷«»°¿¬\0\0ΩΣ¢™Þ¥↑ıŒΠ\0\0\0\0ºẞÐªŊĦ\0†ŁØÆ¾\0×<>🄯‚‘’º\0…\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0¦";
const FI_ALTGR_SHIFT: &str = "\0\0¡”»«“„\0<>°¿\0\0\0QW\0RÞYU|Œ\0\0\0\0\0ƏẞÐFGHJ\0\0ØÆ\0\0\0Ʒ·CVBŊ—‘\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0¦";
const PT_ALTGR_SHIFT: &str = "\0\0¡⅛£$⅜⅝⅞™±°¿\0\0\0Ω§¢®Ŧ¥↑ıØÞ\0\0\0\0ÆẞÐªŊĦ\0&Ł\0\0¬\0\0<>©‚‘’º×÷\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\\";
const CH_ALTGR_SHIFT: &str = "\0\0¡⅛£$⅜⅝⅞™±°¿\0\0\0Ω§E®Ŧ¥↑ıŒÞ\0\0\0\0ÆẞÐªŊĦ\0&Ł\0\0¬\0\0<>©‚‘’º×÷\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0¦";
// Greek (xkb's `gr`, section `basic`: `gr(simple)` with a third and
// fourth level, the right Alt AltGr). The Q key is `;` `:`, the W key
// final sigma ς; the dead keys are the tonos (´, plain on the key right
// of Λ) and the dialytika (¨, its Shift), both `compose` knows for Greek
// (ά έ ή ί ό ύ ώ, ϊ ϋ, and both together ΐ ΰ). AltGr's archaic letters
// and signs (ϛ ϝ ϟ ϡ € ® § ...) are xkb's too; its dead iota, macron,
// breve, psili and dasia make nothing (`compose` does not know them).
const GR_PLAIN: &str = "\0\x1b1234567890-=\x08\t;ςερτυθιοπ[]\n\0ασδφγηξκλ\u{0301}'`\0\\ζχψωβνμ,./\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0«";
const GR_SHIFTED: &str = "\0\x1b!@#$%^&*()_+\x08\t:ΣΕΡΤΥΘΙΟΠ{}\n\0ΑΣΔΦΓΗΞΚΛ\u{0308}\"~\0|ΖΧΨΩΒΝΜ<>?\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0»";
const GR_ALTGR: &str = "\0\0•½£¼€ϰϗ₯¦°±\0\0\0·ϛ€®\0ϒϑͻϙϡ\u{0303}\0\0\0\0§↓ϕϝϳͼϟϲ\u{0301}\u{0300}―\0¬ͽ→©ϖϐʹϻ«»\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
const GR_ALTGR_SHIFT: &str = "\0\0¹²³¾‰¶Ϗ¤‘’\0\0\0\0\0Ϛϵϱ\0¥ϴϽϘϠ\0\0\0\0\0\0↑ΦϜͿϾϞϹ\0\0\0\0\0Ͽ←\0\0\0͵Ϻ…·\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0¦";
// Ukrainian (xkb's default `ua`, section `unicode`: the Windows
// ЙЦУКЕН of `ua(legacy)` with ї і є ґ in place of Russian's ъ ы э ё, the
// apostrophe left of 1 (ʼ with Shift), and a third and fourth level of
// other Slavic Cyrillic (ё ъ ы э for Russian, ј џ ў љ њ ђ ћ for
// Belarusian and Serbian), ₴ on AltGr+Shift+3). The only key left out:
// AltGr+` is xkb's U+0301, a combining acute typed as a character (the
// stress mark), which these tables would read as a dead key - so it
// makes nothing here.
const UA_PLAIN: &str = "\0\x1b1234567890-=\x08\tйцукенгшщзхї\n\0фівапролджє'\0ґячсмитьбю.\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0/";
const UA_SHIFTED: &str = "\0\x1b!\"№;%:?*()_+\x08\tЙЦУКЕНГШЩЗХЇ\n\0ФІВАПРОЛДЖЄʼ\0ҐЯЧСМИТЬБЮ,\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
const UA_ALTGR: &str = "\0\0¹²§$°<>•[]—≠\0\0јџў®ёњґ\0\0\0\0ъ\0\0\0ы\0\0\0\0\0љђ\0э\0\0\\\0ћ©\0\0™\0«»/\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
const UA_ALTGR_SHIFT: &str = "\0\0\0’₴€\0\0\0\0{}–±\0\0ЈЏЎ\0ЁЊҐ\0\0\0\0Ъ\0\0\0Ы\0\0\0\0\0ЉЂ\0Э~\0|\0Ћ\0\0\0\0\0„“…\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0¦";
// k234-ime-2 (K234): Bulgarian and Serbian, generated as the tables
// above (libxkbcommon 1.13.1, xkeyboard-config 2.46, the generator first
// giving every table of layouts-2 and k234-scripts-1 back character for
// character).
// Bulgarian (xkb's default `bg`, section `bds`: BDS 5237:2006, the
// state standard): its letters where the standard puts them (, у е и ш
// щ on the top row, ь я а о ж on the home row, ѝ on the ISO key), the
// digits' Shift ! ? + " % = : / – №. xkb's `bg` leaves the right Alt as
// Alt_R (its file asks that it "not include level3(ralt_switch)": the
// third and fourth levels are for those who choose the lv3 option), so
// it has no AltGr here, as Russian.
const BG_PLAIN: &str = "\0\x1b1234567890-.\x08\t,уеишщксдзц;\n\0ьяаожгтнвмч(\0„юйъэфхпрлб\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0ѝ";
const BG_SHIFTED: &str = "\0\x1b!?+\"%=:/–№$€\x08\tыУЕИШЩКСДЗЦ§\n\0ѝЯАОЖГТНВМЧ)\0“ЮЙЪЭФХПРЛБ\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0Ѝ";
// Serbian (xkb's default `rs`, section `basic`: Cyrillic, QWERTZ - љ њ
// on Q W, з on Y, ж on Z and the backslash key, ђ ш ч ћ where German has
// its umlauts). AltGr and AltGr+Shift are xkb's `rs(cyrlevel3)`: the
// signs and arrows, € on E, dead ^ ` ´ on 3, 7 and 9 (its dead caron,
// breve, ring, ogonek, double acute, dot and cedilla make nothing, as on
// the other layouts: `compose` knows only the five).
const RS_PLAIN: &str = "\0\x1b1234567890'+\x08\tљњертзуиопшђ\n\0асдфгхјклчћ`\0жжџцвбнм,.-\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0<";
const RS_SHIFTED: &str = "\0\x1b!\"#$%&/()=?*\x08\tЉЊЕРТЗУИОПШЂ\n\0АСДФГХЈКЛЧЋ~\0ЖЖЏЦВБНМ;:_\0*\0 \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0>";
const RS_ALTGR: &str = "\0\0\0\0\u{0302}\0\0\0\u{0300}\0\u{0301}\0\0\0\0\0\\|€¶…←↓→§\0÷×\0\0\0„“[]\0\0\0\0\0\0°\0¤‘’¢@{}^<>—\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0|";
const RS_ALTGR_SHIFT: &str = "\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0£®\0¥↑\0\0\0\0\0\0\0\0»«\0\0\0\0\0\0\0\0¬\0\0\0\0©\0\0\0\0\0\0–\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0¦";

/// Which character each key makes (K116, K234): chosen in user space, by
/// the display (`display layout NAME`), not built into a driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Us,
    Dvorak,
    /// German, QWERTZ: umlauts and ß on their keys, AltGr's @ € { [ ] }
    /// \\ ~ | µ, dead ´ ` ^.
    De,
    /// French, AZERTY: é è ç à ù on their keys, the digits with Shift,
    /// AltGr's ~ # { [ | ` \\ ^ @ ] } €, dead ^ ¨ (and ~ ` on AltGr).
    Fr,
    /// The UK's: £ on Shift+3, " and @ swapped, # ~ beside Enter, \\ |
    /// beside the left Shift; AltGr's € on 4.
    Uk,
    /// Spanish: ñ ç º ¡ on their keys, ¿ ª with Shift; dead ` ´ (and ^ ¨
    /// with Shift, ~ on AltGr+ñ); AltGr's | @ # ~ € [ ] { } \\.
    Es,
    /// Italian: è ò à ù ì on their keys, é ç ° § with Shift; AltGr's
    /// [ ] on è +, @ # on ò à, { [ ] } on 7-0, €. No dead keys.
    It,
    /// Colemak (layouts-2, xkb's `us(colemak)`): the letters moved, the
    /// rest the US's, the ISO key `-` `_`; Caps Lock is a second
    /// Backspace. AltGr's accented letters (á é í ó ú ñ ä å ã ø ö ü),
    /// signs, and dead ` ´ ¨ ^ ~.
    Colemak,
    /// Swedish (`se`): å ö ä on their keys, dead ´ ` ¨ ^ (and ~ on
    /// AltGr), § ½ left of 1; AltGr's @ £ $ € { [ ] } \\ and | on the
    /// ISO key.
    Se,
    /// Finnish (`fi`): Sweden's keys without and with Shift exactly, an
    /// AltGr of its own (€ on E, ‰ on 5, ə ʒ ı ø æ).
    Fi,
    /// Portuguese (`pt`): ç º « on their keys, dead ´ ` ~ ^; AltGr's
    /// @ £ § { [ ] } \\ €.
    Pt,
    /// Swiss German (`ch(de)`, QWERTZ): ü ö ä on their keys, è é à with
    /// Shift, dead ^ ` ¨ (´ ~ on AltGr); AltGr's | @ # ¢ [ ] { } € \\.
    Ch,
    /// Russian (`ru`, ЙЦУКЕН): Cyrillic letters, № on Shift+3; no
    /// AltGr. With Ctrl or Alt held, a key makes the US character (Ctrl+С
    /// is Ctrl-C), as terminals on Linux fall back to a Latin layout for
    /// shortcuts.
    Ru,
    /// Greek (`gr`, k234-scripts-1): the Greek letters on their Latin
    /// look-alikes' keys, `;` on Q and ς on W, the dead tonos (´) and
    /// dialytika (¨) right of Λ; AltGr and AltGr+Shift xkb's third and
    /// fourth levels. Ctrl and Alt make the US keys, as on Russian.
    Gr,
    /// Ukrainian (`ua`, k234-scripts-1): ЙЦУКЕН with ї і є ґ, the
    /// apostrophe left of 1; AltGr and AltGr+Shift xkb's third and fourth
    /// levels (other Slavic Cyrillic, ₴). Ctrl and Alt make the US keys.
    Ua,
    /// Bulgarian (`bg`, k234-ime-2): BDS 5237:2006, the state standard;
    /// no AltGr, as xkb's default. Ctrl and Alt make the US keys.
    Bg,
    /// Serbian (`rs`, k234-ime-2): Cyrillic on QWERTZ (љ њ on Q W);
    /// AltGr and AltGr+Shift xkb's third and fourth levels. Ctrl and Alt
    /// make the US keys.
    Rs,
}

impl Layout {
    /// Their places are the settings window's and `search`'s values for
    /// `abi::display::LAYOUT`: new layouts go at the end.
    pub const ALL: [Layout; 17] = [
        Layout::Us,
        Layout::Dvorak,
        Layout::De,
        Layout::Fr,
        Layout::Uk,
        Layout::Es,
        Layout::It,
        Layout::Colemak,
        Layout::Se,
        Layout::Fi,
        Layout::Pt,
        Layout::Ch,
        Layout::Ru,
        Layout::Gr,
        Layout::Ua,
        Layout::Bg,
        Layout::Rs,
    ];

    /// Its name, as `display layout` takes it.
    pub fn name(self) -> &'static str {
        match self {
            Layout::Us => "us",
            Layout::Dvorak => "dvorak",
            Layout::De => "de",
            Layout::Fr => "fr",
            Layout::Uk => "uk",
            Layout::Es => "es",
            Layout::It => "it",
            Layout::Colemak => "colemak",
            Layout::Se => "se",
            Layout::Fi => "fi",
            Layout::Pt => "pt",
            Layout::Ch => "ch",
            Layout::Ru => "ru",
            // xkb's names: `uk` is already the UK's here (layouts-1),
            // and xkb's Ukrainian is `ua` too.
            Layout::Gr => "gr",
            Layout::Ua => "ua",
            // xkb's names (Serbia's is `rs`, its ISO 3166 code).
            Layout::Bg => "bg",
            Layout::Rs => "rs",
        }
    }

    /// The name as the panel shows it (layout-shown-1): at most six
    /// letters, the room the clock leaves (38 pixels at 6 a letter). The
    /// name itself but Colemak's, `cmk`, the Colemak project's own short
    /// form.
    pub fn short(self) -> &'static str {
        match self {
            Layout::Colemak => "cmk",
            layout => layout.name(),
        }
    }

    pub fn from_name(name: &[u8]) -> Option<Layout> {
        Layout::ALL.into_iter().find(|layout| layout.name().as_bytes() == name)
    }

    /// Plain, shifted, AltGr's - None where the right Alt is Alt - and
    /// AltGr+Shift's, xkb's fourth level (k234-scripts-1) - None where
    /// AltGr+Shift is AltGr alone.
    fn tables(self) -> (&'static str, &'static str, Option<&'static str>, Option<&'static str>) {
        match self {
            Layout::Us => (US_PLAIN, US_SHIFTED, None, None),
            Layout::Dvorak => (DVORAK_PLAIN, DVORAK_SHIFTED, None, None),
            Layout::De => (DE_PLAIN, DE_SHIFTED, Some(DE_ALTGR), Some(DE_ALTGR_SHIFT)),
            Layout::Fr => (FR_PLAIN, FR_SHIFTED, Some(FR_ALTGR), Some(FR_ALTGR_SHIFT)),
            Layout::Uk => (GB_PLAIN, GB_SHIFTED, Some(GB_ALTGR), Some(GB_ALTGR_SHIFT)),
            Layout::Es => (ES_PLAIN, ES_SHIFTED, Some(ES_ALTGR), Some(ES_ALTGR_SHIFT)),
            Layout::It => (IT_PLAIN, IT_SHIFTED, Some(IT_ALTGR), Some(IT_ALTGR_SHIFT)),
            Layout::Colemak => (COLEMAK_PLAIN, COLEMAK_SHIFTED, Some(COLEMAK_ALTGR), Some(COLEMAK_ALTGR_SHIFT)),
            Layout::Se => (SE_PLAIN, SE_SHIFTED, Some(SE_ALTGR), Some(SE_ALTGR_SHIFT)),
            Layout::Fi => (SE_PLAIN, SE_SHIFTED, Some(FI_ALTGR), Some(FI_ALTGR_SHIFT)),
            Layout::Pt => (PT_PLAIN, PT_SHIFTED, Some(PT_ALTGR), Some(PT_ALTGR_SHIFT)),
            Layout::Ch => (CH_PLAIN, CH_SHIFTED, Some(CH_ALTGR), Some(CH_ALTGR_SHIFT)),
            Layout::Ru => (RU_PLAIN, RU_SHIFTED, None, None),
            Layout::Gr => (GR_PLAIN, GR_SHIFTED, Some(GR_ALTGR), Some(GR_ALTGR_SHIFT)),
            Layout::Ua => (UA_PLAIN, UA_SHIFTED, Some(UA_ALTGR), Some(UA_ALTGR_SHIFT)),
            Layout::Bg => (BG_PLAIN, BG_SHIFTED, None, None),
            Layout::Rs => (RS_PLAIN, RS_SHIFTED, Some(RS_ALTGR), Some(RS_ALTGR_SHIFT)),
        }
    }

    /// Whether the right Alt is AltGr, a third layer of characters,
    /// rather than a second Alt.
    pub fn has_altgr(self) -> bool {
        self.tables().2.is_some()
    }

    /// Whether the layout's letters are not Latin (layouts-2: Russian;
    /// k234-scripts-1: Greek and Ukrainian; k234-ime-2: Bulgarian and
    /// Serbian),
    /// so that with Ctrl or Alt held its keys make the US characters:
    /// Ctrl+С (the C key) must still be Ctrl-C, and Alt+Ф (the A key)
    /// ESC a - `terminal_bytes` makes control codes and ESC sequences
    /// of ASCII only, and the Cyrillic letter would make neither. What
    /// VTE, Konsole and GTK do on Linux (the first Latin layout's
    /// keysym for a shortcut).
    fn latin_shortcuts(self) -> bool {
        matches!(self, Layout::Ru | Layout::Gr | Layout::Ua | Layout::Bg | Layout::Rs)
    }

    /// Whether Caps Lock is a Backspace (xkb's `us(colemak)`: `key
    /// <CAPS> { [ BackSpace ] }`, Colemak's own choice - Backspace under
    /// the home row's little finger).
    fn caps_is_backspace(self) -> bool {
        matches!(self, Layout::Colemak)
    }
}

/// Whether `c` is a dead key's mark (K234).
fn is_dead(c: char) -> bool {
    matches!(c, '\u{0300}' | '\u{0301}' | '\u{0302}' | '\u{0303}' | '\u{0308}')
}

/// Greek's tonos and dialytika together (U+0344, COMBINING GREEK
/// DIALYTIKA TONOS): never in a table, the mark `Decoder` composes with
/// when both dead keys came (k234-scripts-1).
const DIALYTIKA_TONOS: char = '\u{0344}';

/// A dead key's mark on `base` (K234): the precomposed letter, the
/// accent alone for a space, None if the two do not combine. The acute
/// is also Greek's tonos and the diaeresis its dialytika
/// (k234-scripts-1): on the Greek vowels they make the monotonic
/// letters, as X11's Compose does (`<dead_acute> <Greek_alpha>` is ά).
pub fn compose(mark: char, base: char) -> Option<char> {
    const PAIRS: [(char, &str, &str); 6] = [
        ('\u{0301}', "aeiouyAEIOUY αεηιουωΑΕΗΙΟΥΩ", "áéíóúýÁÉÍÓÚÝ´άέήίόύώΆΈΉΊΌΎΏ"),
        ('\u{0300}', "aeiouAEIOU ", "àèìòùÀÈÌÒÙ`"),
        ('\u{0302}', "aeiouAEIOU ", "âêîôûÂÊÎÔÛ^"),
        ('\u{0308}', "aeiouyAEIOU ιυΙΥ", "äëïöüÿÄËÏÖÜ¨ϊϋΪΫ"),
        ('\u{0303}', "anoANO ", "ãñõÃÑÕ~"),
        (DIALYTIKA_TONOS, "ιυ ", "ΐΰ΅"),
    ];
    let (_, bases, results) = PAIRS.iter().find(|(m, _, _)| *m == mark)?;
    let at = bases.chars().position(|b| b == base)?;
    results.chars().nth(at)
}

#[derive(Default)]
pub struct Decoder {
    extended: bool,
    /// The key code (Linux's numbering, `evdev`) of the last key decoded:
    /// what a window is told besides the bytes (K42). 0 before any.
    last: u16,
    left_shift: bool,
    right_shift: bool,
    control: bool,
    alt: bool,
    caps_lock: bool,
    /// The right Alt, on a layout where it is AltGr (K234).
    alt_gr: bool,
    /// A dead key's mark, waiting for the next character (K234).
    dead: Option<char>,
    /// The dead key's before `dead`, if two came one after the other
    /// (k234-scripts-1: Greek's tonos and dialytika together).
    dead_before: Option<char>,
    layout: Layout,
    /// US in place of `layout` for now, switched by Alt+Shift
    /// (layouts-2, `Decoder::active`).
    second: bool,
    /// Alt and Shift are down and nothing else was pressed since: their
    /// release switches between `layout` and US.
    switch_armed: bool,
    /// Another key was pressed while Alt or Shift was down: no switch
    /// until both are up again.
    switch_spoiled: bool,
    /// A switch not yet asked for by `take_switch`: from, to.
    switched: Option<(Layout, Layout)>,
}

impl Decoder {
    pub const fn new() -> Decoder {
        Decoder {
            extended: false,
            last: 0,
            left_shift: false,
            right_shift: false,
            control: false,
            alt: false,
            caps_lock: false,
            alt_gr: false,
            dead: None,
            dead_before: None,
            layout: Layout::Us,
            second: false,
            switch_armed: false,
            switch_spoiled: false,
            switched: None,
        }
    }

    /// The layout characters are made with from now on (K116); chosen,
    /// it is the one in use, not US (`active`).
    pub fn set_layout(&mut self, layout: Layout) {
        self.layout = layout;
        self.second = false;
        self.alt_gr = false;
        self.dead = None;
        self.dead_before = None;
    }

    /// The layout chosen (`set_layout`), whichever is in use.
    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// The layout keys make characters in now (layouts-2): the chosen
    /// one, or US after Alt+Shift - pressed together and released with
    /// no other key between, as xkb's `grp:alt_shift_toggle` and
    /// Windows switch. Each chosen layout has US as its second: on
    /// Russian, a shell command, `display layout us` included, could
    /// not be typed at all without it. Latin layouts get it too, the
    /// same rule everywhere (Alt+Shift alone does nothing else here).
    pub fn active(&self) -> Layout {
        if self.second { Layout::Us } else { self.layout }
    }

    /// The last Alt+Shift switch, once: from, to. For the display's log.
    pub fn take_switch(&mut self) -> Option<(Layout, Layout)> {
        self.switched.take()
    }

    pub fn control_held(&self) -> bool {
        self.control
    }

    /// Either Alt is down: `terminal_bytes` sends Alt + a letter as ESC
    /// and the letter, and Alt with an arrow as its ESC [ 1 ; 3 form.
    pub fn alt_held(&self) -> bool {
        self.alt
    }

    /// The key code of the key the last event that `feed` returned was
    /// about (`evdev`'s numbering, which names keys, not characters: 30
    /// is the A key, whatever the layout or Shift make of it) - K42.
    pub fn code(&self) -> u16 {
        self.last
    }

    /// Feeds one byte from the keyboard. Returns an event once a whole
    /// scancode has arrived (a prefix alone produces nothing).
    pub fn feed(&mut self, byte: u8) -> Option<KeyEvent> {
        if byte == 0xE0 {
            self.extended = true;
            return None;
        }
        let extended = core::mem::take(&mut self.extended);
        let pressed = byte & 0x80 == 0;
        let code = byte & 0x7F;
        self.last = evdev::from_scancode(extended, code).unwrap_or(0);

        let key = if extended {
            match code {
                0x1C => Key::Enter, // keypad Enter
                0x1D => Key::Control,
                0x38 => Key::Alt,
                0x47 => Key::Home,
                0x48 => Key::Up,
                0x49 => Key::PageUp,
                0x4B => Key::Left,
                0x4D => Key::Right,
                0x4F => Key::End,
                0x50 => Key::Down,
                0x51 => Key::PageDown,
                0x52 => Key::Insert,
                0x53 => Key::Delete,
                0x35 => Key::Char('/'), // keypad /
                // The left and right Super keys and the menu key (K233):
                // nothing for a terminal, their codes for the display.
                0x5B..=0x5D => Key::Unknown(code),
                // The volume keys (K237) likewise: no bytes for a
                // terminal, their codes (113-115) for the display.
                0x20 | 0x2E | 0x30 => Key::Unknown(code),
                // 0x2A/0x37 are halves of Print Screen's "fake shift"
                // sequence; ignore them rather than report Shift.
                _ => return None,
            }
        } else {
            match code {
                0x01 => Key::Escape,
                0x0E => Key::Backspace,
                0x0F => Key::Tab,
                0x1C => Key::Enter,
                0x1D => Key::Control,
                0x2A | 0x36 => Key::Shift,
                0x38 => Key::Alt,
                0x3A if self.active().caps_is_backspace() => Key::Backspace,
                0x3A => Key::CapsLock,
                0x3B..=0x44 => Key::Function(code - 0x3B + 1),
                0x57 => Key::Function(11),
                0x58 => Key::Function(12),
                _ => match self.character(code, pressed) {
                    Some(c) => Key::Char(c),
                    None => Key::Unknown(code),
                },
            }
        };

        // Alt+Shift's switch (layouts-2): Alt here is an Alt, not AltGr
        // (AltGr+Shift is a level of characters in xkb).
        let alt_gr_key = key == Key::Alt && extended && self.active().has_altgr();
        let switch_key = key == Key::Shift || (key == Key::Alt && !alt_gr_key);

        match (key, code) {
            (Key::Shift, 0x2A) => self.left_shift = pressed,
            (Key::Shift, _) => self.right_shift = pressed,
            (Key::Control, _) => self.control = pressed,
            // The right Alt let go ends both: a switch between its down
            // and its up (US has no AltGr, Swiss German has) must not
            // leave Alt or AltGr held for ever.
            (Key::Alt, _) if extended && !pressed => {
                self.alt = false;
                self.alt_gr = false;
            }
            // The right Alt, where the layout has AltGr: a layer of
            // characters, not Alt - AltGr+Q is '@', not ESC q.
            (Key::Alt, _) if alt_gr_key => self.alt_gr = pressed,
            (Key::Alt, _) => self.alt = pressed,
            (Key::CapsLock, _) if pressed => self.caps_lock = !self.caps_lock,
            _ => {}
        }

        let shift = self.left_shift || self.right_shift;
        if pressed {
            // Any other key with them - Alt+Shift+Tab, Alt+Shift+F4, a
            // capital typed with Shift before Alt - or Ctrl held makes a
            // chord, not a switch.
            if !switch_key && (shift || self.alt) {
                self.switch_spoiled = true;
            }
            self.switch_armed = switch_key && self.alt && shift && !self.control && !self.switch_spoiled;
        } else if !shift && !self.alt {
            self.switch_spoiled = false;
            self.switch_armed = false;
        } else if switch_key && core::mem::take(&mut self.switch_armed) && self.layout != Layout::Us {
            let from = self.active();
            self.second = !self.second;
            self.alt_gr = false;
            self.dead = None;
            self.dead_before = None;
            self.switched = Some((from, self.active()));
        }
        Some(KeyEvent { key, pressed })
    }

    fn character(&mut self, code: u8, pressed: bool) -> Option<char> {
        let index = code as usize;
        if index >= TABLE {
            return None;
        }
        // Ctrl and Alt on a non-Latin layout: the US key's character
        // (`Layout::latin_shortcuts`). AltGr is not Alt: AltGr alone keeps
        // Greek's and Ukrainian's third level; with Ctrl or Alt as well,
        // the US key (US has no AltGr).
        let layout = if (self.control || self.alt) && self.active().latin_shortcuts() { Layout::Us } else { self.active() };
        let (plain_table, shifted_table, altgr_table, altgr_shift_table) = layout.tables();
        let plain = plain_table.chars().nth(index)?;
        if plain == '\0' || plain.is_ascii_control() {
            return None; // Escape, Backspace, Tab, Enter are handled above
        }
        let shift = self.left_shift || self.right_shift;
        let shifted = shifted_table.chars().nth(index).unwrap_or('\0');
        let c = match altgr_table.filter(|_| self.alt_gr) {
            Some(third) => {
                let third = third.chars().nth(index).unwrap_or('\0');
                match altgr_shift_table {
                    // xkb's fourth level (k234-scripts-1): AltGr with
                    // Shift. Caps Lock works on it as on the first two:
                    // where the fourth is the third's capital (ä Ä, ð Ð,
                    // ј Ј), it flips the two - xkb's FOUR_LEVEL_ALPHABETIC
                    // and _SEMIALPHABETIC types; elsewhere it does nothing.
                    Some(fourth) => {
                        let fourth = fourth.chars().nth(index).unwrap_or('\0');
                        let letter = third.is_alphabetic() && third.to_uppercase().eq(core::iter::once(fourth));
                        let use_fourth = if letter { shift != self.caps_lock } else { shift };
                        if use_fourth { fourth } else { third }
                    }
                    // No fourth level (no layout with AltGr is without
                    // one since k234-k232-rest-1): AltGr+Shift is AltGr.
                    None => third,
                }
            }
            None => {
                // Caps Lock flips the case of letters only - not digits,
                // symbols, or a French é whose Shift is 2.
                let letter = plain.is_alphabetic() && plain.to_uppercase().eq(core::iter::once(shifted));
                let use_shifted = if letter { shift != self.caps_lock } else { shift };
                if use_shifted { shifted } else { plain }
            }
        };
        if c == '\0' {
            return None;
        }
        // A key let go names its character and changes no dead key
        // (k234-scripts-1, bug 1): a dead key's up is not a second dead
        // key, and a letter's up, after a dead key pressed while the
        // letter was still down (fast typing rolls keys over), must leave
        // the mark for the next letter.
        if !pressed {
            return (!is_dead(c)).then_some(c);
        }
        // Dead keys (K234): a mark waits; the next character takes it -
        // a letter it combines with becomes one character, a space
        // makes the accent alone, anything else comes as it is (the
        // mark dropped). A second dead key replaces the first - but for
        // the one pair that has letters of its own (k234-scripts-1):
        // the tonos and the dialytika, in either order, then ι or υ make
        // ΐ or ΰ, and a space ΅, as X11's Compose (en_US and el_GR) has
        // them. Any other base takes the newer mark, as before.
        if is_dead(c) {
            self.dead_before = self.dead.replace(c);
            return None;
        }
        let before = self.dead_before.take();
        match self.dead.take() {
            Some(mark) => {
                let both = matches!((before, mark), (Some('\u{0301}'), '\u{0308}') | (Some('\u{0308}'), '\u{0301}'));
                let together = if both { compose(DIALYTIKA_TONOS, c) } else { None };
                Some(together.or_else(|| compose(mark, c)).unwrap_or(c))
            }
            None => Some(c),
        }
    }
}

/// The bytes a terminal sends for a key press: at most eight - an arrow
/// with Ctrl or Alt is six (ESC [ 1 ; 5 C).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalBytes {
    bytes: [u8; 8],
    length: usize,
}

impl TerminalBytes {
    fn new(bytes: &[u8]) -> TerminalBytes {
        let mut b = [0; 8];
        b[..bytes.len()].copy_from_slice(bytes);
        TerminalBytes { bytes: b, length: bytes.len() }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

/// `ESC [ n ~` for F1 to F12 (`terminal_bytes`): the gaps at 16 and 22 are
/// the VT220's.
pub const FUNCTION_KEYS: [&[u8]; 12] = [
    b"\x1b[11~", b"\x1b[12~", b"\x1b[13~", b"\x1b[14~", b"\x1b[15~", b"\x1b[17~",
    b"\x1b[18~", b"\x1b[19~", b"\x1b[20~", b"\x1b[21~", b"\x1b[23~", b"\x1b[24~",
];

/// What a terminal sends when this key is pressed - the stream programs
/// on Unix-like systems have read for fifty years:
///   - characters as UTF-8; Ctrl + a letter as its control code (Ctrl-C
///     is 0x03)
///   - Enter as "\n", Backspace as 0x08, Tab, Escape
///   - arrows and editing keys as VT100/ANSI escape sequences:
///     ESC [ A is Up, ESC [ 3 ~ is Delete
///   - with Ctrl or Alt, the arrows, Home and End as xterm sends them:
///     ESC [ 1 ; m and the key's letter, m 1 + 2 for Alt + 4 for Ctrl
///     (ESC [ 1 ; 5 D is Ctrl+Left) - the line editor's word movement
///   - Alt + a letter or digit as ESC and the character, as xterm's
///     "meta sends escape" (Alt+B is ESC b) - the same, Emacs's way
///
/// Until then the modifiers were dropped there, and Ctrl+Left was Left.
/// Shift is not sent with an arrow: nothing here selects text by it.
///
/// None for releases, and for keys that send nothing alone (modifiers).
pub fn terminal_bytes(event: KeyEvent, control: bool, alt: bool) -> Option<TerminalBytes> {
    if !event.pressed {
        return None;
    }
    let sequence: &[u8] = match event.key {
        Key::Char(c) if control && c.is_ascii_alphabetic() => {
            return Some(TerminalBytes::new(&[c.to_ascii_lowercase() as u8 - b'a' + 1]));
        }
        Key::Char(c) if alt && c.is_ascii_alphanumeric() => {
            return Some(TerminalBytes::new(&[0x1b, c as u8]));
        }
        Key::Up | Key::Down | Key::Right | Key::Left | Key::Home | Key::End if control || alt => {
            let letter = match event.key {
                Key::Up => b'A',
                Key::Down => b'B',
                Key::Right => b'C',
                Key::Left => b'D',
                Key::Home => b'H',
                _ => b'F',
            };
            let modifier = b'1' + if alt { 2 } else { 0 } + if control { 4 } else { 0 };
            return Some(TerminalBytes::new(&[0x1b, b'[', b'1', b';', modifier, letter]));
        }
        // A word deleted (lineedit-words): Ctrl or Alt with Backspace as
        // ESC and Backspace (readline's Alt+Backspace), with Delete as
        // xterm's ESC [ 3 ; m ~. A program that knows neither reads ESC
        // and the key, which it takes as the key.
        Key::Backspace if control || alt => return Some(TerminalBytes::new(&[0x1b, 0x08])),
        Key::Delete if control || alt => {
            let modifier = b'1' + if alt { 2 } else { 0 } + if control { 4 } else { 0 };
            return Some(TerminalBytes::new(&[0x1b, b'[', b'3', b';', modifier, b'~']));
        }
        Key::Char(c) => {
            let mut buffer = [0; 4];
            return Some(TerminalBytes::new(c.encode_utf8(&mut buffer).as_bytes()));
        }
        Key::Enter => b"\n",
        Key::Backspace => b"\x08",
        Key::Tab => b"\t",
        Key::Escape => b"\x1b",
        Key::Up => b"\x1b[A",
        Key::Down => b"\x1b[B",
        Key::Right => b"\x1b[C",
        Key::Left => b"\x1b[D",
        Key::Home => b"\x1b[H",
        Key::End => b"\x1b[F",
        Key::Insert => b"\x1b[2~",
        Key::Delete => b"\x1b[3~",
        Key::PageUp => b"\x1b[5~",
        Key::PageDown => b"\x1b[6~",
        // The function keys, so that a window can have them (an input
        // method's F7 is katakana, as in Windows' IME). All twelve are
        // `ESC [ n ~`, the form every reader here already takes apart and
        // drops when it does not know the number: F5-F12 as xterm sends
        // them, F1-F4 as the VT220 and rxvt do (11-14), not xterm's
        // `ESC O P`, which the line editor would read as Escape then "OP".
        Key::Function(n @ 1..=12) => FUNCTION_KEYS[n as usize - 1],
        _ => return None,
    };
    Some(TerminalBytes::new(sequence))
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_keypads_enter_and_slash_have_codes_of_their_own() {
        // term-12: the terminal sends them in the keypad's application form
        // (ESC O M, ESC O o) by these codes; term-6 had thought they came
        // as the main Enter's and slash's.
        let mut d = Decoder::new();
        assert!(d.feed(0xE0).is_none());
        assert!(d.feed(0x1C).is_some());
        assert_eq!(d.code(), 96, "the keypad's Enter");
        d.feed(0x1C);
        assert_eq!(d.code(), 28, "the main Enter");
        d.feed(0xE0);
        d.feed(0x35);
        assert_eq!(d.code(), 98, "the keypad's slash");
        d.feed(0x35);
        assert_eq!(d.code(), 53, "the main slash");
        // And a virtio keyboard's keypad Enter, through its set-1 bytes.
        let (bytes, n) = evdev::scancode(96, true).unwrap();
        let mut d = Decoder::new();
        for b in &bytes[..n] {
            d.feed(*b);
        }
        assert_eq!(d.code(), 96);
    }

    use super::*;

    fn press(d: &mut Decoder, codes: &[u8]) -> Vec<KeyEvent> {
        codes.iter().filter_map(|&b| d.feed(b)).collect()
    }

    /// Types `codes` (press then release each) and returns the characters.
    fn typed(d: &mut Decoder, codes: &[u8]) -> String {
        let mut text = String::new();
        for &code in codes {
            for event in press(d, &[code, code | 0x80]) {
                if let (Key::Char(c), true) = (event.key, event.pressed) {
                    text.push(c);
                }
            }
        }
        text
    }

    #[test]
    fn letters_digits_and_space() {
        let mut d = Decoder::new();
        // h i space 4 2
        assert_eq!(typed(&mut d, &[0x23, 0x17, 0x39, 0x05, 0x03]), "hi 42");
    }

    #[test]
    fn release_is_bit_7() {
        let mut d = Decoder::new();
        assert_eq!(d.feed(0x1E), Some(KeyEvent { key: Key::Char('a'), pressed: true }));
        assert_eq!(d.feed(0x9E), Some(KeyEvent { key: Key::Char('a'), pressed: false }));
    }

    #[test]
    fn shift_changes_letters_and_symbols() {
        let mut d = Decoder::new();
        d.feed(0x2A); // left shift down
        assert_eq!(typed(&mut d, &[0x23, 0x02, 0x0C]), "H!_");
        d.feed(0xAA); // left shift up
        assert_eq!(typed(&mut d, &[0x23, 0x02, 0x0C]), "h1-");
    }

    #[test]
    fn both_shifts_are_tracked_separately() {
        let mut d = Decoder::new();
        d.feed(0x2A); // left down
        d.feed(0x36); // right down
        d.feed(0xAA); // left up - right still held
        assert_eq!(typed(&mut d, &[0x1E]), "A");
        d.feed(0xB6);
        assert_eq!(typed(&mut d, &[0x1E]), "a");
    }

    #[test]
    fn caps_lock_toggles_letters_only() {
        let mut d = Decoder::new();
        press(&mut d, &[0x3A, 0xBA]);
        assert_eq!(typed(&mut d, &[0x1E, 0x02]), "A1");
        d.feed(0x2A); // shift with caps lock: lower case again
        assert_eq!(typed(&mut d, &[0x1E]), "a");
        d.feed(0xAA);
        press(&mut d, &[0x3A, 0xBA]); // off again
        assert_eq!(typed(&mut d, &[0x1E]), "a");
    }

    #[test]
    fn extended_keys() {
        let mut d = Decoder::new();
        assert_eq!(press(&mut d, &[0xE0, 0x48]), vec![KeyEvent { key: Key::Up, pressed: true }]);
        assert_eq!(press(&mut d, &[0xE0, 0xC8]), vec![KeyEvent { key: Key::Up, pressed: false }]);
        // Without the prefix, 0x48 is keypad 8 - not an arrow.
        assert_ne!(d.feed(0x48).unwrap().key, Key::Up);
        // Right Ctrl counts as Ctrl.
        d.feed(0xE0);
        d.feed(0x1D);
        assert!(d.control_held());
    }

    #[test]
    fn special_keys() {
        let mut d = Decoder::new();
        let keys: Vec<Key> = press(&mut d, &[0x1C, 0x0E, 0x0F, 0x01, 0x3B, 0x58]).iter().map(|e| e.key).collect();
        assert_eq!(
            keys,
            vec![Key::Enter, Key::Backspace, Key::Tab, Key::Escape, Key::Function(1), Key::Function(12)]
        );
    }

    #[test]
    fn key_presses_become_terminal_bytes() {
        let press = |key| KeyEvent { key, pressed: true };
        let bytes = |key, control| terminal_bytes(press(key), control, false).map(|t| t.as_bytes().to_vec());
        assert_eq!(bytes(Key::Char('h'), false), Some(b"h".to_vec()));
        assert_eq!(bytes(Key::Char('c'), true), Some(vec![3]), "Ctrl-C");
        assert_eq!(bytes(Key::Char('C'), true), Some(vec![3]), "Ctrl-Shift-C");
        assert_eq!(bytes(Key::Enter, false), Some(b"\n".to_vec()));
        assert_eq!(bytes(Key::Up, false), Some(b"\x1b[A".to_vec()));
        assert_eq!(bytes(Key::PageDown, false), Some(b"\x1b[6~".to_vec()));
        assert_eq!(bytes(Key::Shift, false), None);
        assert_eq!(bytes(Key::Function(1), false), Some(b"\x1b[11~".to_vec()));
        assert_eq!(bytes(Key::Function(7), false), Some(b"\x1b[18~".to_vec()));
        assert_eq!(bytes(Key::Function(12), false), Some(b"\x1b[24~".to_vec()));
        assert_eq!(bytes(Key::Function(13), false), None);
        assert_eq!(terminal_bytes(KeyEvent { key: Key::Char('h'), pressed: false }, false, false), None);
    }

    #[test]
    fn ctrl_and_alt_with_arrows_and_letters() {
        let press = |key| KeyEvent { key, pressed: true };
        let bytes = |key, control, alt| terminal_bytes(press(key), control, alt).map(|t| t.as_bytes().to_vec());
        // Word movement: Ctrl+Left and Right, Alt+B and F.
        assert_eq!(bytes(Key::Left, true, false), Some(b"\x1b[1;5D".to_vec()));
        assert_eq!(bytes(Key::Right, true, false), Some(b"\x1b[1;5C".to_vec()));
        assert_eq!(bytes(Key::Left, false, true), Some(b"\x1b[1;3D".to_vec()));
        assert_eq!(bytes(Key::Home, true, true), Some(b"\x1b[1;7H".to_vec()));
        assert_eq!(bytes(Key::Char('b'), false, true), Some(b"\x1bb".to_vec()));
        assert_eq!(bytes(Key::Char('F'), false, true), Some(b"\x1bF".to_vec()));
        // Ctrl wins over Alt for a letter: Ctrl+Alt+C is still 0x03.
        assert_eq!(bytes(Key::Char('c'), true, true), Some(vec![3]));
        // Alt with what is not a letter or digit: as without it.
        assert_eq!(bytes(Key::Char('.'), false, true), Some(b".".to_vec()));
        // A word deleted (lineedit-words): Ctrl or Alt with Backspace,
        // with Delete; alone, as before.
        assert_eq!(bytes(Key::Backspace, true, false), Some(b"\x1b\x08".to_vec()));
        assert_eq!(bytes(Key::Backspace, false, true), Some(b"\x1b\x08".to_vec()));
        assert_eq!(bytes(Key::Backspace, false, false), Some(b"\x08".to_vec()));
        assert_eq!(bytes(Key::Delete, true, false), Some(b"\x1b[3;5~".to_vec()));
        assert_eq!(bytes(Key::Delete, false, true), Some(b"\x1b[3;3~".to_vec()));
        assert_eq!(bytes(Key::Delete, false, false), Some(b"\x1b[3~".to_vec()));
        assert_eq!(bytes(Key::Left, false, false), Some(b"\x1b[D".to_vec()));
    }

    #[test]
    fn the_decoder_knows_alt() {
        let mut d = Decoder::new();
        // Left Alt down (0x38), then up (0xB8); right Alt is E0 38.
        d.feed(0x38);
        assert!(d.alt_held());
        d.feed(0xB8);
        assert!(!d.alt_held());
        d.feed(0xE0);
        d.feed(0x38);
        assert!(d.alt_held());
    }

    #[test]
    fn every_layout_s_tables_cover_every_key() {
        for layout in Layout::ALL {
            let (plain, shifted, altgr, altgr_shift) = layout.tables();
            for table in [Some(plain), Some(shifted), altgr, altgr_shift].into_iter().flatten() {
                assert_eq!(table.chars().count(), TABLE, "{}", layout.name());
            }
            // A fourth level only above a third (k234-scripts-1).
            assert!(altgr_shift.is_none() || altgr.is_some(), "{}", layout.name());
        }
        // US and Dvorak as they were: the ISO key and the right Alt's
        // layer none, the right Alt an Alt.
        assert!(!Layout::Us.has_altgr() && !Layout::Dvorak.has_altgr());
        let mut d = Decoder::new();
        press(&mut d, &[0xE0, 0x38]);
        assert!(d.alt_held());
    }

    /// Types `codes` on `layout`, each a press and a release; `0xE0` and
    /// a code that follows it are fed as one extended key.
    fn typed_on(layout: Layout, codes: &[u8]) -> String {
        let mut d = Decoder::new();
        d.set_layout(layout);
        typed(&mut d, codes)
    }

    #[test]
    fn german_is_qwertz_with_umlauts_altgr_and_dead_keys() {
        // z and y swapped; ü ö ä ß on their keys.
        assert_eq!(typed_on(Layout::De, &[0x15, 0x2C, 0x1A, 0x27, 0x28, 0x0C]), "zyüöäß");
        let mut d = Decoder::new();
        d.set_layout(Layout::De);
        // Shift: the digits' row as German keyboards have it.
        d.feed(0x2A);
        assert_eq!(typed(&mut d, &[0x02, 0x03, 0x04, 0x08, 0x1A]), "!\"§/Ü");
        d.feed(0xAA);
        // AltGr (the right Alt): @ on Q, € on E, braces on 7 and 0. Not
        // Alt: no ESC before them.
        press(&mut d, &[0xE0, 0x38]);
        assert!(!d.alt_held());
        assert_eq!(typed(&mut d, &[0x10, 0x12, 0x08, 0x0B, 0x56]), "@€{}|");
        press(&mut d, &[0xE0, 0xB8]);
        assert_eq!(typed(&mut d, &[0x10]), "q");
        // Dead keys: ^ then e is ê; ´ then e is é; ´ then space is ´;
        // ^ then x is x, the mark dropped.
        assert_eq!(typed(&mut d, &[0x29, 0x12, 0x0D, 0x12, 0x0D, 0x39, 0x29, 0x2D]), "êé´x");
    }

    #[test]
    fn the_uk_layout_has_its_pound_hash_and_backslash() {
        let mut d = Decoder::new();
        d.set_layout(Layout::Uk);
        // Beside Enter, beside the left Shift (the ISO key), and the
        // letters as the US's.
        assert_eq!(typed(&mut d, &[0x2B, 0x56, 0x10, 0x28]), "#\\q'");
        d.feed(0x2A);
        assert_eq!(typed(&mut d, &[0x03, 0x04, 0x28, 0x2B, 0x56, 0x29]), "\"£@~|¬");
        d.feed(0xAA);
        press(&mut d, &[0xE0, 0x38]);
        assert!(!d.alt_held(), "the right Alt is AltGr");
        assert_eq!(typed(&mut d, &[0x05]), "€");
        press(&mut d, &[0xE0, 0xB8]);
    }

    #[test]
    fn spanish_has_its_letters_and_dead_accents() {
        assert_eq!(typed_on(Layout::Es, &[0x27, 0x2B, 0x29, 0x0D, 0x35]), "ñçº¡-");
        let mut d = Decoder::new();
        d.set_layout(Layout::Es);
        // Dead ´ then a, ` then e; Shift: ¨ then u, ^ then o.
        assert_eq!(typed(&mut d, &[0x28, 0x1E, 0x1A, 0x12]), "áè");
        d.feed(0x2A);
        assert_eq!(typed(&mut d, &[0x0D, 0x0C, 0x27, 0x04]), "¿?Ñ·");
        d.feed(0x28);
        d.feed(0xA8);
        d.feed(0xAA);
        assert_eq!(typed(&mut d, &[0x16]), "ü");
        // Caps Lock: ñ and ç are letters, upper case too.
        press(&mut d, &[0x3A, 0xBA]);
        assert_eq!(typed(&mut d, &[0x27, 0x2B]), "ÑÇ");
        press(&mut d, &[0x3A, 0xBA]);
        // AltGr: @ on 2, ~ on 4, € on E, [ ] { }; the dead ~ is on ñ's
        // key, as xkb's `es` has it (layouts-2: it was on ¡'s, which
        // makes nothing with AltGr), then n: ñ.
        press(&mut d, &[0xE0, 0x38]);
        assert_eq!(typed(&mut d, &[0x03, 0x05, 0x12, 0x1A, 0x1B, 0x28, 0x2B, 0x0D]), "@~€[]{}");
        typed(&mut d, &[0x27]);
        press(&mut d, &[0xE0, 0xB8]);
        assert_eq!(typed(&mut d, &[0x31]), "ñ");
    }

    #[test]
    fn italian_has_its_accented_letters_and_altgr_signs() {
        assert_eq!(typed_on(Layout::It, &[0x1A, 0x27, 0x28, 0x2B, 0x0D]), "èòàùì");
        let mut d = Decoder::new();
        d.set_layout(Layout::It);
        d.feed(0x2A);
        assert_eq!(typed(&mut d, &[0x1A, 0x27, 0x28, 0x2B, 0x04, 0x0C]), "éç°§£?");
        d.feed(0xAA);
        press(&mut d, &[0xE0, 0x38]);
        assert_eq!(typed(&mut d, &[0x27, 0x28, 0x1A, 0x1B, 0x08, 0x0B, 0x12]), "@#[]{}€");
        press(&mut d, &[0xE0, 0xB8]);
        // No dead keys: every key makes its character at once.
        assert_eq!(typed(&mut d, &[0x0C, 0x12]), "'e");
    }

    #[test]
    fn every_layout_has_a_name_it_is_found_by_and_whole_tables() {
        for layout in Layout::ALL {
            assert_eq!(Layout::from_name(layout.name().as_bytes()), Some(layout));
            let (plain, shifted, altgr, _) = layout.tables();
            assert_eq!(plain.chars().count(), TABLE, "{}", layout.name());
            assert_eq!(shifted.chars().count(), TABLE, "{}", layout.name());
            if let Some(altgr) = altgr {
                assert_eq!(altgr.chars().count(), TABLE, "{}", layout.name());
            }
            // The letters' keys: a letter on each, in either case.
            for code in [0x1E, 0x2E] {
                assert!(plain.chars().nth(code).unwrap().is_alphabetic(), "{}", layout.name());
            }
        }
    }

    /// layouts-2: types `codes` on `layout` with Shift held.
    fn shifted_on(layout: Layout, codes: &[u8]) -> String {
        let mut d = Decoder::new();
        d.set_layout(layout);
        d.feed(0x2A);
        typed(&mut d, codes)
    }

    /// layouts-2: types `codes` on `layout` with AltGr (the right Alt) held.
    fn altgr_on(layout: Layout, codes: &[u8]) -> String {
        let mut d = Decoder::new();
        d.set_layout(layout);
        press(&mut d, &[0xE0, 0x38]);
        assert!(!d.alt_held(), "{}: the right Alt is AltGr", layout.name());
        typed(&mut d, codes)
    }

    #[test]
    fn colemak_moves_the_letters_and_its_caps_lock_is_backspace() {
        // The top row's letters (US q w e r t y u i o p) and the home
        // row's (a s d f g h j k l ;), as xkb's us(colemak).
        assert_eq!(typed_on(Layout::Colemak, &[0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19]), "qwfpgjluy;");
        assert_eq!(typed_on(Layout::Colemak, &[0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27]), "arstdhneio");
        assert_eq!(typed_on(Layout::Colemak, &[0x31, 0x56, 0x02, 0x0C]), "k-1-");
        assert_eq!(shifted_on(Layout::Colemak, &[0x12, 0x19, 0x56, 0x03]), "F:_@");
        // AltGr: accented letters; the dead ´ (on T), then e without it.
        assert_eq!(altgr_on(Layout::Colemak, &[0x1E, 0x25, 0x24, 0x10, 0x06]), "áéñä€");
        let mut d = Decoder::new();
        d.set_layout(Layout::Colemak);
        press(&mut d, &[0xE0, 0x38]);
        typed(&mut d, &[0x21]);
        press(&mut d, &[0xE0, 0xB8]);
        assert_eq!(typed(&mut d, &[0x25]), "é");
        // Caps Lock: a Backspace, not a lock - letters stay lower case.
        let mut d = Decoder::new();
        d.set_layout(Layout::Colemak);
        assert_eq!(press(&mut d, &[0x3A, 0xBA]).iter().map(|e| e.key).collect::<Vec<_>>(), [Key::Backspace, Key::Backspace]);
        assert_eq!(typed(&mut d, &[0x1E]), "a");
        assert_eq!(terminal_bytes(KeyEvent { key: Key::Backspace, pressed: true }, false, false).unwrap().as_bytes(), b"\x08");
        // Elsewhere Caps Lock is still a lock.
        let mut d = Decoder::new();
        assert_eq!(press(&mut d, &[0x3A]).first().map(|e| e.key), Some(Key::CapsLock));
    }

    #[test]
    fn swedish_and_finnish_share_their_keys_but_not_their_altgr() {
        assert_eq!(typed_on(Layout::Se, &[0x1A, 0x27, 0x28, 0x29, 0x0C, 0x2B, 0x56, 0x35]), "åöä§+'<-");
        assert_eq!(shifted_on(Layout::Se, &[0x1A, 0x29, 0x03, 0x04, 0x05, 0x09, 0x2B, 0x56]), "Å½\"#¤(*>");
        assert_eq!(altgr_on(Layout::Se, &[0x03, 0x04, 0x05, 0x06, 0x08, 0x0B, 0x0C, 0x56, 0x12, 0x32]), "@£$€{}\\|€µ");
        // Dead keys: ´ then e, Shift: ` then a; ¨ then o; Shift: ^ then u;
        // AltGr: ~ then n.
        let mut d = Decoder::new();
        d.set_layout(Layout::Se);
        assert_eq!(typed(&mut d, &[0x0D, 0x12, 0x1B, 0x18]), "éö");
        d.feed(0x2A);
        typed(&mut d, &[0x0D]);
        d.feed(0xAA);
        assert_eq!(typed(&mut d, &[0x1E]), "à");
        press(&mut d, &[0xE0, 0x38]);
        typed(&mut d, &[0x1B]);
        press(&mut d, &[0xE0, 0xB8]);
        assert_eq!(typed(&mut d, &[0x31]), "ñ");
        // Caps Lock: å ö ä are letters.
        press(&mut d, &[0x3A, 0xBA]);
        assert_eq!(typed(&mut d, &[0x1A, 0x27, 0x28]), "ÅÖÄ");
        // Finnish: the same characters on every key without and with
        // Shift; on AltGr, € on E but ‰ on 5, and q on Q (Sweden's ω).
        assert_eq!(Layout::Fi.tables().0, Layout::Se.tables().0);
        assert_eq!(Layout::Fi.tables().1, Layout::Se.tables().1);
        assert_eq!(typed_on(Layout::Fi, &[0x1A, 0x27, 0x28]), "åöä");
        assert_eq!(altgr_on(Layout::Fi, &[0x03, 0x05, 0x06, 0x12, 0x10, 0x1E, 0x2C, 0x56]), "@$‰€qəʒ|");
        assert_eq!(altgr_on(Layout::Se, &[0x10]), "ω");
    }

    #[test]
    fn portuguese_has_its_cedilla_ordinals_and_dead_tilde() {
        assert_eq!(typed_on(Layout::Pt, &[0x27, 0x28, 0x0D, 0x0C, 0x1A, 0x29]), "çº«'+\\");
        assert_eq!(shifted_on(Layout::Pt, &[0x27, 0x28, 0x0D, 0x0C, 0x1A, 0x29, 0x04]), "Çª»?*|#");
        assert_eq!(altgr_on(Layout::Pt, &[0x03, 0x04, 0x05, 0x08, 0x0B, 0x0C, 0x12]), "@£§{}\\€");
        // Dead ~ (beside Enter) then a, ´ (beside P) then e; with Shift,
        // ^ then o and ` then a.
        let mut d = Decoder::new();
        d.set_layout(Layout::Pt);
        assert_eq!(typed(&mut d, &[0x2B, 0x1E, 0x1B, 0x12, 0x2B, 0x31]), "ãéñ");
        d.feed(0x2A);
        typed(&mut d, &[0x2B]);
        d.feed(0xAA);
        assert_eq!(typed(&mut d, &[0x18]), "ô");
        d.feed(0x2A);
        typed(&mut d, &[0x1B]);
        d.feed(0xAA);
        assert_eq!(typed(&mut d, &[0x1E]), "à");
    }

    #[test]
    fn swiss_german_is_qwertz_with_its_accents_on_shift() {
        assert_eq!(typed_on(Layout::Ch, &[0x15, 0x2C, 0x1A, 0x27, 0x28, 0x29, 0x2B, 0x0C]), "zyüöä§$'");
        // Shift: + " * ç on 1-4, and è é à on ü ö ä's keys.
        assert_eq!(shifted_on(Layout::Ch, &[0x02, 0x03, 0x04, 0x05, 0x1A, 0x27, 0x28, 0x1B, 0x2B, 0x29]), "+\"*çèéà!£°");
        assert_eq!(altgr_on(Layout::Ch, &[0x02, 0x03, 0x04, 0x09, 0x1A, 0x1B, 0x28, 0x2B, 0x12, 0x56]), "|@#¢[]{}€\\");
        // Dead ^ (right of ') then e, ¨ (right of ü) then u; AltGr: ´ then
        // a, ~ then n.
        let mut d = Decoder::new();
        d.set_layout(Layout::Ch);
        assert_eq!(typed(&mut d, &[0x0D, 0x12, 0x1B, 0x16]), "êü");
        press(&mut d, &[0xE0, 0x38]);
        typed(&mut d, &[0x0C]);
        press(&mut d, &[0xE0, 0xB8]);
        assert_eq!(typed(&mut d, &[0x1E]), "á");
        press(&mut d, &[0xE0, 0x38]);
        typed(&mut d, &[0x0D]);
        press(&mut d, &[0xE0, 0xB8]);
        assert_eq!(typed(&mut d, &[0x31]), "ñ");
    }

    #[test]
    fn russian_types_cyrillic_and_ctrl_keeps_the_latin_keys() {
        // ЙЦУКЕН: the top row, the home row, the bottom row.
        assert_eq!(typed_on(Layout::Ru, &[0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B]), "йцукенгшщзхъ");
        assert_eq!(typed_on(Layout::Ru, &[0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29]), "фывапролджэё");
        assert_eq!(typed_on(Layout::Ru, &[0x2C, 0x2D, 0x2E, 0x2F, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x2B, 0x56]), "ячсмитьбю.\\/");
        assert_eq!(shifted_on(Layout::Ru, &[0x10, 0x29, 0x03, 0x04, 0x05, 0x07, 0x08, 0x35, 0x2B, 0x56]), "ЙЁ\"№;:?,/|");
        // Caps Lock: Cyrillic letters upper case, the digits not.
        let mut d = Decoder::new();
        d.set_layout(Layout::Ru);
        press(&mut d, &[0x3A, 0xBA]);
        assert_eq!(typed(&mut d, &[0x10, 0x29, 0x02, 0x35]), "ЙЁ1.");
        press(&mut d, &[0x3A, 0xBA]);
        // As UTF-8, what the terminal gets: two bytes each.
        let mut keyboard = keyboard::Keyboard::new();
        keyboard.set_layout(Layout::Ru);
        let bytes = keyboard.key(30, true, 0).and_then(|press| press.bytes).unwrap();
        assert_eq!(bytes.as_bytes(), "ф".as_bytes());
        // No AltGr: the right Alt is Alt, as in xkb's `ru`.
        assert!(!Layout::Ru.has_altgr());
        press(&mut d, &[0xE0, 0x38]);
        assert!(d.alt_held());
        // Alt + the A key: ESC a, not ESC and nothing.
        let events = press(&mut d, &[0x1E]);
        assert_eq!(terminal_bytes(events[0], d.control_held(), d.alt_held()).unwrap().as_bytes(), b"\x1ba");
        press(&mut d, &[0x9E, 0xE0, 0xB8]);
        // Ctrl + the C key (С): Ctrl-C, 0x03; released, с again.
        d.feed(0x1D);
        let events = press(&mut d, &[0x2E]);
        assert_eq!(events[0].key, Key::Char('c'));
        assert_eq!(terminal_bytes(events[0], d.control_held(), d.alt_held()).unwrap().as_bytes(), [3]);
        press(&mut d, &[0xAE, 0x9D]);
        assert_eq!(typed(&mut d, &[0x2E]), "с");
        // A Latin layout keeps its own character under Ctrl (Dvorak's C
        // is on the US I key - `keyboard`'s test).
        let mut d = Decoder::new();
        d.set_layout(Layout::De);
        d.feed(0x1D);
        assert_eq!(press(&mut d, &[0x15])[0].key, Key::Char('z'));
    }

    #[test]
    fn alt_shift_alone_switches_to_us_and_back() {
        let mut d = Decoder::new();
        d.set_layout(Layout::Ru);
        assert_eq!(typed(&mut d, &[0x20]), "в");
        // Left Alt, left Shift, both let go: US, said once.
        press(&mut d, &[0x38, 0x2A, 0xB8, 0xAA]);
        assert_eq!((d.layout(), d.active()), (Layout::Ru, Layout::Us));
        assert_eq!(d.take_switch(), Some((Layout::Ru, Layout::Us)));
        assert_eq!(d.take_switch(), None);
        assert_eq!(typed(&mut d, &[0x20, 0x17, 0x1F]), "dis");
        // Ctrl after the switch: the US key, as before.
        d.feed(0x1D);
        let events = press(&mut d, &[0x2E]);
        assert_eq!(terminal_bytes(events[0], d.control_held(), d.alt_held()).unwrap().as_bytes(), [3]);
        press(&mut d, &[0xAE, 0x9D]);
        // Shift first this time, and the right Alt (an Alt on both): back.
        press(&mut d, &[0x36, 0xE0, 0x38, 0xB6, 0xE0, 0xB8]);
        assert_eq!(d.active(), Layout::Ru);
        assert_eq!(d.take_switch(), Some((Layout::Us, Layout::Ru)));
        assert!(!d.alt_held(), "the right Alt let go");
        assert_eq!(typed(&mut d, &[0x20]), "в");
        // Ctrl and Alt on Russian again: the US keys.
        press(&mut d, &[0x38]);
        let events = press(&mut d, &[0x1E]);
        assert_eq!(terminal_bytes(events[0], d.control_held(), d.alt_held()).unwrap().as_bytes(), b"\x1ba");
        press(&mut d, &[0x9E, 0xB8]);
        assert_eq!(d.take_switch(), None, "Alt alone is no switch");
        // Choosing a layout makes it the one in use.
        press(&mut d, &[0x38, 0x2A, 0xB8, 0xAA]);
        assert_eq!(d.active(), Layout::Us);
        d.set_layout(Layout::Ru);
        assert_eq!(d.active(), Layout::Ru);
    }

    #[test]
    fn alt_shift_with_another_key_is_a_chord_not_a_switch() {
        let mut d = Decoder::new();
        d.set_layout(Layout::Ru);
        // Alt+Shift+Tab, Alt+Shift+F4, Ctrl+Alt+Shift: no switch.
        press(&mut d, &[0x38, 0x2A, 0x0F, 0x8F, 0xAA, 0xB8]);
        press(&mut d, &[0x2A, 0x38, 0x3E, 0xBE, 0xB8, 0xAA]);
        press(&mut d, &[0x1D, 0x38, 0x2A, 0xAA, 0xB8, 0x9D]);
        assert_eq!((d.active(), d.take_switch()), (Layout::Ru, None));
        // A key between the two is a chord too: Shift, a, Alt.
        press(&mut d, &[0x2A, 0x1E, 0x9E, 0x38, 0xB8, 0xAA]);
        // ... but Alt then Shift again alone, after the chord, switches.
        assert_eq!(d.active(), Layout::Ru);
        press(&mut d, &[0x38, 0x2A, 0xAA, 0xB8]);
        assert_eq!(d.active(), Layout::Us);
        // A PS/2 keyboard's own repeats of a held Alt keep it a switch.
        press(&mut d, &[0x38, 0x2A, 0x38, 0x38, 0xAA, 0xB8]);
        assert_eq!(d.active(), Layout::Ru);
        // US has no second layout: nothing to switch to.
        let mut d = Decoder::new();
        press(&mut d, &[0x38, 0x2A, 0xAA, 0xB8]);
        assert_eq!((d.active(), d.take_switch()), (Layout::Us, None));
        // AltGr with Shift is a level of characters, not a switch.
        let mut d = Decoder::new();
        d.set_layout(Layout::Ch);
        press(&mut d, &[0xE0, 0x38, 0x2A, 0xAA, 0xE0, 0xB8]);
        assert_eq!(d.active(), Layout::Ch);
        // A Latin layout switches the same way; on US the right Alt is
        // Alt, and let go after the switch back to Swiss German it leaves
        // neither Alt nor AltGr held.
        press(&mut d, &[0x38, 0x2A, 0xAA, 0xB8]);
        assert_eq!(d.active(), Layout::Us);
        press(&mut d, &[0xE0, 0x38, 0x2A, 0xAA]);
        assert_eq!(d.active(), Layout::Ch);
        press(&mut d, &[0xE0, 0xB8]);
        assert!(!d.alt_held());
        assert_eq!(typed(&mut d, &[0x10, 0x15]), "qz");
    }

    #[test]
    fn every_layout_is_listed_once_with_a_name_of_its_own() {
        assert_eq!(Layout::ALL.len(), 17);
        for (n, layout) in Layout::ALL.iter().enumerate() {
            assert_eq!(Layout::from_name(layout.name().as_bytes()), Some(*layout));
            assert!(layout.name().len() <= 16, "abi::display::LAYOUT_NAME_MAX");
            for other in &Layout::ALL[n + 1..] {
                assert_ne!(layout, other);
                assert_ne!(layout.name(), other.name());
            }
        }
        // The places the settings window and `search` send (their
        // values for abi::display::LAYOUT): layouts-2's after layouts-1's,
        // k234-scripts-1's after layouts-2's.
        // k234-ime-2's after those.
        let places = ["us", "dvorak", "de", "fr", "uk", "es", "it", "colemak", "se", "fi", "pt", "ch", "ru", "gr", "ua", "bg", "rs"];
        for (n, name) in places.iter().enumerate() {
            assert_eq!(Layout::ALL[n].name(), *name);
        }
        // xkb's spellings that are not names here.
        for name in [&b"gb"[..], b"us(colemak)", b"ch(de)", b"sv", b"RU", b"el", b"gr(basic)", b"ua(unicode)", b"bg(bds)", b"sr", b"rs(latin)"] {
            assert_eq!(Layout::from_name(name), None);
        }
    }

    #[test]
    fn french_is_azerty_with_its_digits_on_shift() {
        assert_eq!(typed_on(Layout::Fr, &[0x10, 0x11, 0x1E, 0x2C, 0x27, 0x32]), "azqwm,");
        // The digits' row: é è ç à on their keys (ù beside M), the
        // digits with Shift.
        assert_eq!(typed_on(Layout::Fr, &[0x03, 0x08, 0x0A, 0x0B, 0x28]), "éèçàù");
        let mut d = Decoder::new();
        d.set_layout(Layout::Fr);
        d.feed(0x2A);
        assert_eq!(typed(&mut d, &[0x02, 0x03, 0x0B]), "120");
        d.feed(0xAA);
        // Caps Lock: letters upper case, é stays é (its Shift is 2).
        press(&mut d, &[0x3A, 0xBA]);
        assert_eq!(typed(&mut d, &[0x10, 0x03]), "Aé");
        press(&mut d, &[0x3A, 0xBA]);
        // Dead ^ (the key right of P) and ¨ (with Shift): ê, ï.
        assert_eq!(typed(&mut d, &[0x1A, 0x12]), "ê");
        d.feed(0x2A);
        d.feed(0x1A);
        d.feed(0x9A);
        d.feed(0xAA);
        assert_eq!(typed(&mut d, &[0x17]), "ï");
        // AltGr: @ on 0, € on E.
        press(&mut d, &[0xE0, 0x38]);
        assert_eq!(typed(&mut d, &[0x0B, 0x12]), "@€");
    }

    #[test]
    fn marks_compose_with_the_letters_they_go_on() {
        assert_eq!(compose('\u{0301}', 'e'), Some('é'));
        assert_eq!(compose('\u{0300}', 'A'), Some('À'));
        assert_eq!(compose('\u{0303}', 'n'), Some('ñ'));
        assert_eq!(compose('\u{0308}', ' '), Some('¨'));
        assert_eq!(compose('\u{0302}', 'x'), None);
        assert_eq!(compose('x', 'e'), None);
    }

    // k234-scripts-1: a key with its levels, for `keys_typed`: the set-1
    // code, and SHIFT and ALTGR held around it.
    const SHIFT: u16 = 0x100;
    const ALTGR: u16 = 0x200;

    /// Types `keys` on `d`: each pressed and let go, Shift (the left) and
    /// AltGr (the right Alt) held around those that ask for them.
    fn keys_typed(d: &mut Decoder, keys: &[u16]) -> String {
        let mut text = String::new();
        for &key in keys {
            let mut codes = Vec::new();
            if key & ALTGR != 0 {
                codes.extend([0xE0, 0x38]);
            }
            if key & SHIFT != 0 {
                codes.push(0x2A);
            }
            codes.extend([key as u8, key as u8 | 0x80]);
            if key & SHIFT != 0 {
                codes.push(0xAA);
            }
            if key & ALTGR != 0 {
                codes.extend([0xE0, 0xB8]);
            }
            for event in press(d, &codes) {
                if let (Key::Char(c), true) = (event.key, event.pressed) {
                    text.push(c);
                }
            }
        }
        text
    }

    fn keys_on(layout: Layout, keys: &[u16]) -> String {
        let mut d = Decoder::new();
        d.set_layout(layout);
        keys_typed(&mut d, keys)
    }

    /// The UTF-8 a terminal gets for `keys` through `keyboard::Keyboard`
    /// (Linux's key codes: the set-1 codes of these keys; 42 the left
    /// Shift, 100 the right Alt) - the whole way a typed line goes.
    fn bytes_on(layout: Layout, keys: &[u16]) -> Vec<u8> {
        let mut keyboard = keyboard::Keyboard::new();
        keyboard.set_layout(layout);
        let mut bytes = Vec::new();
        let mut key = |code: u16, down: bool| {
            if let Some(b) = keyboard.key(code, down, 0).and_then(|press| press.bytes) {
                bytes.extend_from_slice(b.as_bytes());
            }
        };
        for &k in keys {
            let code = k & 0xFF;
            if k & ALTGR != 0 {
                key(100, true);
            }
            if k & SHIFT != 0 {
                key(42, true);
            }
            key(code, true);
            key(code, false);
            if k & SHIFT != 0 {
                key(42, false);
            }
            if k & ALTGR != 0 {
                key(100, false);
            }
        }
        bytes
    }

    #[test]
    fn greek_types_its_letters_and_tonos_and_dialytika() {
        // `gr(simple)`'s rows: ; ς on Q W, the letters on their Latin
        // look-alikes' keys, « on the ISO key.
        assert_eq!(typed_on(Layout::Gr, &[0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19]), ";ςερτυθιοπ");
        assert_eq!(typed_on(Layout::Gr, &[0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26]), "ασδφγηξκλ");
        assert_eq!(typed_on(Layout::Gr, &[0x2C, 0x2D, 0x2E, 0x2F, 0x30, 0x31, 0x32, 0x56, 0x1A, 0x28]), "ζχψωβνμ«['");
        assert_eq!(shifted_on(Layout::Gr, &[0x10, 0x11, 0x1E, 0x32, 0x2F, 0x56, 0x03]), ":ΣΑΜΩ»@");
        // Caps Lock: ς's capital is Σ, so it is a letter too; digits not.
        let mut d = Decoder::new();
        d.set_layout(Layout::Gr);
        press(&mut d, &[0x3A, 0xBA]);
        assert_eq!(typed(&mut d, &[0x11, 0x1E, 0x02, 0x10]), "ΣΑ1;");
        press(&mut d, &[0x3A, 0xBA]);
        // The tonos (the key right of Λ) and the dialytika (its Shift).
        const TONOS: u16 = 0x27;
        const DIALYTIKA: u16 = SHIFT | 0x27;
        let d = &mut Decoder::new();
        d.set_layout(Layout::Gr);
        assert_eq!(keys_typed(d, &[TONOS, 0x1E, TONOS, 0x12, TONOS, 0x23, TONOS, 0x17, TONOS, 0x18, TONOS, 0x15, TONOS, 0x2F]), "άέήίόύώ");
        assert_eq!(keys_typed(d, &[TONOS, SHIFT | 0x1E, TONOS, SHIFT | 0x2F, DIALYTIKA, 0x17, DIALYTIKA, SHIFT | 0x15]), "ΆΏϊΫ");
        // Both, in either order: ΐ ΰ, and ΅ alone (X11's Compose).
        assert_eq!(keys_typed(d, &[TONOS, DIALYTIKA, 0x17, DIALYTIKA, TONOS, 0x15, TONOS, DIALYTIKA, 0x39]), "ΐΰ΅");
        // Both, then a vowel with no letter for both: the newer mark.
        assert_eq!(keys_typed(d, &[DIALYTIKA, TONOS, 0x1E]), "ά");
        // Alone with a space: the mark; on a consonant: dropped.
        assert_eq!(keys_typed(d, &[TONOS, 0x39, TONOS, 0x25, DIALYTIKA, 0x1E]), "´κα");
        // AltGr: xkb's third level (£ € € ® § © «), its dead tilde
        // dropped on α as `compose` has no ᾶ; AltGr+Shift its fourth
        // (¹ ‰ ϱ Φ …), its dead macron nothing at all.
        assert_eq!(altgr_on(Layout::Gr, &[0x04, 0x06, 0x12, 0x13, 0x1F, 0x2E, 0x33, 0x29]), "£€€®§©«―");
        assert_eq!(keys_on(Layout::Gr, &[ALTGR | 0x1A, 0x1E]), "α");
        assert_eq!(keys_on(Layout::Gr, &[ALTGR | SHIFT | 0x02, ALTGR | SHIFT | 0x06, ALTGR | SHIFT | 0x13, ALTGR | SHIFT | 0x21, ALTGR | SHIFT | 0x33]), "¹‰ϱΦ…");
        assert_eq!(keys_on(Layout::Gr, &[ALTGR | SHIFT | 0x1A, 0x1E]), "α");
        assert!(Layout::Gr.has_altgr());
        // Ctrl + the C key (ψ): Ctrl-C; Alt + the A key (α): ESC a.
        let mut d = Decoder::new();
        d.set_layout(Layout::Gr);
        d.feed(0x1D);
        let events = press(&mut d, &[0x2E]);
        assert_eq!(terminal_bytes(events[0], d.control_held(), d.alt_held()).unwrap().as_bytes(), [3]);
        press(&mut d, &[0xAE, 0x9D, 0x38]);
        let events = press(&mut d, &[0x1E]);
        assert_eq!(terminal_bytes(events[0], d.control_held(), d.alt_held()).unwrap().as_bytes(), b"\x1ba");
        press(&mut d, &[0x9E, 0xB8]);
        // Alt+Shift alone: US, and back.
        press(&mut d, &[0x38, 0x2A, 0xB8, 0xAA]);
        assert_eq!(d.take_switch(), Some((Layout::Gr, Layout::Us)));
        assert_eq!(typed(&mut d, &[0x2E]), "c");
    }

    #[test]
    fn a_greek_sentence_typed_comes_out_whole() {
        // "Καλημέρα κόσμε!" on a Greek keyboard, key by key as printed
        // on one: K is Κ, the tonos before έ and ό, ! on Shift+1.
        let keys = [
            SHIFT | 0x25, 0x1E, 0x26, 0x23, 0x32, 0x27, 0x12, 0x13, 0x1E, 0x39,
            0x25, 0x27, 0x18, 0x1F, 0x32, 0x12, SHIFT | 0x02,
        ];
        assert_eq!(keys_on(Layout::Gr, &keys), "Καλημέρα κόσμε!");
        assert_eq!(bytes_on(Layout::Gr, &keys), "Καλημέρα κόσμε!".as_bytes());
    }

    #[test]
    fn ukrainian_types_its_letters_and_xkb_s_third_and_fourth_levels() {
        // ua(unicode): Russian's rows with ї і є in place of ъ ы э, ґ on
        // the backslash key, the apostrophe left of 1.
        assert_eq!(typed_on(Layout::Ua, &[0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B]), "йцукенгшщзхї");
        assert_eq!(typed_on(Layout::Ua, &[0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29]), "фівапролджє'");
        assert_eq!(typed_on(Layout::Ua, &[0x2B, 0x2C, 0x2D, 0x2E, 0x2F, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x56]), "ґячсмитьбю./");
        assert_eq!(shifted_on(Layout::Ua, &[0x1B, 0x1F, 0x28, 0x2B, 0x29, 0x04, 0x05, 0x08, 0x35]), "ЇІЄҐʼ№;?,");
        // Caps Lock: ї і є ґ upper case, the apostrophe not.
        let mut d = Decoder::new();
        d.set_layout(Layout::Ua);
        press(&mut d, &[0x3A, 0xBA]);
        assert_eq!(typed(&mut d, &[0x1B, 0x1F, 0x28, 0x2B, 0x29]), "ЇІЄҐ'");
        // AltGr: ј ё ы § — ≠ « \; with Shift: Ј Ё Ы ₴ – ± „ |.
        let keys = [0x10, 0x14, 0x1F, 0x04, 0x0C, 0x0D, 0x33, 0x2B];
        assert_eq!(altgr_on(Layout::Ua, &keys), "јёы§—≠«\\");
        let fourth: Vec<u16> = keys.iter().map(|&k| ALTGR | SHIFT | u16::from(k)).collect();
        assert_eq!(keys_on(Layout::Ua, &fourth), "ЈЁЫ₴–±„|");
        // Caps Lock on the third and fourth levels: ј and Ј swap (a
        // letter and its capital); § and ₴ do not.
        let mut d = Decoder::new();
        d.set_layout(Layout::Ua);
        press(&mut d, &[0x3A, 0xBA]);
        assert_eq!(keys_typed(&mut d, &[ALTGR | 0x10, ALTGR | SHIFT | 0x10, ALTGR | 0x04, ALTGR | SHIFT | 0x04]), "Јј§₴");
        // AltGr+`: xkb's combining acute, not kept (it would read as a
        // dead key); AltGr+Shift+` is ~.
        assert_eq!(keys_on(Layout::Ua, &[ALTGR | 0x29, 0x21, ALTGR | SHIFT | 0x29]), "а~");
        // Ctrl + the C key (с): Ctrl-C.
        let mut d = Decoder::new();
        d.set_layout(Layout::Ua);
        d.feed(0x1D);
        let events = press(&mut d, &[0x2E]);
        assert_eq!(terminal_bytes(events[0], d.control_held(), d.alt_held()).unwrap().as_bytes(), [3]);
    }

    #[test]
    fn a_ukrainian_sentence_typed_comes_out_whole() {
        // "Привіт, м'ята ґанок їжака є" on a Ukrainian keyboard.
        let keys = [
            SHIFT | 0x22, 0x23, 0x30, 0x20, 0x1F, 0x31, SHIFT | 0x35, 0x39,
            0x2F, 0x29, 0x2C, 0x31, 0x21, 0x39,
            0x2B, 0x21, 0x15, 0x24, 0x13, 0x39,
            0x1B, 0x27, 0x21, 0x13, 0x21, 0x39, 0x28,
        ];
        assert_eq!(keys_on(Layout::Ua, &keys), "Привіт, м'ята ґанок їжака є");
        assert_eq!(bytes_on(Layout::Ua, &keys), "Привіт, м'ята ґанок їжака є".as_bytes());
    }

    /// k234-ime-2: Bulgarian, xkb's `bg(bds)` (BDS 5237:2006).
    #[test]
    fn bulgarian_types_its_letters_and_has_no_altgr() {
        assert_eq!(typed_on(Layout::Bg, &[0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B]), ",уеишщксдзц;");
        assert_eq!(typed_on(Layout::Bg, &[0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29]), "ьяаожгтнвмч(");
        assert_eq!(typed_on(Layout::Bg, &[0x2B, 0x2C, 0x2D, 0x2E, 0x2F, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x56]), "„юйъэфхпрлбѝ");
        // Shift: the Q key's ы, the A key's ѝ (BDS puts both there), the
        // digits' ! ? + " % = : / – №, and ). § on ].
        assert_eq!(shifted_on(Layout::Bg, &[0x10, 0x1E, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x29, 0x1B]), "ыѝ!?+\"%=:/–№)§");
        // No AltGr: xkb's `bg` leaves the right Alt as Alt.
        assert!(!Layout::Bg.has_altgr());
        // "Здравей, свят" key by key; Ctrl + the I key (с) is Ctrl-I.
        let keys = [SHIFT | 0x19, 0x18, 0x33, 0x20, 0x26, 0x12, 0x2D, 0x10, 0x39, 0x17, 0x26, 0x1F, 0x24];
        assert_eq!(keys_on(Layout::Bg, &keys), "Здравей, свят");
        assert_eq!(bytes_on(Layout::Bg, &keys), "Здравей, свят".as_bytes());
        let mut d = Decoder::new();
        d.set_layout(Layout::Bg);
        d.feed(0x1D);
        let events = press(&mut d, &[0x2E]);
        assert_eq!(terminal_bytes(events[0], d.control_held(), d.alt_held()).unwrap().as_bytes(), [3], "Ctrl + the C key (ъ) is Ctrl-C");
    }

    /// k234-ime-2: Serbian, xkb's `rs(basic)`: Cyrillic on QWERTZ, with
    /// `rs(cyrlevel3)` on AltGr.
    #[test]
    fn serbian_types_its_letters_and_xkb_s_third_and_fourth_levels() {
        assert_eq!(typed_on(Layout::Rs, &[0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B]), "љњертзуиопшђ");
        assert_eq!(typed_on(Layout::Rs, &[0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2B]), "асдфгхјклчћж");
        assert_eq!(typed_on(Layout::Rs, &[0x2C, 0x2D, 0x2E, 0x2F, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x0C, 0x0D]), "жџцвбнм,.-'+");
        assert_eq!(shifted_on(Layout::Rs, &[0x10, 0x11, 0x24, 0x2D, 0x03, 0x08, 0x0C]), "ЉЊЈЏ\"/?");
        // AltGr: \ | € ¶ … ← „ “ [ ] ¢ @ { } — ; with Shift £ ® ¥ ↑ » « © –.
        assert_eq!(altgr_on(Layout::Rs, &[0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x1F, 0x20, 0x21, 0x22, 0x2E, 0x2F, 0x30, 0x31, 0x35]), "\\|€¶…←„“[]¢@{}—");
        let fourth: Vec<u16> = [0x12, 0x13, 0x15, 0x16, 0x1F, 0x20, 0x2E, 0x35].iter().map(|&k| ALTGR | SHIFT | k).collect();
        assert_eq!(keys_on(Layout::Rs, &fourth), "£®¥↑»«©–");
        // AltGr+9 is the dead acute, AltGr+3 the dead circumflex: with a
        // space after, the marks themselves.
        assert_eq!(keys_on(Layout::Rs, &[ALTGR | 0x0A, 0x39, ALTGR | 0x04, 0x39]), "´^");
        // AltGr+8, xkb's dead double grave, makes nothing (`compose`
        // knows only the five): the а after it plain.
        assert_eq!(keys_on(Layout::Rs, &[ALTGR | 0x09, 0x1E]), "а");
        // "Здраво, свете" key by key; Ctrl + the C key (ц) is Ctrl-C.
        let keys = [SHIFT | 0x15, 0x20, 0x13, 0x1E, 0x2F, 0x18, 0x33, 0x39, 0x1F, 0x2F, 0x12, 0x14, 0x12];
        assert_eq!(keys_on(Layout::Rs, &keys), "Здраво, свете");
        let mut d = Decoder::new();
        d.set_layout(Layout::Rs);
        d.feed(0x1D);
        let events = press(&mut d, &[0x2E]);
        assert_eq!(terminal_bytes(events[0], d.control_held(), d.alt_held()).unwrap().as_bytes(), [3]);
    }

    #[test]
    fn the_first_five_have_xkb_s_whole_altgr_and_fourth_level() {
        // k234-k232-rest-1: de, fr, uk, es and it as xkeyboard-config
        // 2.46's symbols files write them (each key's line quoted).
        // de: AD01 `q Q at Greek_OMEGA`, AC02 `s S U017F U1E9E`,
        // AE11 `ssharp question backslash questiondown`, AB07 `m M mu
        // masculine`.
        assert_eq!(altgr_on(Layout::De, &[0x10, 0x1F, 0x0C, 0x32]), "@ſ\\µ");
        assert_eq!(keys_on(Layout::De, &[ALTGR | SHIFT | 0x10, ALTGR | SHIFT | 0x1F, ALTGR | SHIFT | 0x0C, ALTGR | SHIFT | 0x32]), "Ωẞ¿º");
        // fr: AD01 `a A ae AE`, AE02 `eacute 2 asciitilde oneeighth`,
        // AC10 `m M mu masculine`, TLDE `twosuperior asciitilde`.
        assert_eq!(altgr_on(Layout::Fr, &[0x10, 0x03, 0x27]), "æ~µ");
        assert_eq!(keys_on(Layout::Fr, &[ALTGR | SHIFT | 0x10, ALTGR | SHIFT | 0x03, ALTGR | SHIFT | 0x27, SHIFT | 0x29]), "Æ⅛º~");
        // uk: AE04 `4 dollar EuroSign onequarter`, latin's AC02 `s S
        // ssharp U1E9E`; AC11's dead circumflex on AltGr, then a.
        assert_eq!(altgr_on(Layout::Uk, &[0x05, 0x1F]), "€ß");
        assert_eq!(keys_on(Layout::Uk, &[ALTGR | SHIFT | 0x05, ALTGR | SHIFT | 0x1F, ALTGR | 0x28, 0x1E]), "¼ẞâ");
        // es: AC10 `ntilde Ntilde dead_tilde dead_doubleacute` (AltGr+ñ
        // then n is ñ; its fourth, a dead key `compose` does not know,
        // nothing), AE02 `2 quotedbl at oneeighth`.
        assert_eq!(keys_on(Layout::Es, &[ALTGR | 0x27, 0x31, ALTGR | SHIFT | 0x27, 0x1E, ALTGR | SHIFT | 0x03]), "ña⅛");
        // it: AC10 `ograve ccedilla at dead_cedilla` (nothing on the
        // fourth), AD11 `egrave eacute bracketleft braceleft`, latin's
        // AD03 `e E EuroSign cent`.
        assert_eq!(altgr_on(Layout::It, &[0x27, 0x1A, 0x12]), "@[€");
        assert_eq!(keys_on(Layout::It, &[ALTGR | SHIFT | 0x27, ALTGR | SHIFT | 0x1A, ALTGR | SHIFT | 0x12]), "{¢");
        // Caps Lock on the fourth as on the others: German AltGr+Q's @
        // is no letter, so Caps changes nothing; French AltGr+A's æ is.
        let mut d = Decoder::new();
        d.set_layout(Layout::Fr);
        press(&mut d, &[0x3A, 0xBA]);
        assert_eq!(keys_typed(&mut d, &[ALTGR | 0x10, ALTGR | SHIFT | 0x10]), "Ææ");
    }

    #[test]
    fn altgr_with_shift_is_xkb_s_fourth_level() {
        // layouts-2's five: AltGr as before, AltGr+Shift its capital or
        // xkb's other sign (latin's ² Ω ẞ, Colemak's Ä Ñ ¥ ÷).
        assert_eq!(altgr_on(Layout::Se, &[0x03, 0x10, 0x1F, 0x56]), "@ωß|");
        assert_eq!(keys_on(Layout::Se, &[ALTGR | SHIFT | 0x03, ALTGR | SHIFT | 0x10, ALTGR | SHIFT | 0x1F, ALTGR | SHIFT | 0x56]), "²Ωẞ¦");
        assert_eq!(keys_on(Layout::Fi, &[ALTGR | SHIFT | 0x03, ALTGR | SHIFT | 0x10, ALTGR | SHIFT | 0x1E]), "”QƏ");
        assert_eq!(keys_on(Layout::Pt, &[ALTGR | SHIFT | 0x03, ALTGR | SHIFT | 0x10, ALTGR | SHIFT | 0x1E]), "⅛ΩÆ");
        assert_eq!(keys_on(Layout::Ch, &[ALTGR | SHIFT | 0x03, ALTGR | SHIFT | 0x10, ALTGR | SHIFT | 0x1E]), "⅛ΩÆ");
        assert_eq!(keys_on(Layout::Colemak, &[ALTGR | SHIFT | 0x10, ALTGR | SHIFT | 0x24, ALTGR | SHIFT | 0x06, ALTGR | SHIFT | 0x0D]), "ÄÑ¥÷");
        // Caps Lock (Portuguese's: Colemak's is a Backspace): AltGr's æ
        // is Æ, AltGr+Shift's æ again; the 2 key keeps @ and ⅛.
        let mut d = Decoder::new();
        d.set_layout(Layout::Pt);
        press(&mut d, &[0x3A, 0xBA]);
        assert_eq!(keys_typed(&mut d, &[ALTGR | 0x1E, ALTGR | SHIFT | 0x1E, ALTGR | 0x03, ALTGR | SHIFT | 0x03]), "Ææ@⅛");
        // A dead key `compose` does not know makes nothing (Swedish's
        // AltGr+Shift+Å, xkb's dead ring above): the a after it plain.
        assert_eq!(keys_on(Layout::Se, &[ALTGR | SHIFT | 0x1A, 0x1E]), "a");
        // The first five have a fourth level too since k234-k232-rest-1
        // (German's Ω on Q; € on E on both, as xkb's `de` has it).
        assert_eq!(keys_on(Layout::De, &[ALTGR | SHIFT | 0x10, ALTGR | SHIFT | 0x12]), "Ω€");
        // AltGr+Shift is never Alt+Shift's switch.
        let mut d = Decoder::new();
        d.set_layout(Layout::Gr);
        press(&mut d, &[0xE0, 0x38, 0x2A, 0xAA, 0xE0, 0xB8]);
        assert_eq!((d.active(), d.take_switch()), (Layout::Gr, None));
    }

    #[test]
    fn a_letter_let_go_after_a_dead_key_leaves_the_mark() {
        // Rolled over, as fast typing does: a down, ´ down and up, a up,
        // e down and up - é, the mark kept for the e (German's ´ is the
        // key left of Backspace). Before k234-scripts-1, a's up took it.
        let mut d = Decoder::new();
        d.set_layout(Layout::De);
        let text: String = press(&mut d, &[0x1E, 0x0D, 0x8D, 0x9E, 0x12, 0x92])
            .into_iter()
            .filter_map(|event| match (event.key, event.pressed) {
                (Key::Char(c), true) => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(text, "aé");
        // A dead key's own up is not a second dead key: ´ ´ is still one
        // mark, and its space the mark alone.
        assert_eq!(typed(&mut d, &[0x0D, 0x0D, 0x39, 0x12]), "´e");
    }

    #[test]
    fn greek_and_cyrillic_marks_compose() {
        assert_eq!(compose('\u{0301}', 'α'), Some('ά'));
        assert_eq!(compose('\u{0301}', 'Ω'), Some('Ώ'));
        assert_eq!(compose('\u{0308}', 'υ'), Some('ϋ'));
        assert_eq!(compose('\u{0308}', 'α'), None);
        assert_eq!(compose(DIALYTIKA_TONOS, 'ι'), Some('ΐ'));
        assert_eq!(compose(DIALYTIKA_TONOS, 'α'), None);
        // The Latin pairs as before.
        assert_eq!(compose('\u{0301}', 'y'), Some('ý'));
        assert_eq!(compose('\u{0308}', 'y'), Some('ÿ'));
        // Each mark, with a space, is a sign of its own.
        for mark in ['\u{0300}', '\u{0301}', '\u{0302}', '\u{0303}', '\u{0308}', DIALYTIKA_TONOS] {
            assert!(compose(mark, ' ').is_some());
        }
    }
}
