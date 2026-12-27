//! The logical view follows the declared archive order. Per-VM search banks
//! are dynamic and deliberately not simulated by an inspection session.
use super::{CmvsArchive, Sources};
use shinki_emu_sdk::vfs::{self, Entry, Format, IndexedVfs, ReadOnlyVfs};
use std::{collections::BTreeMap, io, path::Path};

pub(crate) fn mount(root: &Path) -> io::Result<Box<dyn ReadOnlyVfs>> {
    let archive = crate::mount_cmvs(root, Path::new(crate::CMVS_PROFILE_FILE))
        .map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(Box::new(browse(archive, None)?))
}

pub(crate) fn mount_tree(tree: shinki_emu_abi::FileTreeV1) -> io::Result<Box<dyn ReadOnlyVfs>> {
    use std::{collections::BTreeSet, io::Read, path::PathBuf};
    // The browser session owns the read-only grant until all readers are dropped.
    let tree = unsafe { vfs::FileTreeVfs::new(tree)? };
    let mut file = tree.open(crate::CMVS_PROFILE_FILE)?;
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
            format!("logical/loose/{role}"),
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
