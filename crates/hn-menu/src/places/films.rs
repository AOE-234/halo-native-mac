//! The saved films in the private folder, each with a name that says when it was made.
use super::*;

/// A saved film of one game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Film {
    pub game: String,
    pub name: String,
    pub file: PathBuf,
}

pub(super) fn films_in(
    folder: &Path,
    game: &str,
    depth: usize,
    found: &mut Vec<(SystemTime, Film)>,
) {
    for item in entries(folder) {
        let path = item.path();
        // Links are neither: a film may not lead out of the private folder.
        let Ok(meta) = item.metadata() else { continue };
        if meta.is_dir() && depth > 0 {
            films_in(&path, game, depth - 1, found);
        } else if meta.is_file()
            && meta.len() > 0
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("film"))
        {
            let when = written(&meta);
            let film = Film {
                game: game.into(),
                name: format!("Film · {}", date(when)),
                file: path,
            };
            found.push((when, film));
        }
    }
}
