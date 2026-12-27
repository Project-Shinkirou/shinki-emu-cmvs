use super::*;

use std::{io, path::Path};

pub(super) trait ArchiveReader: Read + Seek {}
impl<T: Read + Seek> ArchiveReader for T {}

#[derive(Default, Clone, Copy)]
pub(super) struct Sources<'a>(pub Option<&'a shinki_emu_sdk::vfs::FileTreeVfs>);

impl Sources<'_> {
    pub(super) fn open(self, path: &Path) -> io::Result<Box<dyn ArchiveReader>> {
        match self.0 {
            Some(tree) => Ok(Box::new(
                tree.open(path.to_str().ok_or(io::ErrorKind::InvalidData)?)?,
            )),
            None => Ok(Box::new(File::open(path)?)),
        }
    }

    pub(super) fn stamp(self, path: &Path) -> Result<SourceStamp, CoreError> {
        let missing = || {
            invalid(
                "SHINKI_EMU_CMVS_ARCHIVE_SOURCE",
                "CMVS source is unavailable",
            )
        };
        if let Some(tree) = self.0 {
            let file = tree
                .open(path.to_str().ok_or_else(missing)?)
                .map_err(|_| missing())?;
            // FileTreeV1 provides session-scoped lengths but no modification times.
            return Ok(SourceStamp {
                byte_size: file.len(),
                modified: SystemTime::UNIX_EPOCH,
            });
        }
        source_stamp(&std::fs::metadata(path).map_err(|_| missing())?)
    }
}

pub(super) fn read_index(
    sources: Sources<'_>,
    path: &PathBuf,
    length: u64,
) -> Result<(CmvsCpzHeader, Vec<u8>), CoreError> {
    let mut source = sources.open(path).map_err(|_| {
        invalid(
            "SHINKI_EMU_CMVS_SOURCE_IO",
            "CMVS archive could not be opened",
        )
    })?;
    let mut raw_header = [0; 0x48];
    let header_size = length.min(raw_header.len() as u64) as usize;
    source
        .read_exact(&mut raw_header[..header_size])
        .map_err(|_| invalid("SHINKI_EMU_CMVS_SOURCE_IO", "CMVS header could not be read"))?;
    let header = parse_cpz_header(&raw_header[..header_size], length)?;
    let size = usize::try_from(header.index_size).map_err(|_| {
        invalid(
            "SHINKI_EMU_CMVS_CPZ_INDEX_SIZE",
            "CMVS index exceeds platform bounds",
        )
    })?;
    let mut index = vec![0; size];
    source
        .seek(SeekFrom::Start(header.index_offset))
        .map_err(|_| invalid("SHINKI_EMU_CMVS_SOURCE_IO", "CMVS index seek failed"))?;
    source.read_exact(&mut index).map_err(|_| {
        invalid(
            "SHINKI_EMU_CMVS_SOURCE_SHORT_READ",
            "CMVS index source was truncated",
        )
    })?;
    Ok((header, index))
}

pub(super) fn verify_archive_stamp(archive: &ArchiveFile) -> Result<(), CoreError> {
    let metadata = std::fs::metadata(&archive.path).map_err(|_| {
        invalid(
            "SHINKI_EMU_CMVS_SOURCE_CHANGED",
            "CMVS source is unavailable after mount",
        )
    })?;
    if source_stamp(&metadata)? != archive.source_stamp {
        return Err(invalid(
            "SHINKI_EMU_CMVS_SOURCE_CHANGED",
            "CMVS source metadata changed after mount",
        ));
    }
    Ok(())
}

pub(super) fn verify_loose_stamp(source: &LooseSource) -> Result<(), CoreError> {
    let metadata = std::fs::metadata(&source.path).map_err(|_| {
        invalid(
            "SHINKI_EMU_CMVS_SOURCE_CHANGED",
            "CMVS loose resource is unavailable after mount",
        )
    })?;
    if source_stamp(&metadata)? != source.source_stamp {
        return Err(invalid(
            "SHINKI_EMU_CMVS_SOURCE_CHANGED",
            "CMVS loose resource metadata changed after mount",
        ));
    }
    Ok(())
}

pub(super) fn source_stamp(metadata: &std::fs::Metadata) -> Result<SourceStamp, CoreError> {
    Ok(SourceStamp {
        byte_size: metadata.len(),
        modified: metadata.modified().map_err(|_| {
            invalid(
                "SHINKI_EMU_CMVS_SOURCE_METADATA",
                "CMVS source modification time is unavailable",
            )
        })?,
    })
}
