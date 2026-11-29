//! The fonts TheTaaJ carries, in the programs that draw text with them:
//! DejaVu Sans Mono for the terminal and the editor (every character as
//! wide as the next), DejaVu Sans after it for the characters the first
//! has not (Hebrew, more Arabic). Their licence is in
//! `fonts/LICENSE-DejaVu.txt`; they are subsets of Ubuntu's, with the
//! characters TheTaaJ draws (`fonts/README.txt`: 254 KB, not 1.1 MB -
//! the terminal that carries them is in the kernel's image).

pub const MONO: &[u8] = include_bytes!("../../fonts/DejaVuSansMono.ttf");
pub const SANS: &[u8] = include_bytes!("../../fonts/DejaVuSans.ttf");
