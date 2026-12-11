//! Files from the file chooser (K279): what `view`, `player` and `video`
//! (and `paint`) do with the one file the user picks there, kept in one
//! place. Not part of the toolkit's locked interface (`taaj::app` is):
//! a helper over `App::choose_open` and `AppEvent::Chosen`.

use alloc::string::String;
use alloc::vec::Vec;

use gui::chooser::Status;

use crate::app::{App, AppEvent};
use crate::files::{File, FileError, Status as FileStatus};

/// Asks the chooser for a file to open, titled `title`, and waits for the
/// answer: the name the user picked and the file, open only to read. The
/// window's other events meanwhile are let go - the program shows
/// nothing yet; its close box is a cancel, and a window gone a failure.
/// Err with the chooser's status otherwise (`Cancelled`, `Refused`,
/// `Failed`).
pub fn open_one(app: &mut App, title: &str) -> Result<(String, File), Status> {
    if !app.choose_open(title) {
        return Err(Status::Failed);
    }
    loop {
        match app.next() {
            AppEvent::Chosen { status: Status::Picked, name, file: Some(file) } => return Ok((name, file)),
            AppEvent::Chosen { status, .. } => return Err(if status == Status::Picked { Status::Failed } else { status }),
            AppEvent::Close => return Err(Status::Cancelled),
            AppEvent::Gone => return Err(Status::Failed),
            _ => {}
        }
    }
}

/// How the log says a status that is not a pick.
pub fn said(status: Status) -> &'static str {
    match status {
        Status::Picked => "picked",
        Status::Cancelled => "cancelled",
        Status::Refused => "refused",
        Status::Failed => "failed",
    }
}

/// All of `file`, at most `most` bytes (TooBig if it is longer), read
/// through its own handle, piece by piece from where the last ended.
pub fn read_whole(file: &File, most: u64) -> Result<Vec<u8>, FileError> {
    let size = file.size()?;
    if size > most {
        return Err(FileError::Refused(FileStatus::TooBig));
    }
    let mut bytes = alloc::vec![0u8; size as usize];
    let mut at = 0;
    while at < bytes.len() {
        match file.read_at(at as u64, &mut bytes[at..])? {
            0 => break,
            n => at += n,
        }
    }
    bytes.truncate(at);
    Ok(bytes)
}
