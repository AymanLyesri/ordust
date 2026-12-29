use std::path::{Path, PathBuf};

pub fn absolute(path: &str) -> String {
    let p = Path::new(path);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(p)
    }
    .to_string_lossy()
    .into_owned()
}
