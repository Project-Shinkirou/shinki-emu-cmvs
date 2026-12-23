# CMVS browser integration

This build targets the Manager Worker with ABI v4 layout 2, FileTreeV1, AudioOutputV1 and optional FileCommitV1.
It requires a 48 kHz audio port with consumption feedback (Manager commit
`7af2ec8b041349b5e312a787e1b9104527b15956`). Manager 0.6.3 lacks that clock.
Register only under the reviewed browser-portable-v1 catalog variant. Manager 0.7.0 checks the 48 kHz AudioWorklet and file commit host. Shared memory is unnecessary.

## Execution

Native and Web open `CmvsSession::new_with_audio` and share the PS2A interpreter, native
input translation, scene construction, image and text handling, mixer, MGV1 timeline
and CSV2 slots. Native keeps the GPU target, owner and audio threads. Web calls advance
from the cooperative pump in `src/web.rs`, uses Roukaku HeadlessRenderer for CPU frames,
and runs command intake and bounded PCM mixing on that Worker. CoreKit owns the host
protocol and playback counters. The Worker reads Theora packets through ogg and
oxideav-theora on one thread. The existing audio decoder handles Vorbis.

The Web entry is a loose `start.ps3` in the authorized directory. The native
resource resolver and CmvsArchive stat/read_range use FileTreeV1 directory metadata
and direct 256 KiB reads. Decoders requesting a whole resource still receive it
(up to 64 MiB per request). Only configuration and the mutable save overlay are staged
in private MEMFS. Directory metadata is bounded to 65536 entries and 4 MiB of names per
directory. CPZ is rejected. The native archive-order tests use prepared index entries.
They establish no standalone plain archive format. No protected game testing.
The video stream limit is 32 MiB and the coded image budget is 2048 × 2048 pixels.
The save overlay supports up to 1024 flat files and 128 MiB on flush. Slot saves
and title or metadata edits suspend script dispatch while the Worker polls FileCommitV1.
Only success allows the next instruction, most-recent-slot update or dependent record.
A missing service or rejected receipt fails the slot operation and ends the session.
Closing abandons the observation. An already dispatched write may still settle.
Other files use the existing pause/close FileTreeV1 queue without persistence receipts.
There is no atomic multi-file transaction or guarantee of recovery after a crash.
CPU effects parity, sustained performance,
whole-game compatibility and native-to-browser slot interchange remain unverified.

## Reproduce on a private checkout

Use sibling CoreKit at `c727bf162d479431254d859184dfad5d27778a6a`, the pinned
RoukakuEngine dependency, Rust wasm32-unknown-emscripten, an activated Emscripten SDK,
FFmpeg with libtheora and libvorbis, Python Playwright and Chrome. Copy the Manager
candidate static root into a private sibling directory named preview011. The script
writes its test catalog and ZIP there. Supply paths to the Manager source checkout
and the metadata tools checkout (tested with `a8f118debffe272e239f2785c758463a67298aeb`).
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
The commit probe delays the first receipt and verifies that the second slot is
submitted only after it. Negative probes reject the receipt, close while pending, or
omit the service. A separate Manager player run persists both slots and reopens storage.
Two real audio player runs independently sample the Manager AudioWorklet with an AnalyserNode
and check started and closed events. No commercial game files are needed.
