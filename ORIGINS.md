# Source origins

CMVS was separated from [Project-Shinkirou/ShinkiEMU at `1114b4ccf772557637dc6545d153356b31c0f1c4`](https://github.com/Project-Shinkirou/ShinkiEMU/tree/1114b4ccf772557637dc6545d153356b31c0f1c4). `Source/Cores/shinki.emu.cmvs` and `Source/Families/shinki-emu-cmvs` keep their original paths and C ABI v3 identifiers. This is the first-party CMVS implementation, distinct from `cmvs-rs`.

The original ShinkiEMU import attributed the CMVS implementation to [2018wzh/AstraEngine at `8b6a31f6123ec14cfb9236ee3b7c9095b7c8ce66`](https://github.com/2018wzh/AstraEngine/tree/8b6a31f6123ec14cfb9236ee3b7c9095b7c8ce66), plus the cited worktree's uncommitted `scene.rs` and `session.rs` changes on 2026-10-23. The target source is the recorded ShinkiEMU revision, not a fresh import of that worktree.

- `Assets/Fonts/NotoSansJP-Variable.ttf` comes from the source revision's Noto asset (originally imported from AstraEngine). The LFS payload SHA-256 is `c2f3b4d463500a2ddcd3849cded1fceeb9fd6d1c32e6cbecd568453ba50fc68f`; the payload is stored here with its [OFL 1.1 license](Assets/Fonts/OFL-NotoSansJP.txt).
- `Source/Families/shinki-emu-cmvs/src/audio/fixtures/sine44m64.mp3` is the source revision's generated mono LAME sine test fixture, not game audio. SHA-256: `d763d6cae4a4d918071bc263be364f6e1688ad6c2cd0ad83176e402c6c70f1dc`.
- [CoreKit](https://github.com/Project-Shinkirou/ShinkiEMU-CoreKit) provides the shared ABI, SDK, build helpers, and FFmpeg. Their exact dependencies are recorded in `Cargo.lock`.
