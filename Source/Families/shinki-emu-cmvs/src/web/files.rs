//! Materialize only requested loose files for the path-based CMVS readers.
//! This is the private Emscripten filesystem of a single Worker instance.
use super::*;
use std::{cell::Cell, collections::BTreeMap, fs, path::Path};
const LIMIT: u64 = 64 << 20;
const ROOT: &str = "/game";
thread_local! {
 static TREE:Cell<Option<abi::FileTreeV1>>=const{Cell::new(None)};
 static RESIDENT:Cell<u64>=const{Cell::new(0)};
}

fn checked(rc: abi::Status) -> Result<(), Failure> {
    if rc == abi::OK {
        Ok(())
    } else {
        Err(invalid(rc))
    }
}
fn io(e: std::io::Error) -> Failure {
    Failure::new(abi::CORE_ERROR, "CMVS_WEB_IO", e.to_string())
}

pub(super) struct Mount {
    tree: abi::FileTreeV1,
    previous: BTreeMap<String, Vec<u8>>,
}
impl Drop for Mount {
    fn drop(&mut self) {
        TREE.set(None);
        RESIDENT.set(0);
        // Only this mount owns this private directory. Never follow host paths.
        let _ = fs::remove_dir_all(ROOT);
    }
}
impl Mount {
    pub(super) fn open(tree: abi::FileTreeV1) -> Result<Self, Failure> {
        if TREE.get().is_some() {
            return Err(bad());
        }
        fs::create_dir(ROOT).map_err(io)?;
        let mut mount = Self {
            tree,
            previous: BTreeMap::new(),
        };
        TREE.set(Some(tree));
        for name in ["cmvs.cfg", "initial.cfg", ".shinki/cmvs/registry.json"] {
            stage(name)?;
        }
        fs::create_dir("/game/save").map_err(io)?;
        for i in 0..=1024 {
            let mut name = [0u8; 256];
            let (mut len, mut bytes, mut kind) = (0, 0, 0);
            let rc = unsafe {
                tree.entry.ok_or_else(bad)?(
                    tree.context,
                    abi::Bytes::from_static(b"save"),
                    i,
                    name.as_mut_ptr(),
                    name.len(),
                    &mut len,
                    &mut bytes,
                    &mut kind,
                )
            };
            if rc == abi::NO_MATCH {
                break;
            }
            checked(rc)?;
            if i == 1024 || kind != 1 || len > name.len() || bytes > LIMIT {
                return Err(bad());
            }
            let name = std::str::from_utf8(&name[..len]).map_err(|_| bad())?;
            if name.contains(['/', '\\']) {
                return Err(bad());
            }
            let relative = format!("save/{name}");
            stage(&relative)?;
            mount.previous.insert(
                relative.clone(),
                fs::read(Path::new(ROOT).join(relative)).map_err(io)?,
            );
        }
        Ok(mount)
    }
    pub(super) fn flush(&mut self) -> Result<(), Failure> {
        let tree = self.tree;
        let mut current = BTreeMap::new();
        let mut total = 0;
        for entry in fs::read_dir("/game/save").map_err(io)? {
            let entry = entry.map_err(io)?;
            let meta = entry.metadata().map_err(io)?;
            total += meta.len();
            if !meta.is_file() || meta.len() > LIMIT || total > 2 * LIMIT || current.len() >= 1024 {
                return Err(bad());
            }
            let name = format!("save/{}", entry.file_name().to_str().ok_or_else(bad)?);
            current.insert(name, fs::read(entry.path()).map_err(io)?);
        }
        for (path, bytes) in &current {
            if self.previous.get(path) != Some(bytes) {
                checked(unsafe {
                    tree.write.ok_or_else(bad)?(
                        tree.context,
                        abi::Bytes::new(path.as_bytes()),
                        abi::Bytes::new(bytes),
                    )
                })?;
            }
        }
        for path in self.previous.keys().filter(|p| !current.contains_key(*p)) {
            checked(unsafe {
                tree.remove.ok_or_else(bad)?(tree.context, abi::Bytes::new(path.as_bytes()))
            })?;
        }
        checked(unsafe { tree.flush.ok_or_else(bad)?(tree.context) })?;
        self.previous = current;
        Ok(())
    }
}

pub(crate) fn stage(name: &str) -> Result<(), Failure> {
    if name.contains(['\\', ':', '\0'])
        || name.split('/').any(|c| matches!(c, "" | "." | ".."))
        || name.to_ascii_lowercase().ends_with(".cpz")
    {
        return Err(bad());
    }
    let path = Path::new(ROOT).join(name);
    if path.is_file() {
        return Ok(());
    }
    let tree = TREE.get().ok_or_else(bad)?;
    let mut buf = vec![0; 256 << 10];
    let mut offset = 0;
    // A failed range request must not turn into a successful partial cache hit.
    struct Pending<'a> {
        path: &'a Path,
        file: Option<fs::File>,
        written: u64,
    }
    impl Drop for Pending<'_> {
        fn drop(&mut self) {
            if let Some(file) = self.file.take() {
                drop(file);
                if fs::remove_file(self.path).is_ok() {
                    RESIDENT.set(RESIDENT.get() - self.written);
                }
            }
        }
    }
    let mut pending = Pending {
        path: &path,
        file: None,
        written: 0,
    };
    loop {
        let mut n = 0;
        let status = unsafe {
            tree.read_at.ok_or_else(bad)?(
                tree.context,
                abi::Bytes::new(name.as_bytes()),
                offset,
                buf.as_mut_ptr(),
                buf.len(),
                &mut n,
            )
        };
        if status == abi::NO_MATCH && offset == 0 {
            return Ok(());
        }
        checked(status)?;
        if n > buf.len() || offset + n as u64 > LIMIT || RESIDENT.get() + n as u64 > 4 * LIMIT {
            return Err(bad());
        }
        if pending.file.is_none() {
            fs::create_dir_all(path.parent().ok_or_else(bad)?).map_err(io)?;
            pending.file = Some(fs::File::create_new(&path).map_err(io)?);
        }
        if n == 0 {
            drop(pending.file.take());
            break;
        }
        use std::io::Write;
        pending
            .file
            .as_mut()
            .unwrap()
            .write_all(&buf[..n])
            .map_err(io)?;
        offset += n as u64;
        pending.written = offset;
        RESIDENT.set(RESIDENT.get() + n as u64);
    }
    Ok(())
}
