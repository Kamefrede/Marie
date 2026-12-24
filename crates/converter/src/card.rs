//! Finds a Vita's memory card among the PC's drives, as `VitaShell`'s USB connection shows it: `ux0:` as a drive.

use std::path::{Path, PathBuf};

/// The drives that are a Vita's memory card: drive letters on Windows, and what is mounted under `/media/$USER`,
/// `/run/media/$USER` and `/mnt` elsewhere.
#[must_use]
pub fn mounted() -> Vec<PathBuf> {
    among(drives())
}

/// The folders of `roots` that are a Vita's memory card.
pub fn among(roots: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    roots.into_iter().filter(|root| is_card(root)).collect()
}

/// Whether `root` holds an installed Vita program, `app/<title id>/sce_sys/param.sfo`. Every card that can run Marie
/// has one: `VitaShell`, which connects it, is one itself.
fn is_card(root: &Path) -> bool {
    children(&root.join("app"))
        .iter()
        .any(|app| app.join("sce_sys/param.sfo").is_file())
}

#[cfg(windows)]
fn drives() -> Vec<PathBuf> {
    (b'A'..=b'Z')
        .map(|letter| PathBuf::from(format!("{}:\\", char::from(letter))))
        .collect()
}

#[cfg(not(windows))]
fn drives() -> Vec<PathBuf> {
    let mut parents = vec![PathBuf::from("/mnt")];
    if let Some(user) = std::env::var_os("USER") {
        parents.push(Path::new("/media").join(&user));
        parents.push(Path::new("/run/media").join(&user));
    }
    parents.iter().flat_map(|parent| children(parent)).collect()
}

fn children(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn only_a_drive_with_an_installed_vita_program_is_a_card() {
        let drives =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-scratch/converter-card");
        let _ = std::fs::remove_dir_all(&drives);
        let [card, stick, missing] = ["card", "stick", "missing"].map(|name| drives.join(name));
        std::fs::create_dir_all(card.join("app/VITASHELL/sce_sys")).unwrap();
        std::fs::write(card.join("app/VITASHELL/sce_sys/param.sfo"), []).unwrap();
        std::fs::create_dir_all(stick.join("app/notes")).unwrap();
        assert_eq!(super::among([stick, card.clone(), missing]), [card]);
    }
}
