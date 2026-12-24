use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use relative_path::{RelativePath, RelativePathBuf};

#[derive(Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct SafePath(Arc<RelativePath>);

impl SafePath {
    #[must_use]
    pub fn from_relative_path(relative: &RelativePath) -> Option<SafePath> {
        for component in relative.components() {
            match component {
                relative_path::Component::CurDir => {},
                relative_path::Component::ParentDir => {
                    return None;
                },
                relative_path::Component::Normal(component) => {
                    let sanitized = sanitize_filename::is_sanitized_with_options(
                        component,
                        sanitize_filename::OptionsForCheck {
                            windows: true,
                            truncate: false,
                        },
                    );
                    if !sanitized {
                        return None;
                    }
                },
            }
        }
        Some(Self(Arc::from(relative.normalize())))
    }

    #[must_use]
    pub fn from_std_path(path: &Path) -> Option<SafePath> {
        let mut buf = RelativePathBuf::new();

        for component in path.components() {
            match component {
                std::path::Component::Prefix(_) => {
                    return None;
                },
                std::path::Component::RootDir => {
                    return None;
                },
                std::path::Component::CurDir => {},
                std::path::Component::ParentDir => {
                    if !buf.pop() {
                        return None;
                    }
                },
                std::path::Component::Normal(os_str) => {
                    buf.push(os_str.to_str()?);
                },
            }
        }

        Self::from_relative_path(buf.as_relative_path())
    }

    #[must_use]
    pub fn new(path: &str) -> Option<SafePath> {
        let trimmed = path.trim_ascii();
        if trimmed.is_empty() {
            return None;
        }
        Self::from_relative_path(RelativePath::new(trimmed))
    }

    #[must_use]
    pub fn join(&self, other: &SafePath) -> SafePath {
        Self::from_relative_path(&self.0.join(&other.0)).unwrap()
    }

    #[must_use]
    pub fn with_file_name(&self, sibling: &str) -> Option<SafePath> {
        Self::from_relative_path(&self.0.with_file_name(sibling))
    }

    #[must_use]
    pub fn to_path(&self, base: &Path) -> PathBuf {
        self.0.to_path(base)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    #[must_use]
    pub fn first_folder(&self) -> Option<&str> {
        let mut first = None;
        for component in self.0.components() {
            match component {
                relative_path::Component::Normal(component) => {
                    if first.is_some() {
                        return first;
                    }
                    first = Some(component);
                },
                _ => {},
            }
        }
        None
    }

    #[must_use]
    pub fn with_toggled_extension(&self, extension: &str) -> Self {
        if let Some(enabled) = self.with_stripped_extension(extension) {
            enabled
        } else {
            self.with_added_extension(extension)
        }
    }

    #[must_use]
    pub fn with_stripped_extension(&self, extension: &str) -> Option<Self> {
        assert!(!extension.contains('.'));
        if self.0.extension() != Some(extension) {
            return None;
        }
        Some(Self(Arc::from(self.0.with_extension(""))))
    }

    #[must_use]
    pub fn with_added_extension(&self, extension: &str) -> Self {
        assert!(!extension.contains('.'));
        let mut relative_path_buf = self.0.to_relative_path_buf();
        let Some(file_name) = relative_path_buf.file_name() else {
            return self.clone();
        };
        let new_file_name = format!("{}.{}", file_name, extension);
        relative_path_buf.set_file_name(new_file_name);
        Self::from_relative_path(&relative_path_buf).expect("can create relative path")
    }

    #[must_use]
    pub fn with_striped_prefix(&self, prefix: &str) -> Option<Self> {
        Some(Self(Arc::from(self.0.strip_prefix(prefix).ok()?)))
    }

    #[must_use]
    pub fn starts_with<P: AsRef<RelativePath>>(&self, base: P) -> bool {
        self.0.starts_with(base)
    }

    #[must_use]
    pub fn extension(&self) -> Option<&str> {
        self.0.extension()
    }

    // todo: we should stop using relative path and make it so safe path always has a filename!
    #[must_use]
    pub fn file_name(&self) -> Option<&str> {
        self.0.file_name()
    }
}

impl AsRef<RelativePath> for SafePath {
    fn as_ref(&self) -> &RelativePath {
        &self.0
    }
}
