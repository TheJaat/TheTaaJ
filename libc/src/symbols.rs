//! Symbols of the objects in a program's image, looked up at run time
//! (K216 step 5, shlib-7): what `dlsym` and `dladdr` read.
//!
//! imaged links a program and its libraries into one image ahead of
//! time (shlib-2) and lists them in its PT_TAAJ_OBJECTS table (shlib-6),
//! each with its own program headers and its load bias. Each object's
//! dynamic section is in the image, where its file put it: through it,
//! the object's dynamic symbol table (`.dynsym`), its names (`.dynstr`)
//! and its hash table - GNU's (`DT_GNU_HASH`, what ld.lld writes by
//! default) or the System V one (`DT_HASH`). Nothing is copied or
//! built: a lookup reads the tables in place, as a dynamic linker does.
//!
//! Only the reading is here, with no system calls, so that it is tested
//! on the host (`make libc-test` compiles this file alone; imaged's
//! link test reads a real image with it). `dynamic.rs` finds the
//! objects and answers dlfcn.h's calls.
//!
//! Everything reads memory at addresses the image gives: the callers
//! promise that the object is mapped (it is, for the program's life -
//! nothing is ever unloaded).

/// One object of the image: its load bias (what its addresses are
/// moved by) and its program headers.
#[derive(Clone, Copy, Debug)]
pub struct Object {
    pub bias: usize,
    pub phdr: *const u8,
    pub phnum: usize,
}

/// A symbol found: its address (moved), its size, its name's place,
/// and whether the address is a resolver to call for the real one
/// (STT_GNU_IFUNC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub address: usize,
    pub size: usize,
    pub name: *const u8,
    pub ifunc: bool,
}

/// Why a lookup found nothing usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// No object defines it.
    NotFound,
    /// A thread-local: its address differs by thread, and the image's
    /// one block does not say where each library's part is.
    ThreadLocal,
}

const PHENT: usize = 56;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;

const DT_NULL: u64 = 0;
const DT_HASH: u64 = 4;
const DT_STRTAB: u64 = 5;
const DT_SYMTAB: u64 = 6;
const DT_STRSZ: u64 = 10;
const DT_SYMENT: u64 = 11;
const DT_NEEDED: u64 = 1;
const DT_GNU_HASH: u64 = 0x6fff_fef5;
const DT_VERSYM: u64 = 0x6fff_fff0;

const SYMENT: usize = 24;
const STB_GLOBAL: u8 = 1;
const STB_WEAK: u8 = 2;
const STB_GNU_UNIQUE: u8 = 10;
const STT_TLS: u8 = 6;
const STT_FUNC: u8 = 2;
const STT_OBJECT: u8 = 1;
const STT_GNU_IFUNC: u8 = 10;
const SHN_UNDEF: u16 = 0;
/// A versioned symbol not to be found by its plain name.
const VERSYM_HIDDEN: u16 = 0x8000;

/// # Safety (for every reader below)
/// The address is mapped and readable for the size read.
unsafe fn u64_at(address: usize) -> u64 {
    // SAFETY: the caller's promise.
    unsafe { (address as *const u64).read_unaligned() }
}
unsafe fn u32_at(address: usize) -> u32 {
    // SAFETY: as above.
    unsafe { (address as *const u32).read_unaligned() }
}
unsafe fn u16_at(address: usize) -> u16 {
    // SAFETY: as above.
    unsafe { (address as *const u16).read_unaligned() }
}
unsafe fn u8_at(address: usize) -> u8 {
    // SAFETY: as above.
    unsafe { (address as *const u8).read() }
}

/// GNU's hash of a name (DT_GNU_HASH): h = h * 33 + c, from 5381.
pub fn gnu_hash(name: &[u8]) -> u32 {
    name.iter().fold(5381u32, |h, &c| h.wrapping_mul(33).wrapping_add(u32::from(c)))
}

/// The System V hash of a name (DT_HASH).
pub fn sysv_hash(name: &[u8]) -> u32 {
    let mut h = 0u32;
    for &c in name {
        h = (h << 4).wrapping_add(u32::from(c));
        let g = h & 0xf000_0000;
        if g != 0 {
            h ^= g >> 24;
        }
        h &= !g;
    }
    h
}

/// An object's dynamic tables, moved to where they are.
#[derive(Clone, Copy, Debug)]
pub struct Tables {
    bias: usize,
    symtab: usize,
    strtab: usize,
    strsz: usize,
    gnu_hash: usize,
    hash: usize,
    versym: usize,
    dynamic: usize,
}

impl Object {
    /// Its `n`th header's word at byte `field`.
    unsafe fn header(&self, n: usize, field: usize) -> u64 {
        // SAFETY: `n < phnum`, the caller's promise for the headers.
        unsafe { u64_at(self.phdr as usize + n * PHENT + field) }
    }

    unsafe fn kind(&self, n: usize) -> u32 {
        // SAFETY: as above.
        unsafe { u32_at(self.phdr as usize + n * PHENT) }
    }

    /// Its loaded segments, moved: (start, end).
    ///
    /// # Safety
    /// The headers are readable.
    pub unsafe fn segments(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        (0..self.phnum).filter_map(move |n| {
            // SAFETY: the caller's promise.
            unsafe {
                (self.kind(n) == PT_LOAD).then(|| {
                    let start = self.bias.wrapping_add(self.header(n, 16) as usize);
                    (start, start.wrapping_add(self.header(n, 40) as usize))
                })
            }
        })
    }

    /// Whether `address` is in one of its loaded segments.
    ///
    /// # Safety
    /// As `segments`.
    pub unsafe fn contains(&self, address: usize) -> bool {
        // SAFETY: the caller's promise.
        unsafe { self.segments() }.any(|(start, end)| start <= address && address < end)
    }

    /// Where its lowest segment starts (Dl_info's dli_fbase).
    ///
    /// # Safety
    /// As `segments`.
    pub unsafe fn start(&self) -> usize {
        // SAFETY: the caller's promise.
        unsafe { self.segments() }.map(|(start, _)| start).min().unwrap_or(self.bias)
    }

    /// Its dynamic tables, if it has a dynamic section with a symbol
    /// table, its names, and a hash table to find them by.
    ///
    /// # Safety
    /// The object is mapped as its headers say.
    pub unsafe fn tables(&self) -> Option<Tables> {
        // SAFETY: the caller's promise, for this and every read below.
        unsafe {
            let n = (0..self.phnum).find(|&n| self.kind(n) == PT_DYNAMIC)?;
            let dynamic = self.bias.wrapping_add(self.header(n, 16) as usize);
            let entries = self.header(n, 40) as usize / 16;
            let mut t = Tables { bias: self.bias, symtab: 0, strtab: 0, strsz: 0, gnu_hash: 0, hash: 0, versym: 0, dynamic };
            let at = |value: u64| self.bias.wrapping_add(value as usize);
            for e in 0..entries {
                let (tag, value) = (u64_at(dynamic + 16 * e), u64_at(dynamic + 16 * e + 8));
                match tag {
                    DT_NULL => break,
                    DT_SYMTAB => t.symtab = at(value),
                    DT_STRTAB => t.strtab = at(value),
                    DT_STRSZ => t.strsz = value as usize,
                    DT_GNU_HASH => t.gnu_hash = at(value),
                    DT_HASH => t.hash = at(value),
                    DT_VERSYM => t.versym = at(value),
                    // Another size of symbol: not one this reads.
                    DT_SYMENT if value as usize != SYMENT => return None,
                    _ => {}
                }
            }
            (t.symtab != 0 && t.strtab != 0 && (t.gnu_hash != 0 || t.hash != 0)).then_some(t)
        }
    }
}

/// Symbol `index`'s fields: (name offset, info, section, value, size).
#[derive(Clone, Copy)]
struct Sym {
    name: u32,
    info: u8,
    shndx: u16,
    value: u64,
    size: u64,
}

impl Tables {
    unsafe fn sym(&self, index: usize) -> Sym {
        let at = self.symtab + index * SYMENT;
        // SAFETY: the caller's promise: `index` is in the table.
        unsafe { Sym { name: u32_at(at), info: u8_at(at + 4), shndx: u16_at(at + 6), value: u64_at(at + 8), size: u64_at(at + 16) } }
    }

    /// The name at `offset` in the string table, as bytes (no 0), if it
    /// ends inside the table.
    unsafe fn name(&self, offset: u32) -> Option<&[u8]> {
        let start = offset as usize;
        if self.strsz != 0 && start >= self.strsz {
            return None;
        }
        let limit = if self.strsz != 0 { self.strsz - start } else { usize::MAX };
        // SAFETY: the table is mapped up to its 0 (and within strsz).
        unsafe {
            let mut length = 0;
            while length < limit && u8_at(self.strtab + start + length) != 0 {
                length += 1;
            }
            (length < limit).then(|| core::slice::from_raw_parts((self.strtab + start) as *const u8, length))
        }
    }

    /// Whether symbol `index` (`s`) is a definition another object may
    /// use by its plain name.
    unsafe fn exported(&self, index: usize, s: &Sym) -> bool {
        let binding = s.info >> 4;
        let visible = matches!(binding, STB_GLOBAL | STB_WEAK | STB_GNU_UNIQUE);
        // SAFETY: the version table has an entry per symbol.
        let hidden = self.versym != 0 && unsafe { u16_at(self.versym + 2 * index) } & VERSYM_HIDDEN != 0;
        visible && s.shndx != SHN_UNDEF && !hidden
    }

    /// The symbol called `name` this object defines.
    ///
    /// # Safety
    /// The tables are mapped and well formed.
    pub unsafe fn lookup(&self, name: &[u8]) -> Result<Found, Missing> {
        // SAFETY: the caller's promise.
        let index = unsafe { if self.gnu_hash != 0 { self.gnu_lookup(name) } else { self.sysv_lookup(name) } }.ok_or(Missing::NotFound)?;
        // SAFETY: an index the hash table gave.
        let s = unsafe { self.sym(index) };
        if s.info & 0xf == STT_TLS {
            return Err(Missing::ThreadLocal);
        }
        // SAFETY: as above.
        Ok(self.found(&s))
    }

    fn found(&self, s: &Sym) -> Found {
        Found {
            address: self.bias.wrapping_add(s.value as usize),
            size: s.size as usize,
            name: (self.strtab + s.name as usize) as *const u8,
            ifunc: s.info & 0xf == STT_GNU_IFUNC,
        }
    }

    unsafe fn matches(&self, index: usize, name: &[u8]) -> bool {
        // SAFETY: the caller's promise: `index` is in the table.
        unsafe {
            let s = self.sym(index);
            self.exported(index, &s) && self.name(s.name) == Some(name)
        }
    }

    unsafe fn gnu_lookup(&self, name: &[u8]) -> Option<usize> {
        let t = self.gnu_hash;
        // SAFETY: the caller's promise: a GNU hash table at `t`.
        unsafe {
            let (buckets, offset, bloom_words, shift) = (u32_at(t) as usize, u32_at(t + 4) as usize, u32_at(t + 8) as usize, u32_at(t + 12));
            if buckets == 0 || bloom_words == 0 {
                return None;
            }
            let h = gnu_hash(name);
            // The Bloom filter: two bits per name, in one 64-bit word.
            let word = u64_at(t + 16 + 8 * ((h as usize / 64) % bloom_words));
            if word & (1 << (h % 64)) == 0 || word & (1 << ((h >> (shift % 32)) % 64)) == 0 {
                return None;
            }
            let bucket_at = t + 16 + 8 * bloom_words;
            let chain_at = bucket_at + 4 * buckets;
            let mut index = u32_at(bucket_at + 4 * (h as usize % buckets)) as usize;
            if index < offset {
                return None;
            }
            loop {
                let chained = u32_at(chain_at + 4 * (index - offset));
                if chained | 1 == h | 1 && self.matches(index, name) {
                    return Some(index);
                }
                if chained & 1 != 0 {
                    return None;
                }
                index += 1;
            }
        }
    }

    unsafe fn sysv_lookup(&self, name: &[u8]) -> Option<usize> {
        let t = self.hash;
        // SAFETY: the caller's promise: a System V hash table at `t`.
        unsafe {
            let (buckets, chains) = (u32_at(t) as usize, u32_at(t + 4) as usize);
            if buckets == 0 {
                return None;
            }
            let mut index = u32_at(t + 8 + 4 * (sysv_hash(name) as usize % buckets)) as usize;
            // At most every symbol once: a loop in a broken table ends.
            for _ in 0..chains {
                if index == 0 || index >= chains {
                    return None;
                }
                if self.matches(index, name) {
                    return Some(index);
                }
                index = u32_at(t + 8 + 4 * buckets + 4 * index) as usize;
            }
            None
        }
    }

    /// How many symbols the table has: DT_HASH says; GNU's table only
    /// through its last chain's end.
    unsafe fn count(&self) -> usize {
        // SAFETY: the caller's promise.
        unsafe {
            if self.hash != 0 {
                return u32_at(self.hash + 4) as usize;
            }
            let t = self.gnu_hash;
            let (buckets, offset, bloom_words) = (u32_at(t) as usize, u32_at(t + 4) as usize, u32_at(t + 8) as usize);
            let bucket_at = t + 16 + 8 * bloom_words;
            let chain_at = bucket_at + 4 * buckets;
            let last = (0..buckets).map(|b| u32_at(bucket_at + 4 * b) as usize).max().unwrap_or(0);
            if last < offset {
                return offset;
            }
            let mut index = last;
            while u32_at(chain_at + 4 * (index - offset)) & 1 == 0 {
                index += 1;
            }
            index + 1
        }
    }

    /// The symbol `address` is in - one whose bytes hold it - else the
    /// nearest that starts below it (as glibc's dladdr): a function's or
    /// a variable's, defined here.
    ///
    /// # Safety
    /// As `lookup`.
    pub unsafe fn nearest(&self, address: usize) -> Option<Found> {
        let mut best: Option<(usize, Sym)> = None;
        // SAFETY: the caller's promise; every index below `count`.
        unsafe {
            for index in 1..self.count() {
                let s = self.sym(index);
                let kind = s.info & 0xf;
                if s.shndx == SHN_UNDEF || !matches!(kind, STT_FUNC | STT_OBJECT | STT_GNU_IFUNC) {
                    continue;
                }
                let start = self.bias.wrapping_add(s.value as usize);
                if start > address {
                    continue;
                }
                let inside = address < start.wrapping_add((s.size as usize).max(1));
                let better = match best {
                    None => true,
                    Some((_, b)) => {
                        let b_start = self.bias.wrapping_add(b.value as usize);
                        let b_inside = address < b_start.wrapping_add((b.size as usize).max(1));
                        (inside && !b_inside) || (inside == b_inside && start > b_start)
                    }
                };
                if better {
                    best = Some((index, s));
                }
            }
            best.map(|(_, s)| self.found(&s))
        }
    }

    /// The names it needs (DT_NEEDED), in order, to `each`.
    ///
    /// # Safety
    /// As `lookup`.
    pub unsafe fn needed(&self, mut each: impl FnMut(&[u8])) {
        // SAFETY: the caller's promise: the dynamic section ends in
        // DT_NULL.
        unsafe {
            let mut at = self.dynamic;
            loop {
                let (tag, value) = (u64_at(at), u64_at(at + 8));
                if tag == DT_NULL {
                    return;
                }
                if tag == DT_NEEDED {
                    if let Some(name) = self.name(value as u32) {
                        each(name);
                    }
                }
                at += 16;
            }
        }
    }
}

/// Whether `asked` (dlopen's name) names an object called `name` in the
/// image: the same name, or the same last part ("/system/lib/libm.so"
/// and "libm.so").
pub fn same_object(asked: &[u8], name: &[u8]) -> bool {
    let last = |s: &[u8]| -> usize { s.iter().rposition(|&c| c == b'/').map_or(0, |p| p + 1) };
    asked == name || (!asked.is_empty() && asked[last(asked)..] == name[last(name)..])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small object laid out in memory as a linker would: headers, a
    /// dynamic section, symbols, names and a hash table of either kind.
    struct Built {
        memory: Vec<u8>,
        phnum: usize,
    }

    const NAMES: [&str; 5] = ["add", "counter", "hidden_v", "tls_var", "weak_one"];

    fn put(memory: &mut [u8], at: usize, bytes: &[u8]) {
        memory[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// Symbols: 0 null; 1 "add" a function at 0x1000 (16 bytes);
    /// 2 "counter" an object at 0x2000 (8); 3 "hidden_v" hidden by its
    /// version; 4 "tls_var" a thread-local; 5 "weak_one" weak, at 0x1010;
    /// 6 "undefined_one", undefined. `gnu`: GNU's hash table, else DT_HASH.
    fn build(gnu: bool) -> Built {
        let mut m = vec![0u8; 0x3000];
        // Names at 0x800.
        let mut strtab = vec![0u8];
        let mut offsets = vec![];
        for name in NAMES.iter().chain(["undefined_one", "libother.so"].iter()) {
            offsets.push(strtab.len() as u32);
            strtab.extend_from_slice(name.as_bytes());
            strtab.push(0);
        }
        put(&mut m, 0x800, &strtab);
        // Symbols at 0x400: ordered for GNU's table (all hashed, offset 1).
        let syms: [(u32, u8, u16, u64, u64); 6] = [
            (offsets[0], (STB_GLOBAL << 4) | STT_FUNC, 7, 0x1000, 16),
            (offsets[1], (STB_GLOBAL << 4) | STT_OBJECT, 8, 0x2000, 8),
            (offsets[2], (STB_GLOBAL << 4) | STT_FUNC, 7, 0x1020, 4),
            (offsets[3], (STB_GLOBAL << 4) | STT_TLS, 9, 0x10, 4),
            (offsets[4], (STB_WEAK << 4) | STT_FUNC, 7, 0x1010, 8),
            (offsets[5], (STB_GLOBAL << 4) | STT_FUNC, 0, 0, 0),
        ];
        for (n, (name, info, shndx, value, size)) in syms.iter().enumerate() {
            let at = 0x400 + SYMENT * (n + 1);
            put(&mut m, at, &name.to_le_bytes());
            m[at + 4] = *info;
            put(&mut m, at + 6, &shndx.to_le_bytes());
            put(&mut m, at + 8, &value.to_le_bytes());
            put(&mut m, at + 16, &size.to_le_bytes());
        }
        // Versions at 0x700: hidden_v's hidden.
        for n in 0..7 {
            put(&mut m, 0x700 + 2 * n, &(if n == 3 { VERSYM_HIDDEN | 2 } else { 1u16 }).to_le_bytes());
        }
        let all: Vec<&str> = NAMES.iter().copied().chain(["undefined_one"]).collect();
        let hash_at = 0xa00;
        if gnu {
            // One bucket (so every symbol, 1..=6, is one chain), a Bloom
            // filter of one word with every bit set.
            let mut t = vec![];
            t.extend_from_slice(&1u32.to_le_bytes());
            t.extend_from_slice(&1u32.to_le_bytes());
            t.extend_from_slice(&1u32.to_le_bytes());
            t.extend_from_slice(&6u32.to_le_bytes());
            t.extend_from_slice(&u64::MAX.to_le_bytes());
            t.extend_from_slice(&1u32.to_le_bytes());
            for (n, name) in all.iter().enumerate() {
                let last = n == all.len() - 1;
                t.extend_from_slice(&((gnu_hash(name.as_bytes()) & !1) | u32::from(last)).to_le_bytes());
            }
            put(&mut m, hash_at, &t);
        } else {
            // Three buckets; chains for 7 symbols.
            let (buckets, chains) = (3usize, 7usize);
            let mut bucket = vec![0u32; buckets];
            let mut chain = vec![0u32; chains];
            for (n, name) in all.iter().enumerate() {
                let index = n + 1;
                let b = sysv_hash(name.as_bytes()) as usize % buckets;
                chain[index] = bucket[b];
                bucket[b] = index as u32;
            }
            let mut t = vec![];
            t.extend_from_slice(&(buckets as u32).to_le_bytes());
            t.extend_from_slice(&(chains as u32).to_le_bytes());
            for v in bucket.iter().chain(chain.iter()) {
                t.extend_from_slice(&v.to_le_bytes());
            }
            put(&mut m, hash_at, &t);
        }
        // The dynamic section at 0x200.
        let dynamic: [(u64, u64); 8] = [
            (DT_NEEDED, u64::from(offsets[6])),
            (DT_SYMTAB, 0x400),
            (DT_STRTAB, 0x800),
            (DT_STRSZ, strtab.len() as u64),
            (DT_SYMENT, SYMENT as u64),
            (if gnu { DT_GNU_HASH } else { DT_HASH }, hash_at as u64),
            (DT_VERSYM, 0x700),
            (DT_NULL, 0),
        ];
        for (n, (tag, value)) in dynamic.iter().enumerate() {
            put(&mut m, 0x200 + 16 * n, &tag.to_le_bytes());
            put(&mut m, 0x200 + 16 * n + 8, &value.to_le_bytes());
        }
        // Headers at 0: one load of it all, and the dynamic section.
        let header = |kind: u32, vaddr: u64, size: u64| {
            let mut h = vec![0u8; PHENT];
            h[0..4].copy_from_slice(&kind.to_le_bytes());
            h[16..24].copy_from_slice(&vaddr.to_le_bytes());
            h[40..48].copy_from_slice(&size.to_le_bytes());
            h
        };
        let mut headers = header(PT_LOAD, 0, 0x3000);
        headers.extend(header(PT_DYNAMIC, 0x200, 16 * 8));
        put(&mut m, 0, &headers);
        Built { memory: m, phnum: 2 }
    }

    fn object(b: &Built) -> Object {
        Object { bias: b.memory.as_ptr() as usize, phdr: b.memory.as_ptr(), phnum: b.phnum }
    }

    fn name_of(found: Found) -> String {
        // SAFETY: names in the built table end in 0.
        unsafe { std::ffi::CStr::from_ptr(found.name.cast()) }.to_str().unwrap().to_string()
    }

    #[test]
    fn names_are_found_through_either_hash_table() {
        for gnu in [true, false] {
            let b = build(gnu);
            let o = object(&b);
            let base = o.bias;
            // SAFETY: the built object is mapped (a Vec) as its headers say.
            let t = unsafe { o.tables() }.expect("tables");
            let look = |name: &str| unsafe { t.lookup(name.as_bytes()) };
            assert_eq!(look("add").map(|f| (f.address - base, f.size)), Ok((0x1000, 16)), "gnu {gnu}");
            assert_eq!(look("counter").map(|f| f.address - base), Ok(0x2000));
            assert_eq!(look("weak_one").map(|f| f.address - base), Ok(0x1010), "a weak definition is found");
            assert_eq!(look("hidden_v"), Err(Missing::NotFound), "a hidden version is not found by its plain name");
            assert_eq!(look("tls_var"), Err(Missing::ThreadLocal));
            assert_eq!(look("undefined_one"), Err(Missing::NotFound), "an undefined symbol is not a definition");
            assert_eq!(look("nothing"), Err(Missing::NotFound));
            assert_eq!(look(""), Err(Missing::NotFound));
            assert_eq!(look("ad"), Err(Missing::NotFound));
            assert_eq!(look("add").map(name_of), Ok("add".to_string()));
            let mut needed = vec![];
            // SAFETY: as above.
            unsafe { t.needed(|n| needed.push(String::from_utf8(n.to_vec()).unwrap())) };
            assert_eq!(needed, ["libother.so"]);
        }
    }

    #[test]
    fn an_address_finds_its_symbol_and_object() {
        for gnu in [true, false] {
            let b = build(gnu);
            let o = object(&b);
            let base = o.bias;
            // SAFETY: as above.
            let t = unsafe { o.tables() }.unwrap();
            let near = |offset: usize| unsafe { t.nearest(base + offset) }.map(|f| (name_of(f), f.address - base));
            assert_eq!(near(0x1000), Some(("add".into(), 0x1000)));
            assert_eq!(near(0x100f), Some(("add".into(), 0x1000)), "inside add");
            assert_eq!(near(0x1014), Some(("weak_one".into(), 0x1010)));
            assert_eq!(near(0x2004), Some(("counter".into(), 0x2000)));
            assert_eq!(near(0x2100), Some(("counter".into(), 0x2000)), "past every symbol: the nearest below");
            assert_eq!(near(0x0fff), None, "before the first");
            // dladdr's side of it: the object, by its segments.
            // SAFETY: as above.
            unsafe {
                assert!(o.contains(base + 0x2fff));
                assert!(!o.contains(base + 0x3000));
                assert_eq!(o.start(), base);
            }
        }
    }

    #[test]
    fn hashes_are_the_abi_s() {
        // Values from the GNU and System V ABI documents' examples.
        assert_eq!(gnu_hash(b""), 0x0000_1505);
        assert_eq!(gnu_hash(b"printf"), 0x156b_2bb8);
        assert_eq!(sysv_hash(b""), 0);
        assert_eq!(sysv_hash(b"printf"), 0x0779_05a6);
    }

    #[test]
    fn dlopen_names_an_object_by_its_name_or_its_last_part() {
        assert!(same_object(b"libm.so", b"libm.so"));
        assert!(same_object(b"/system/lib/libm.so", b"libm.so"));
        assert!(same_object(b"libm.so", b"/system/lib/libm.so"));
        assert!(!same_object(b"libm.so.6", b"libm.so"));
        assert!(!same_object(b"m.so", b"libm.so"));
        assert!(!same_object(b"", b"libm.so"));
        assert!(!same_object(b"/x/", b"libm.so"));
    }

    #[test]
    fn a_real_library_from_ld_lld() {
        // A library built by this host's clang and ld.lld, its segments
        // laid out at their addresses as the image holds them: every
        // exported function found where its file says, through the
        // GNU hash table lld writes. Skipped without the tools.
        let dir = std::env::temp_dir().join(format!("taaj-symbols-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = "int lib_add(int a, int b) { return a + b; }\nint lib_counter;\nstatic int lib_private(void) { return 1; }\nint lib_calls(void) { return lib_private(); }\n";
        std::fs::write(dir.join("lib.c"), source).unwrap();
        let run = |tool: &str, args: &[&str]| std::process::Command::new(tool).current_dir(&dir).args(args).status().ok().map(|s| assert!(s.success(), "{tool} failed"));
        if run("clang", &["--target=x86_64-unknown-none-elf", "-O2", "-ffreestanding", "-fPIC", "-c", "lib.c"]).is_none()
            || run("ld.lld", &["-shared", "-z", "now", "-soname", "libt.so", "lib.o", "-o", "libt.so"]).is_none()
        {
            eprintln!("no clang or ld.lld: skipped");
            return;
        }
        let file = std::fs::read(dir.join("libt.so")).unwrap();
        let word = |at: usize| u64::from_le_bytes(file[at..at + 8].try_into().unwrap());
        let (phoff, phnum) = (word(32) as usize, u16::from_le_bytes([file[56], file[57]]) as usize);
        // Loaded: each segment at its address in a buffer.
        let mut memory = vec![0u8; 0x10_0000];
        for n in 0..phnum {
            let h = phoff + n * PHENT;
            if u32::from_le_bytes(file[h..h + 4].try_into().unwrap()) == PT_LOAD {
                let (offset, vaddr, filesz) = (word(h + 8) as usize, word(h + 16) as usize, word(h + 32) as usize);
                memory[vaddr..vaddr + filesz].copy_from_slice(&file[offset..offset + filesz]);
            }
        }
        let o = Object { bias: memory.as_ptr() as usize, phdr: file[phoff..].as_ptr(), phnum };
        // The symbols' places from the file's own symbol table, by llvm-nm
        // -D if it is there; else the lookups' own agreement below.
        // SAFETY: the segments are laid out in `memory`; headers in `file`.
        let t = unsafe { o.tables() }.expect("lld writes .dynsym, .dynstr and .gnu.hash");
        let add = unsafe { t.lookup(b"lib_add") }.expect("lib_add");
        let calls = unsafe { t.lookup(b"lib_calls") }.expect("lib_calls");
        let counter = unsafe { t.lookup(b"lib_counter") }.expect("lib_counter");
        assert_ne!(add.address, calls.address);
        assert_eq!(unsafe { t.lookup(b"lib_private") }, Err(Missing::NotFound), "a static function is not exported");
        // And back: each address to its name.
        for (found, name) in [(add, "lib_add"), (calls, "lib_calls"), (counter, "lib_counter")] {
            assert_eq!(unsafe { t.nearest(found.address) }.map(name_of).as_deref(), Some(name));
            assert!(unsafe { o.contains(found.address) });
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
