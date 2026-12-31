//! Saving a file so that it replaces the old one as the user expects
//! (chooser-1, K279; paint's and the file chooser's saves, and edit's).
//!
//! A save is written beside the file - `TARGET.saving` - and renamed
//! over it in one step, so a crash leaves the old file or the new one,
//! never neither (paint-1). Two things that step must not lose:
//!
//! - **A symbolic link.** Saving to `pic.png` when `pic.png` is a link to
//!   `art/pic.png` must change `art/pic.png` and leave the link: renaming
//!   over the link's own name would put a plain file where it was. So the
//!   name is followed first (`place`), every link on the way, and the
//!   `.saving` file is written beside the *target*. A link to nothing yet
//!   is followed too: the save makes its target, as on Unix.
//! - **What the old file had besides its bytes**: its mode, and its
//!   attributes where the store keeps them (TaajFS does, J111). A new file
//!   is made with the defaults, so `put_in_place` copies both onto the
//!   `.saving` file before the rename. A store that keeps neither (FAT)
//!   says NotSupported, which the implementations take as nothing to keep.
//!
//! The steps are written against `Beside`, so they run on the host
//! against a real TaajFS volume (the tests below) and in programs against
//! the file service (`taaj::files::Files`).

use alloc::format;
use alloc::string::String;

/// What the file is written as first, beside the file it replaces.
pub const SAVING: &str = ".saving";

/// What saving beside a file needs of the files.
pub trait Beside {
    type Error;
    /// `name` with every symbolic link on its way followed, the last one
    /// too; as it was if it goes through none.
    fn follow(&mut self, name: &str) -> Result<String, Self::Error>;
    /// The mode of the file at `path`, or None if there is none there.
    fn mode(&mut self, path: &str) -> Option<u32>;
    /// Ok as well when the store keeps no modes.
    fn set_mode(&mut self, path: &str, mode: u32) -> Result<(), Self::Error>;
    /// Every attribute of `from` given to `to`; Ok as well when the store
    /// keeps none.
    fn copy_attributes(&mut self, from: &str, to: &str) -> Result<(), Self::Error>;
    /// `from` renamed over `to`, replacing it in one step.
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Self::Error>;
    fn remove(&mut self, path: &str) -> Result<(), Self::Error>;
    /// Whether a directory is at `path` itself - a symbolic link there
    /// not followed (lstat).
    fn is_directory(&mut self, path: &str) -> bool;
}

/// Where a save goes: the file it replaces (links followed), and the
/// file written first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub target: String,
    pub saving: String,
}

/// Where saving `name` writes.
pub fn place<S: Beside>(files: &mut S, name: &str) -> Result<Place, S::Error> {
    let target = files.follow(name)?;
    let saving = format!("{target}{SAVING}");
    Ok(Place { target, saving })
}

/// The `.saving` file, written, put in place of the target: the old
/// file's mode and attributes copied onto it first (if there is an old
/// file), then renamed over it. If any step fails, the `.saving` file is
/// removed and the target is as it was.
pub fn put_in_place<S: Beside>(files: &mut S, place: &Place) -> Result<(), S::Error> {
    let done = carry_over(files, place).and_then(|()| files.rename(&place.saving, &place.target));
    if done.is_err() {
        let _ = files.remove(&place.saving);
    }
    done
}

/// The old file's mode and attributes put on the `.saving` file, if
/// there is an old file: `put_in_place`'s first step, and the end of a
/// durable save's write (`taaj::files::Files::save_beside`,
/// durable-saves-1), which renames only once the epoch says it may.
pub fn carry_over<S: Beside>(files: &mut S, place: &Place) -> Result<(), S::Error> {
    if let Some(mode) = files.mode(&place.target) {
        files.set_mode(&place.saving, mode)?;
        files.copy_attributes(&place.target, &place.saving)?;
    }
    Ok(())
}

/// Why `clear_stale` left the `.saving` name as it was: the save is
/// refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotCleared<E> {
    /// A directory has the name: never removed - even an empty one is
    /// not a save's, and may be someone's (the second review's W3).
    Directory,
    /// The removal failed.
    Failed(E),
}

/// Before a save opens its `.saving` file: a file or symbolic link that
/// has that name now - a stale one a crash left, or one planted there (a
/// link, or a second name of another file, whose bytes an emptying open
/// would destroy and hand out) - removed, so that the save then makes a
/// new file (create-new: open::CREATE | open::EXCLUSIVE, k275-chooser-1).
/// A removal takes the name only, never what a link names or a second
/// name's other names. Ok if nothing was there (`not_there` says which
/// error means that); a directory there, or a removal that failed,
/// refuses the save.
pub fn clear_stale<S: Beside>(files: &mut S, place: &Place, not_there: impl Fn(&S::Error) -> bool) -> Result<(), NotCleared<S::Error>> {
    if files.is_directory(&place.saving) {
        return Err(NotCleared::Directory);
    }
    match files.remove(&place.saving) {
        Err(error) if !not_there(&error) => Err(NotCleared::Failed(error)),
        _ => Ok(()),
    }
}

/// A save given up: the `.saving` file removed, the target untouched.
pub fn give_up<S: Beside>(files: &mut S, place: &Place) {
    let _ = files.remove(&place.saving);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Status;
    use crate::{path, Attribute, DiskStore, Store};
    use alloc::string::ToString;
    use alloc::vec::Vec;
    use taajfs::{format_volume, MemDevice};

    /// A TaajFS volume in memory, as the file service has it.
    struct Volume(DiskStore<MemDevice>);

    fn fresh() -> Volume {
        let mut device = MemDevice::new(256);
        format_volume(&mut device, 256).unwrap();
        Volume(DiskStore::mount(device).unwrap())
    }

    impl Beside for Volume {
        type Error = Status;
        fn follow(&mut self, name: &str) -> Result<String, Status> {
            let mut name = name.to_string();
            for _ in 0..8 {
                let Some((at, target)) = self.0.find_link(&name, true) else { return Ok(name) };
                let (head, rest) = name.split_at(at);
                let parent = head.rsplit_once('/').map_or("", |(parent, _)| parent);
                name = path::resolve(parent, &format!("{}{rest}", core::str::from_utf8(&target).unwrap()));
            }
            Err(Status::Link)
        }
        fn mode(&mut self, path: &str) -> Option<u32> {
            self.0.metadata(path).ok().map(|meta| meta.mode)
        }
        fn set_mode(&mut self, path: &str, mode: u32) -> Result<(), Status> {
            self.0.set_mode(path, mode as u16)
        }
        fn copy_attributes(&mut self, from: &str, to: &str) -> Result<(), Status> {
            for attribute in self.0.attributes(from)? {
                self.0.set_attribute(to, attribute)?;
            }
            Ok(())
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
            self.0.rename(from, to)
        }
        fn remove(&mut self, path: &str) -> Result<(), Status> {
            self.0.remove(path)
        }
        fn is_directory(&mut self, path: &str) -> bool {
            self.0.stat(path).is_ok_and(|(kind, _)| kind == crate::protocol::Kind::Directory)
        }
    }

    fn contents(v: &mut Volume, name: &str) -> Vec<u8> {
        let mut out = [0u8; 64];
        let n = v.0.read(name, 0, &mut out).unwrap();
        out[..n].to_vec()
    }

    /// The whole save, as paint does it: placed, written, put in place.
    fn save(v: &mut Volume, name: &str, bytes: &[u8]) -> Place {
        let place = place(v, name).unwrap();
        v.0.truncate(&place.saving, 0).unwrap();
        v.0.write(&place.saving, 0, bytes).unwrap();
        put_in_place(v, &place).unwrap();
        place
    }

    #[test]
    fn a_save_through_a_link_changes_the_target_and_keeps_the_link() {
        let mut v = fresh();
        v.0.make_directory("art").unwrap();
        v.0.write("art/pic.png", 0, b"old").unwrap();
        v.0.symlink("pic.png", b"art/pic.png").unwrap();
        let placed = save(&mut v, "pic.png", b"new");
        assert_eq!(placed, Place { target: "art/pic.png".to_string(), saving: "art/pic.png.saving".to_string() });
        assert_eq!(v.0.read_link("pic.png").unwrap(), b"art/pic.png", "still a link");
        assert_eq!(contents(&mut v, "art/pic.png"), b"new");
        assert_eq!(v.0.stat("art/pic.png.saving"), Err(Status::NotFound));
        // A link to a link, and one inside a linked directory.
        v.0.symlink("again", b"pic.png").unwrap();
        v.0.symlink("pics", b"art").unwrap();
        assert_eq!(place(&mut v, "again").unwrap().target, "art/pic.png");
        assert_eq!(place(&mut v, "pics/pic.png").unwrap().target, "art/pic.png");
        // A link to nothing yet: the save makes its target.
        v.0.symlink("later", b"art/later.png").unwrap();
        save(&mut v, "later", b"made");
        assert_eq!(contents(&mut v, "art/later.png"), b"made");
        assert_eq!(v.0.read_link("later").unwrap(), b"art/later.png");
    }

    #[test]
    fn a_save_keeps_the_old_file_s_mode_and_attributes() {
        let mut v = fresh();
        v.0.write("notes", 0, b"old").unwrap();
        v.0.set_mode("notes", 0o600).unwrap();
        v.0.set_attribute("notes", Attribute::new("user.tag", 1, b"red")).unwrap();
        save(&mut v, "notes", b"new");
        assert_eq!(contents(&mut v, "notes"), b"new");
        assert_eq!(v.0.metadata("notes").unwrap().mode, 0o600);
        assert_eq!(v.0.attributes("notes").unwrap(), [Attribute::new("user.tag", 1, b"red")]);
        // A new file: the defaults, nothing copied.
        save(&mut v, "fresh", b"x");
        let default = { v.0.write("plain", 0, b"y").unwrap(); v.0.metadata("plain").unwrap().mode };
        assert_eq!(v.0.metadata("fresh").unwrap().mode, default);
        assert!(v.0.attributes("fresh").unwrap().is_empty());
    }

    #[test]
    fn a_stale_or_planted_saving_is_cleared_and_never_reused() {
        use crate::Store;
        let mut v = fresh();
        let gone = |error: &Status| *error == Status::NotFound;
        v.0.write("f", 0, b"old").unwrap();
        let p = place(&mut v, "f").unwrap();
        // Nothing there: nothing to do.
        assert_eq!(clear_stale(&mut v, &p, gone), Ok(()));
        // A second name of another file planted as f.saving: the name
        // goes, the other file stays whole (an emptying open of the name
        // would have emptied it).
        v.0.write("victim", 0, b"precious").unwrap();
        v.0.link("victim", "f.saving").unwrap();
        assert_eq!(clear_stale(&mut v, &p, gone), Ok(()));
        assert_eq!(v.0.stat("f.saving"), Err(Status::NotFound));
        assert_eq!(contents(&mut v, "victim"), b"precious");
        // A stale one a crash left: gone.
        v.0.write("f.saving", 0, b"half").unwrap();
        assert_eq!(clear_stale(&mut v, &p, gone), Ok(()));
        assert_eq!(v.0.stat("f.saving"), Err(Status::NotFound));
        // A symbolic link: the link goes, not its target.
        v.0.symlink("f.saving", b"victim").unwrap();
        assert_eq!(clear_stale(&mut v, &p, gone), Ok(()));
        assert_eq!(v.0.stat("f.saving"), Err(Status::NotFound));
        assert_eq!(contents(&mut v, "victim"), b"precious");
        // A directory is never removed, even an empty one: the save
        // refused (the second review's W3).
        v.0.make_directory("f.saving").unwrap();
        assert_eq!(clear_stale(&mut v, &p, gone), Err(NotCleared::Directory));
        assert_eq!(v.0.stat("f.saving").unwrap().0, crate::protocol::Kind::Directory, "still there");
        v.0.write("f.saving/x", 0, b"x").unwrap();
        assert_eq!(clear_stale(&mut v, &p, gone), Err(NotCleared::Directory));
        assert_eq!(contents(&mut v, "f"), b"old");
        // A link to a directory is a link: it goes, the directory stays.
        v.0.remove("f.saving/x").unwrap();
        v.0.rename("f.saving", "dir").unwrap();
        v.0.symlink("f.saving", b"dir").unwrap();
        assert_eq!(clear_stale(&mut v, &p, gone), Ok(()));
        assert_eq!(v.0.stat("dir").unwrap().0, crate::protocol::Kind::Directory);
    }

    #[test]
    fn a_failed_or_given_up_save_leaves_the_file_and_no_saving() {
        let mut v = fresh();
        v.0.write("f", 0, b"old").unwrap();
        // Given up after writing.
        let p = place(&mut v, "f").unwrap();
        v.0.write(&p.saving, 0, b"half").unwrap();
        give_up(&mut v, &p);
        assert_eq!(contents(&mut v, "f"), b"old");
        assert_eq!(v.0.stat("f.saving"), Err(Status::NotFound));
        // The rename refused (the target is a directory): removed too.
        v.0.make_directory("d").unwrap();
        let p = place(&mut v, "d").unwrap();
        v.0.write(&p.saving, 0, b"x").unwrap();
        assert!(put_in_place(&mut v, &p).is_err());
        assert_eq!(v.0.stat("d.saving"), Err(Status::NotFound));
        assert_eq!(v.0.stat("d").unwrap().0, crate::protocol::Kind::Directory);
    }
}
