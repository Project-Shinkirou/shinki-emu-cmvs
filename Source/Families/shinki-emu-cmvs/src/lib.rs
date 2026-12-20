//! CMVS formats, recovered VM, and core-owned native C ABI sessions.
mod archive;
#[cfg(not(target_arch = "wasm32"))]
mod audio;
mod profile;
pub use profile::{
    CMVS_PROFILE_FILE, CMVS_PROFILE_SCHEMA, CmvsArchiveFile, CmvsProfile, mount_cmvs,
};
mod cmvs_md5;
pub use archive::CmvsArchive;
pub mod cmv;
mod cpz;
mod jbp;
mod mgv;
mod pb;
mod ps2a;
#[cfg(not(target_arch = "wasm32"))]
mod scene;
mod scheme;
mod script;
#[cfg(not(target_arch = "wasm32"))]
pub use scene::{CmvsScene, CmvsTextureSlot};
pub(crate) mod system_save;
pub use cpz::*;
pub use mgv::*;
pub use pb::*;
pub use ps2a::*;
pub use scheme::*;
pub use system_save::*;

mod command;
mod vm;
pub use command::*;
pub use vm::*;

#[cfg(not(target_arch = "wasm32"))]
mod family;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
mod session;
#[cfg(not(target_arch = "wasm32"))]
pub use native::cmvs_query;

#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(all(target_arch = "wasm32", feature = "dynamic-plugin-export"))]
pub use web::shinki_emu_query;
#[cfg(target_arch = "wasm32")]
pub use web::{cmvs_query, shinki_cmvs_pcm};
