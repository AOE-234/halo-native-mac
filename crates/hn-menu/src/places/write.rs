//! Writing into the private folder: never through a link, and never half a file.
use super::*;

/// Is this a folder, or nothing yet? What is written below a link lands somewhere else.
pub(crate) fn real_folder(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(there) if !there.is_dir() => Err(io::Error::other(format!(
            "{} is not a folder",
            path.display()
        ))),
        other => other.map(drop),
    }
}

pub(crate) fn replace(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let done = staged(path, value)?.place();
    done.map_err(|e| format!("{name}: {e}"))
}
/// What will be in the place of `path`, on the disk already.
pub(super) fn staged(path: &Path, value: &impl Serialize) -> Result<Part, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    Part::write(path, &bytes).map_err(|e| format!("{name}: {e}"))
}
/// A new file beside the one that it replaces in one step, and only once all of it is on the disk: after a power cut there
/// is the old one or the new one, never half of one. Dropped before that, it is gone and the old one is there.
///
/// Waiting for the disk takes some hundredths of a second, so never do this with the game's turn.
pub(crate) struct Part {
    at: PathBuf,
    to: PathBuf,
    pub made: Made,
}
impl Part {
    pub fn write(to: &Path, bytes: &[u8]) -> io::Result<Self> {
        let name = to.file_name().unwrap_or_default().to_string_lossy();
        // Another copy of this program may be writing the same file.
        let at = to.with_file_name(format!("{name}.{}.part", std::process::id()));
        // One that was stopped may have left this name behind. Only the name goes, also when it is a link to something else.
        let _ = fs::remove_file(&at);
        let mut file = fs::File::create_new(&at)?;
        let mut part = Self {
            at,
            to: to.into(),
            made: Made::default(),
        };
        file.write_all(bytes)?;
        file.sync_all()?;
        part.made = Made::of(&file.metadata()?);
        Ok(part)
    }
    pub fn place(self) -> io::Result<()> {
        fs::rename(&self.at, &self.to)
    }
}
impl Drop for Part {
    /// On a full disk it would be in the way of the next one. One in its place has this name no more.
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.at);
    }
}
