use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub struct OrdoError {
    pub code: i32,
    pub message: String,
}

impl OrdoError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

impl fmt::Display for OrdoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

pub struct OrdoPaths {
    pub state_dir: PathBuf,
    pub root: PathBuf,
}

impl OrdoPaths {
    pub fn new(state_dir: &Path) -> Self {
        Self { state_dir: state_dir.to_path_buf(), root: state_dir.join("ordo") }
    }

    pub fn registry(&self) -> PathBuf {
        self.root.join("registry.json")
    }

    pub fn briefs(&self) -> PathBuf {
        self.root.join("briefs")
    }

    pub fn out(&self) -> PathBuf {
        self.root.join("out")
    }

    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn pending(&self) -> PathBuf {
        self.root.join("pending")
    }

    pub fn cache(&self) -> PathBuf {
        self.root.join("verify-cache.json")
    }

    pub fn ensure(&self) -> Result<(), OrdoError> {
        for dir in [&self.root, &self.briefs(), &self.out(), &self.logs(), &self.pending()] {
            fs::create_dir_all(dir).map_err(|e| OrdoError::new(1, format!("cannot create {}: {}", dir.display(), e)))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.root, fs::Permissions::from_mode(0o700));
        }
        Ok(())
    }
}

static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn iso() -> String {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis().to_string()
}

pub fn unique_tag() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{}-{}", std::process::id(), nanos, seq)
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<(), OrdoError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| OrdoError::new(1, format!("cannot create {}: {}", parent.display(), e)))?;
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp-{}-{}-{}", std::process::id(), iso(), seq));
    let mut file = fs::File::create(&tmp).map_err(|e| OrdoError::new(1, format!("cannot write {}: {}", tmp.display(), e)))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    file.write_all(data).map_err(|e| OrdoError::new(1, format!("cannot write {}: {}", tmp.display(), e)))?;
    file.flush().map_err(|e| OrdoError::new(1, format!("cannot flush {}: {}", tmp.display(), e)))?;
    file.sync_all().map_err(|e| OrdoError::new(1, format!("cannot sync {}: {}", tmp.display(), e)))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        OrdoError::new(1, format!("cannot rename to {}: {}", path.display(), e))
    })?;
    Ok(())
}

pub fn read_stdin() -> Result<String, OrdoError> {
    use std::io::Read;
    let mut body = String::new();
    std::io::stdin().read_to_string(&mut body)
        .map_err(|e| OrdoError::new(2, format!("cannot read stdin: {}", e)))?;
    if body.trim().is_empty() {
        return Err(OrdoError::new(2, "refusing: empty body on stdin; nothing written"));
    }
    Ok(body)
}
