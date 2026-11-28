# Shinki CMVS

First-party CMVS/PS2A engine with the ShinkiEMU C ABI v3 (`shinki.emu.cmvs`). The dynamic entry exports `shinki_emu_query`; static hosts call `cmvs_query`. See the [engine notes](Source/Families/shinki-emu-cmvs/README.md), [formats and behavior](docs/en/cores/shinki-emu-cmvs.md), and [source origins](ORIGINS.md).

## Build and test

For local staging, place the ShinkiEMU-CoreKit checkout at `../CoreKit` at the exact revision in [CI](.github/workflows/ci.yml). Use the Rust toolchain in `rust-toolchain.toml` and install the native tools listed in CI.

```sh
cargo build --locked --release -p shinki-emu-core-shinki-emu-cmvs
cargo test --locked -p shinki-emu-cmvs --lib audio::native_mp3::tests::
```

| Output | Targets |
| --- | --- |
| Standalone core | Windows x64, Linux x64, macOS Intel and arm64, Android x64 and arm64 (API 28) |
| Unsigned iOS framework input | iOS arm64 device, iOS arm64 and x64 simulators (minimum iOS 16) |
| Local OpenHarmony HAP input | `aarch64-unknown-linux-ohos`, DevEco native SDK via `OHOS_SDK_NATIVE` |

iOS and OpenHarmony inputs are for host composition and are not independently installable. OpenHarmony's host composes the dylib as `libshinki_emu_core_cmvs.so`. CI build artifacts are for native validation; a distributable package also requires the resolved runtime, notices, and manifest checks.

This repository contains no games. The Noto Sans JP fallback and the synthetic MP3 regression fixture retain their [provenance](ORIGINS.md). Source code is available under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE); see [third-party notices](THIRD_PARTY_NOTICES.md).
