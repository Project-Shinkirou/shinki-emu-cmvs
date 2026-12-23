# CMVS browser integration candidate

This build targets the Manager Worker with ABI v4 layout 2, FileTreeV1 and AudioOutputV1.
It requires a 48 kHz audio port with consumption feedback (Manager commit
`13e13bb11a370c15e759c7e6aee0a2be8c4056dd`). Manager 0.6.3 lacks that clock.
The candidate descriptor is for local testing only. Release packaging and publication remain separate.

## Execution

Native and Web open `CmvsSession::new_with_audio` and share the PS2A interpreter, native
input translation, scene construction, image and text handling, mixer, MGV1 timeline
and CSV2 slots. Native keeps the GPU target, owner and audio threads. Web calls advance
from the cooperative pump in `src/web.rs`, uses Roukaku HeadlessRenderer for CPU frames,
and runs command intake and bounded PCM mixing on that Worker. CoreKit owns the host
protocol and playback counters. The Worker reads Theora packets through ogg and
oxideav-theora on one thread. The existing audio decoder handles Vorbis.

The Web entry is a loose `start.ps3` in the authorized directory. Files are staged into
private MEMFS on demand in 256 KiB reads, up to 64 MiB per file and 256 MiB total.
A requested file is materialized in full. No archive support or protected game testing.
The video stream limit is 32 MiB and the coded image budget is 2048 × 2048 pixels.
The save overlay supports up to 1024 flat files and 128 MiB on flush. Pause and
close publish changes through FileTreeV1. Crash recovery and atomic multi-file commits
require a host contract beyond per-file writes. CPU effects parity, sustained performance,
whole-game compatibility and native-to-browser slot interchange remain unverified.

## Reproduce on a private checkout

Use sibling CoreKit at `96aa17b2126d573e15929d0a2b1add17d566d0c5`, the pinned
RoukakuEngine dependency, Rust wasm32-unknown-emscripten, an activated Emscripten SDK,
FFmpeg with libtheora and libvorbis, Python Playwright and Chrome. Copy the Manager
candidate static root into a private sibling directory named preview. The script
writes its test catalog and ZIP there. Supply paths to the Manager source checkout
and the metadata tools checkout (tested with `98864179ea0c227ad110d95606055facc3988dc5`).
From the CMVS root in PowerShell run

```powershell
$env:CARGO_BUILD_JOBS = '2'
$env:EMCC_CORES = '2'
$env:CMVS_TEST_OUTPUT = Join-Path (Split-Path (Get-Location)) 'fixtures'
cargo test --locked -p shinki-emu-cmvs --lib -- portable_program native::negotiated_v4_tables_are_versioned native::tests::queued_input_drives_real_session_and_cpu_lease_survives_joined_close session::audio::tests:: session::movie::tests:: session::native_slot::tests::gpu_native_file_selects_its_own_program_and_media_across_fresh_session scene::native_save_channels::tests::native_text scene::native_save_channels::tests::hardware_native_channel_restore_reopens_atlas_and_text_font_owners --include-ignored --test-threads=1
python web/build.py
python -B -X utf8 web/manager-smoke.py $ManagerSource $MetadataSource
```

Native tests include GPU cases. The Rust fixture writer emits synthetic PS2A and PB3
data. The harness builds WAV and MGV1 media and packages a local v3 catalog, then
installs via Manager on localhost port 18867. The Worker probes verify image color,
text raster variation, nonzero PCM, changing movie pixels and CSV2 slot 987. A second
Worker waits on blue until input releases command 339 and restores red via command
693 and fade completion. The raw probes use controlled consumption receipts.
Two real player runs independently sample the Manager AudioWorklet with an AnalyserNode
and check started and closed events. No commercial game files are needed.
