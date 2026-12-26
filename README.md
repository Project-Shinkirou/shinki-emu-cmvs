# Shinki CMVS

First-party CMVS/PS2A engine with the ShinkiEMU C ABI v4 (`shinki.emu.cmvs`). The dynamic entry exports `shinki_emu_query`; static hosts call `cmvs_query`. See the [engine notes](Source/Families/shinki-emu-cmvs/README.md), [formats and behavior](docs/en/cores/shinki-emu-cmvs.md), and [source origins](ORIGINS.md).

## Screenshots

Captured directly with `shinki-emu-headless run` (`shinki.emu.cmvs` 0.1.0-beta.5, 1280×720) using user-supplied game data (*Hapymaher RE*).

<table>
  <tr>
    <td><img src="docs/assets/screenshots/title.webp" alt="Shinki CMVS headless capture — Hapymaher RE title screen"></td>
    <td><img src="docs/assets/screenshots/gameplay.webp" alt="Shinki CMVS headless capture — Hapymaher RE in-game dialogue scene"></td>
  </tr>
  <tr>
    <td align="center"><sub>Title screen &amp; animated petal/sprite compositing</sub></td>
    <td align="center"><sub>In-game dialogue window &amp; glyph rendering</sub></td>
  </tr>
</table>

## Build and test

For local staging, place the ShinkiEMU-CoreKit checkout at `../CoreKit` at the exact revision in [CI](.github/workflows/ci.yml). Use the Rust toolchain in `rust-toolchain.toml` and install the native tools listed in CI.

```sh
cargo build --locked --release -p shinki-emu-core-shinki-emu-cmvs
cargo test --locked -p shinki-emu-cmvs --lib audio::native_mp3::tests::
```

## CI packages

[The producer entry point](.shinki/core-ci.py) runs engine checks and records the locked release build. The pinned CoreKit `core-ci.yml` provides platform tools, resolves dependencies and license notices, and validates the staged package against the runtime descriptor. Routine pull requests check Linux x64. Branch pushes do not start a release.

[CI](.github/workflows/ci.yml) builds from this repository and a pinned CoreKit checkout. It resolves runtime and license dependencies from the Cargo build report, then stages and verifies each artifact before upload.

| Output | Targets |
| --- | --- |
| Standalone ZIP, `core.json`, and `receipt.json` | Windows x64, Linux x64, macOS Intel and arm64, Android x64 and arm64 (API 28) |
| Already-linked framework staging input with `origin.json` | iOS arm64 device, iOS arm64 and x64 simulators (minimum iOS 16) |
| OpenHarmony HAP composition input | `aarch64-unknown-linux-ohos`, DevEco native SDK via `OHOS_SDK_NATIVE` |

Pull requests use version `0.0.0-ci.<run-number>`. To stage a release candidate, dispatch CI with an exact SemVer such as `0.1.0-rc.1`. The native ABI descriptor uses that build version, and the package records this repository's exact checkout commit. Outside release runs, private repositories upload verified CI artifacts; public uploads require license review and the `upload_reviewed_public_artifact` dispatch option.

### Publish a standalone release

1. Review redistribution and publish the required ShinkiEMU Manager release first.
2. Tag a reviewed commit already on this repository's `main`. Use the exact product SemVer as the tag, for example `0.1.0-beta.1`, with no prefix. Reserve creation, updates, and deletion of these tags for release maintainers in the repository ruleset.
3. CoreKit verifies the desktop, Android and Web ZIPs and the iOS and OpenHarmony composition archives before publishing. The host signs the assembled mobile packages. For transient runner failures, rerun only the failed jobs.

### Local OpenHarmony input

Use the DevEco OpenHarmony native SDK 5.0.5 (API 17). Set `OHOS_SDK_NATIVE` to its `sdk/default/openharmony/native` directory and configure the ARM64 Clang wrappers and linker as described in the [Rust OpenHarmony target guide](https://doc.rust-lang.org/rustc/platform-support/openharmony.html). With those tools on `PATH`, build the local HAP input:

```sh
rustup target add aarch64-unknown-linux-ohos
export CC_aarch64_unknown_linux_ohos=aarch64-unknown-linux-ohos-clang.sh
export CXX_aarch64_unknown_linux_ohos=aarch64-unknown-linux-ohos-clang++.sh
mkdir -p .work
cargo build --locked --release --lib -p shinki-emu-core-shinki-emu-cmvs \
  --target aarch64-unknown-linux-ohos --message-format=json-render-diagnostics \
  > .work/ohos-cargo.jsonl
```

Use that JSON log with the same CoreKit resolver, staging tool, and verifier as CI, passing `--target aarch64-unknown-linux-ohos --mode signed-input`. The OpenHarmony host composes the library as `libshinki_emu_core_cmvs.so`. The iOS and OpenHarmony inputs are for host composition; the host handles bundle signing.

This repository contains no games. The Noto Sans JP fallback and the synthetic MP3 regression fixture retain their [provenance](ORIGINS.md). See [third-party notices](THIRD_PARTY_NOTICES.md).

## Licensing

This core as a whole is [GPL-3.0-only](LICENSE-GPL-3.0). Earlier grants remain valid for the code they cover. Retain the original [MIT](LICENSE-MIT) and [Apache](LICENSE-APACHE) notices. Third-party code and assets keep their own licenses.
