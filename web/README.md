# CMVS browser integration fixture

This local ABI v4 baseline exercises the family VM on unprotected raw
instructions. It does not open commercial titles or native containers.
It runs in one Manager Worker using CoreKit browser bindings and the
cooperative pump, SDK texture decoding, CPU leases and audio decoding.
The Windows implementation retains its normal GPU, audio and video paths.

Select a folder containing start.raw, numbered PNGs and tone.wav.
The smoke test generates these inputs directly. No game data is needed.
Each instruction is an eight-byte little-endian 0x0440, width 4, u32 value.
The real VM pushes the value. The fixture host displays <value>.png on
the first step and advances once per input batch. This mapping, the
one-shot 48 kHz WAV and save/position.bin are fixture conventions.
There is no native scene compositor, general script playback, movie,
archive mounting or native save compatibility on Web. A checkpoint
contains the current instruction offset and raw stream, with replay
limited to 1024 pushes. All frames must have the same size.

Local verification used sibling checkouts of CoreKit at
332a2e9ebc301efdc3a667819fbf932cdf5b5083 and RoukakuEngine at
923b3e243e94b7df53140fd095452ce1c83521b3 with a temporary Cargo
dependency overlay. The original remote dependency is untested.
Run python web/build.py in the patched checkout with Rust targeting
wasm32-unknown-emscripten and Emscripten 6.0.6. Package web/web.json
and web/out using Manager Platforms/Web/web.py package_core and
write_feed. Run python web/manager-smoke.py http://127.0.0.1:18843/
against that local preview with Playwright and Chrome. The browser
test uses an isolated context with external requests blocked.

The build, audio adapter and smoke harness derive from the local
Shinki ADV32 browser adapter at 4d4e687737bfb4c9a7e1273007e3b79a3c79b6ec.
