//! The logical view follows the declared archive order. Per-VM search banks
//! are dynamic and deliberately not simulated by an inspection session.
use super::{CmvsArchive, Sources};
use shinki_emu_sdk::vfs::{self, Entry, Format, IndexedVfs, ReadOnlyVfs};
use std::{collections::BTreeMap, io, path::Path};

pub(crate) fn mount(root: &Path) -> io::Result<Box<dyn ReadOnlyVfs>> {
    if !root.join(crate::CMVS_PROFILE_FILE).try_exists()? {
        let directory = vfs::DirectoryVfs::new(root)?;
        return loose(directory.entries()?, Some(root), None);
    }
    let archive = crate::mount_cmvs(root, Path::new(crate::CMVS_PROFILE_FILE))
        .map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(Box::new(browse(archive, None)?))
}

pub(crate) fn mount_tree(tree: shinki_emu_abi::FileTreeV1) -> io::Result<Box<dyn ReadOnlyVfs>> {
    use std::{collections::BTreeSet, io::Read, path::PathBuf};
    // The browser session owns the read-only grant until all readers are dropped.
    let tree = unsafe { vfs::FileTreeVfs::new(tree)? };
    let mut file = match tree.open(crate::CMVS_PROFILE_FILE) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return loose(tree.entries()?, None, Some(tree));
        }
        Err(error) => return Err(error),
    };
    if file.len() > 1024 * 1024 {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let mut bytes = vec![0; file.len() as usize];
    file.read_exact(&mut bytes)?;
    let profile: crate::CmvsProfile =
        serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData)?;
    profile.validate().map_err(|_| io::ErrorKind::InvalidData)?;
    let mut paths = BTreeSet::new();
    let mut bind = |(role, path): (String, String)| -> io::Result<_> {
        if !vfs::valid_path(&path) || !paths.insert(path.clone()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok((role, PathBuf::from(path)))
    };
    let archives = profile
        .archives
        .into_iter()
        .map(|item| (item.role, item.path))
        .map(&mut bind)
        .collect::<io::Result<_>>()?;
    let loose = profile
        .loose_files
        .into_iter()
        .map(bind)
        .collect::<io::Result<_>>()?;
    let archive = CmvsArchive::mount_from(
        "cmvs:/".into(),
        archives,
        loose,
        profile.scheme,
        Sources(Some(&tree)),
    )
    .map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(Box::new(browse(archive, Some(tree))?))
}

/// A standalone PS2A directory has no CPZ scheme. Never treat a partial
/// archive installation or a broken profile as a loose game.
fn loose(
    entries: Vec<Entry>,
    root: Option<&Path>,
    tree: Option<vfs::FileTreeVfs>,
) -> io::Result<Box<dyn ReadOnlyVfs>> {
    let sources = Sources(tree.as_ref());
    let mut loose = BTreeMap::new();
    for entry in entries {
        let path = entry.path;
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".cpz") {
            return Err(io::ErrorKind::NotFound.into());
        }
        if lower.starts_with("save/")
            || lower.starts_with('.')
            || !matches!(
                lower.rsplit_once('.').map(|(_, ext)| ext),
                Some("ps3" | "pb2" | "pb3" | "wav" | "ogg" | "mgv" | "cmv" | "png" | "bmp")
            ) && lower != "cmvs.cfg"
        {
            continue;
        }
        let physical = match root {
            Some(root) => shinki_emu_sdk::resolve_game_file(root, &path)
                .map_err(|_| io::ErrorKind::InvalidData)?,
            None => path.clone().into(),
        };
        let stamp = sources
            .stamp(&physical)
            .map_err(|_| io::ErrorKind::InvalidData)?;
        loose.insert(
            path,
            super::LooseSource {
                path: physical,
                byte_size: stamp.byte_size,
                source_stamp: stamp,
            },
        );
    }
    let archive = CmvsArchive {
        prefix: "cmvs:/".into(),
        game_root: None,
        archives: Vec::new(),
        entries: BTreeMap::new(),
        loose,
        scheme: None,
        ephemeral_entry: std::sync::Mutex::new(None),
    };
    let start = archive
        .loose
        .get("start.ps3")
        .ok_or(io::ErrorKind::NotFound)?;
    if start.byte_size > 64 * 1024 * 1024 {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let bytes = archive
        .read_loose_from(start, 0, start.byte_size, sources)
        .map_err(|_| io::ErrorKind::InvalidData)?;
    crate::parse_ps2a(&bytes).map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(Box::new(browse(archive, tree)?))
}

fn is_pb(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pb3") || ext.eq_ignore_ascii_case("pb2"))
}

fn browse(archive: CmvsArchive, tree: Option<vfs::FileTreeVfs>) -> io::Result<impl ReadOnlyVfs> {
    let mut entries = Vec::new();
    let mut sources = Vec::new();
    let mut logical = BTreeMap::new();
    let mut files = Vec::with_capacity(archive.archives.len());
    for source in &archive.archives {
        // Keep configured subdirectories to disambiguate equal archive names.
        // Absolute filesystem paths must never cross the browsing ABI.
        let file = if source.path.is_absolute() {
            archive
                .game_root
                .as_ref()
                .and_then(|root| source.path.strip_prefix(root).ok())
                .or_else(|| source.path.file_name().map(Path::new))
        } else {
            Some(source.path.as_path())
        }
        .and_then(Path::to_str)
        .ok_or(io::ErrorKind::InvalidData)?
        .replace('\\', "/");
        files.push(file);
    }
    for item in archive.entries.values() {
        let file = &files[item.archive];
        let relative = &item.descriptor.relative_path;
        let size = item.descriptor.stored_size;
        let key = (item.archive, item.ordinal);
        let winner = logical
            .entry(relative.to_ascii_lowercase())
            .or_insert((key, relative, &item.uri, size));
        if key < winner.0 {
            *winner = (key, relative, &item.uri, size);
        }
        let path = format!("archive/{file}/{relative}");
        sources.push((path, item.uri.clone(), size));
    }
    for (_, relative, uri, size) in logical.into_values() {
        sources.push((format!("logical/{relative}"), uri.clone(), size));
    }
    for (role, source) in &archive.loose {
        sources.push((
            if archive.archives.is_empty() {
                format!("logical/{role}")
            } else {
                format!("logical/loose/{role}")
            },
            format!("{}loose/{role}", archive.prefix),
            source.byte_size,
        ));
    }
    let mut uris = Vec::with_capacity(sources.len());
    for (path, uri, size) in sources {
        let formats = if is_pb(&path) {
            vec![Format::Png]
        } else {
            vfs::formats_for(&path)
        };
        entries.push(Entry {
            id: entries.len() as u64 + 1,
            path,
            size,
            formats,
        });
        uris.push((uri, size));
    }
    Ok(IndexedVfs::new(entries, move |id, format| {
        let index = id.checked_sub(1).ok_or(io::ErrorKind::InvalidInput)?;
        let (uri, size) = uris.get(index as usize).ok_or(io::ErrorKind::NotFound)?;
        if *size > vfs::MAX_RESOURCE_BYTES as u64 {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        if format == Format::Png && is_pb(uri) {
            let image = archive
                .decode_pb_from(uri, Sources(tree.as_ref()))
                .map_err(|_| io::ErrorKind::InvalidData)?;
            return vfs::png(image.width(), image.height(), image.as_raw());
        }
        let bytes = archive
            .resource_from(uri, Sources(tree.as_ref()))
            .map_err(|_| io::ErrorKind::InvalidData)?;
        match format {
            Format::Raw => Ok(bytes.to_vec()),
            other => vfs::convert(other, &bytes),
        }
    }))
}

#[test]
fn browser_reads_both_views_from_the_runtime_cache() {
    let (_root, archive) = super::cache_tests::fixture();
    let browser = browse(archive, None).unwrap();
    let entries = browser.entries().unwrap();
    assert_eq!(entries[0].path, "archive/archive.cpz/test.bin");
    assert_eq!(entries[1].path, "logical/test.bin");
    for entry in entries {
        let mut dst = [0; 5];
        assert_eq!(browser.read(entry.id, Format::Raw, 8, &mut dst).unwrap(), 5);
        assert_eq!(&dst, b"bytes");
    }
}

#[test]
fn loose_browser_requires_a_script_and_excludes_saves_and_partial_cpz_games() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::create_dir(root.join("save")).unwrap();
    std::fs::write(root.join("save/slot.png"), b"private").unwrap();
    assert!(mount(root).is_err());
    // Minimal PS2A with one literal byte and no names, metadata or strings.
    let mut bytes = [0; 50];
    bytes[..4].copy_from_slice(crate::PS2A_MAGIC);
    bytes[4] = 48;
    bytes[0x14] = 1;
    bytes[0x24] = 2;
    bytes[0x28] = 1;
    bytes[48..].copy_from_slice(&[0x7e, 0x7c]);
    std::fs::write(root.join("start.ps3"), bytes).unwrap();
    let browser = mount(root).unwrap();
    let entries = browser.entries().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path, "logical/start.ps3");
    let mut magic = [0; 4];
    browser
        .read(entries[0].id, Format::Raw, 0, &mut magic)
        .unwrap();
    assert_eq!(&magic, crate::PS2A_MAGIC);
    std::fs::write(root.join("missing-profile.cpz"), b"CPZ5").unwrap();
    assert!(mount(root).is_err());
}
