// SPDX-License-Identifier: MPL-2.0
//! Gives finished exports their final names without ever replacing a file.
use std::{
    fmt, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use tempfile::NamedTempFile;

/// What to do when the name of an export is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Existing {
    /// Stop with [`AlreadyExists`].
    Refuse,
    /// Add the first free number to the name.
    Number,
}

#[derive(Debug)]
pub(crate) struct AlreadyExists(pub PathBuf);

impl fmt::Display for AlreadyExists {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Output already exists: {}", self.0.display())
    }
}

impl std::error::Error for AlreadyExists {}

/// `photo.jpg` as `photo-2.jpg`.
pub(crate) fn numbered(path: &Path, number: u32) -> PathBuf {
    let mut name = path.file_stem().unwrap_or_default().to_owned();
    name.push(format!("-{number}"));
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }
    path.with_file_name(name)
}

/// Check for a taken name before spending time on an export. Publishing
/// checks again, as a file can appear while the export is running.
pub(crate) fn check_available(output: &Path, existing: Existing) -> Result<()> {
    if existing == Existing::Number {
        return Ok(());
    }
    // Unlike `try_exists`, this also finds symbolic links to missing files.
    match fs::symlink_metadata(output) {
        Ok(_) => Err(AlreadyExists(output.to_owned()).into()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => {
            Err(error).with_context(|| format!("Could not check for {}", output.display()))
        }
    }
}

/// Publish a complete temporary file and return the name it was given.
pub(crate) fn publish(temp: NamedTempFile, output: &Path, existing: Existing) -> Result<PathBuf> {
    let numbers = match existing {
        Existing::Refuse => 2..2,
        Existing::Number => 2..u32::MAX,
    };
    let names = numbers.map(|number| numbered(output, number));
    publish_first_free(temp, std::iter::once(output.to_owned()).chain(names))
}

/// Publish under the first name that is free. Each attempt fails if the name
/// is taken, even by a file created since the previous one.
pub(crate) fn publish_first_free(
    mut temp: NamedTempFile,
    names: impl IntoIterator<Item = PathBuf>,
) -> Result<PathBuf> {
    let mut taken = PathBuf::new();
    for output in names {
        match temp.persist_noclobber(&output) {
            Ok(_) => return Ok(output),
            Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
                temp = error.file;
                taken = output;
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Could not publish {}", output.display()));
            }
        }
    }
    Err(AlreadyExists(taken).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_go_before_the_extension() {
        for (path, expected) in [
            ("/exports/photo.jpg", "/exports/photo-2.jpg"),
            ("/exports/photo.edited.jpg", "/exports/photo.edited-2.jpg"),
            ("clip", "clip-2"),
        ] {
            assert_eq!(numbered(Path::new(path), 2), Path::new(expected));
        }
    }

    #[test]
    fn publishing_never_replaces_a_file() {
        let directory = tempfile::tempdir().unwrap();
        let temp = |content: &str| {
            let temp = NamedTempFile::new_in(directory.path()).unwrap();
            fs::write(temp.path(), content).unwrap();
            temp
        };
        let output = directory.path().join("photo.jpg");
        fs::write(&output, "original").unwrap();
        // A link to a missing file is taken too.
        let link = directory.path().join("photo-2.jpg");
        #[cfg(unix)]
        std::os::unix::fs::symlink("missing.jpg", &link).unwrap();
        #[cfg(not(unix))]
        fs::write(&link, "original").unwrap();

        for path in [&output, &link] {
            let checked = check_available(path, Existing::Refuse).unwrap_err();
            assert!(checked.is::<AlreadyExists>());
            let published = publish(temp("new"), path, Existing::Refuse).unwrap_err();
            assert!(published.is::<AlreadyExists>());
        }
        let published = publish(temp("new"), &output, Existing::Number).unwrap();
        assert_eq!(published, directory.path().join("photo-3.jpg"));
        assert_eq!(fs::read_to_string(&published).unwrap(), "new");
        assert_eq!(fs::read_to_string(&output).unwrap(), "original");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 3);
    }
}
