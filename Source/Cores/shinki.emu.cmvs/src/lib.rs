pub use shinki_emu_cmvs::cmvs_query;

#[cfg(target_arch = "wasm32")]
pub use shinki_emu_cmvs::{shinki_cmvs_pcm, shinki_emu_query};
