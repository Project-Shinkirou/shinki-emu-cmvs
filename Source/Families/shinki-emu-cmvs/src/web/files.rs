//! Materialize only requested loose files for the path-based CMVS readers.
//! This is the private Emscripten filesystem of a single Worker instance.
use super::*;
use std::{cell::Cell, collections::BTreeMap, fs, path::Path};
const LIMIT: u64 = 64 << 20;
const ROOT: &str = "/game";
thread_local! {
 static INDEX:std::cell::RefCell<BTreeMap<String,BTreeMap<String,u64>>>=const{std::cell::RefCell::new(BTreeMap::new())};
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
    commit: Option<abi::FileCommitV1>,
    id: u32,
    pending: Option<(String, Vec<u8>)>,
    previous: BTreeMap<String, Vec<u8>>,
}
impl Drop for Mount {
    fn drop(&mut self) {
        INDEX.with_borrow_mut(|i| i.clear());
        TREE.set(None);
        RESIDENT.set(0);
        // Only this mount owns this private directory. Never follow host paths.
        let _ = fs::remove_dir_all(ROOT);
    }
}
impl Mount {
    pub(super) fn open(
        tree: abi::FileTreeV1,
        commit: Option<abi::FileCommitV1>,
    ) -> Result<Self, Failure> {
        if TREE.get().is_some() {
            return Err(bad());
        }
        fs::create_dir(ROOT).map_err(io)?;
        let mut mount = Self {
            tree,
            commit,
            id: 0,
            pending: None,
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
    // A queued write cannot authorize a script continuation. Keep the
    // old snapshot until the Manager storage transaction settles.
    pub(super) fn submit(&mut self, slot: u32) -> Result<(), Failure> {
        let service = self.commit.ok_or_else(|| {
            Failure::new(
                abi::UNSUPPORTED,
                "CMVS_SAVE_RECEIPT",
                "file_commit v1 required for slot writes",
            )
        })?;
        let path = format!("save/{}", crate::system_save::slot::slot_file_name(slot));
        let bytes = fs::read(Path::new(ROOT).join(&path)).map_err(io)?;
        if self.pending.is_some() || bytes.len() as u64 > LIMIT {
            return Err(bad());
        }
        self.id = self.id.checked_add(1).ok_or_else(bad)?;
        checked(unsafe {
            service.submit.ok_or_else(bad)?(
                service.context,
                self.id,
                abi::Bytes::new(path.as_bytes()),
                abi::Bytes::new(&bytes),
            )
        })?;
        self.pending = Some((path, bytes));
        Ok(())
    }
    pub(super) fn poll(&mut self) -> Result<Option<usize>, Failure> {
        let service = self.commit.ok_or_else(bad)?;
        let status = unsafe { service.poll.ok_or_else(bad)?(service.context, self.id) };
        if status == abi::PENDING {
            return Ok(None);
        }
        let (path, bytes) = self.pending.take().ok_or_else(bad)?;
        if status != abi::OK {
            return Err(Failure::new(
                status,
                "CMVS_SAVE_RECEIPT",
                "slot persistence not confirmed",
            ));
        }
        let len = bytes.len();
        self.previous.insert(path, bytes);
        Ok(Some(len))
    }
    pub(super) fn abandon(&mut self) {
        if self.pending.is_some()
            && let Some(service) = self.commit
        {
            if let Some(cancel) = service.cancel {
                unsafe {
                    cancel(service.context, self.id);
                }
            }
            // A dispatched request may still settle after close. No VM
            // continuation and no fallback write in either case.
            let _ = self.poll();
        }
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

// Immutable loose resources use the same URI and range contract as native.
// Cache directory metadata only. Keep configuration and mutable save files
// in the private filesystem for path-based native readers.
pub(crate) fn size(name: &str) -> Result<Option<u64>, Failure> {
    let (dir, leaf) = name.rsplit_once('/').unwrap_or(("", name));
    if name.to_ascii_lowercase().ends_with(".cpz")
        || name.contains(['\\', ':', '\0'])
        || name.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(bad());
    }
    let tree = TREE.get().ok_or_else(bad)?;
    INDEX.with_borrow_mut(|index| {
        let key = dir.to_lowercase();
        if !index.contains_key(&key) {
            if index.len() >= 128 {
                index.clear();
            }
            let mut names = BTreeMap::new();
            let mut buf = [0u8; 4096];
            let mut budget = 0;
            for n in 0..=65536 {
                let (mut len, mut bytes, mut kind) = (0, 0, 0);
                let status = unsafe {
                    tree.entry.ok_or_else(bad)?(
                        tree.context,
                        abi::Bytes::new(dir.as_bytes()),
                        n,
                        buf.as_mut_ptr(),
                        buf.len(),
                        &mut len,
                        &mut bytes,
                        &mut kind,
                    )
                };
                if status == abi::NO_MATCH {
                    break;
                }
                checked(status)?;
                if n == 65536 || len > buf.len() {
                    return Err(bad());
                }
                budget += len;
                if budget > 4 << 20 {
                    return Err(bad());
                }
                if kind == 1 {
                    let entry = std::str::from_utf8(&buf[..len]).map_err(|_| bad())?;
                    names.insert(entry.to_lowercase(), bytes);
                }
            }
            if index.values().map(|m| m.len()).sum::<usize>() + names.len() > 65536 {
                index.clear();
            }
            index.insert(key.clone(), names);
        }
        Ok(index[&key].get(&leaf.to_lowercase()).copied())
    })
}
pub(crate) fn range(name: &str, offset: u64, length: u64) -> Result<Vec<u8>, Failure> {
    let size = size(name)?.ok_or_else(bad)?;
    if length > LIMIT || offset.checked_add(length).is_none_or(|end| end > size) {
        return Err(bad());
    }
    let tree = TREE.get().ok_or_else(bad)?;
    let mut bytes = vec![0; length as usize];
    let mut cursor = offset;
    for chunk in bytes.chunks_mut(256 << 10) {
        let mut n = 0;
        checked(unsafe {
            tree.read_at.ok_or_else(bad)?(
                tree.context,
                abi::Bytes::new(name.as_bytes()),
                cursor,
                chunk.as_mut_ptr(),
                chunk.len(),
                &mut n,
            )
        })?;
        if n != chunk.len() {
            return Err(bad());
        }
        cursor += n as u64;
    }
    Ok(bytes)
}
