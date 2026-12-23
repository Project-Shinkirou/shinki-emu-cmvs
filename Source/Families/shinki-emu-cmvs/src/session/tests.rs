use super::*;

/// A public, synthetic PS2A program: yield to the presenter, then loop.
pub(crate) fn fixture() -> (tempfile::TempDir, CmvsSession) {
    let (root, mut archive) = crate::archive::test_archive();
    archive.bind_game_root(root.path().to_path_buf()).unwrap();
    let mut bytecode = 0x2000u16.to_le_bytes().to_vec();
    bytecode.extend_from_slice(&0x400u16.to_le_bytes());
    bytecode.extend_from_slice(&0u32.to_le_bytes());
    let source = synthetic_program(&bytecode, &[]);
    std::fs::write(root.path().join("start.ps3"), source).unwrap();
    let instance = roukaku_platform_common::native_wgpu_instance().unwrap();
    let audio = audio::test_output();
    let session = CmvsSession::new_with_audio(
        Arc::new(archive),
        root.path().to_path_buf(),
        "start.ps3",
        WindowState {
            width: 4,
            height: 4,
            focused: true,
            visible: true,
        },
        Lease::acquire().unwrap(),
        &instance,
        || Ok(audio),
    )
    .unwrap();
    (root, session)
}

fn synthetic_program(bytecode: &[u8], pool: &[u8]) -> Vec<u8> {
    let mut compressed = Vec::new();
    let body = [bytecode, pool].concat();
    for chunk in body.chunks(8) {
        compressed.push((1u16.checked_shl(chunk.len() as u32).unwrap() - 1) as u8);
        compressed.extend_from_slice(chunk);
    }
    for byte in &mut compressed {
        *byte = byte.rotate_left(1).wrapping_add(0x7c);
    }
    let mut source = vec![0; 0x30];
    source[..4].copy_from_slice(b"PS2A");
    source[4..8].copy_from_slice(&0x30u32.to_le_bytes());
    source[0x14..0x18].copy_from_slice(&(bytecode.len() as u32).to_le_bytes());
    source[0x24..0x28].copy_from_slice(&(compressed.len() as u32).to_le_bytes());
    source[0x28..0x2c].copy_from_slice(&(body.len() as u32).to_le_bytes());
    source.extend_from_slice(&compressed);
    source
}

/// Reuse the same public synthetic program and PB3 writer on both targets.
#[test]
fn portable_program() {
    let root = tempfile::tempdir().unwrap();
    let directory = std::env::var_os("CMVS_TEST_OUTPUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.path().to_owned());
    std::fs::create_dir_all(&directory).unwrap();
    crate::scene::parent_load_tests::write_image(&directory, "red.pb3", 160, 96, [240, 0, 0, 255]);
    crate::scene::parent_load_tests::write_image(&directory, "blu.pb3", 160, 96, [0, 0, 240, 255]);
    std::fs::write(directory.join("cmvs.cfg"),"[CMVS_SYSTEM_MAIN]\nSCRIPT_INIT_PATH=\nWINDOW_SIZE=9\n[RESOLVING_POWER_INFO]\nWINDOW_WIDTH=160\nWINDOW_HEIGHT=96\nFULL_SCREEN_WIDTH=160\nFULL_SCREEN_HEIGHT=96\n[WINDOW_STATUS]\nWINDOW_MODE=1\n").unwrap();
    fn command(code: &mut Vec<u8>, op: u16, words: &[u32]) {
        for word in words.iter().rev() {
            code.extend([0x40, 4, 4, 0]);
            code.extend(word.to_le_bytes());
        }
        code.extend((0x2000 | op).to_le_bytes());
    }
    let pool = b"red.pb3\0sample.mgv\0voice.wav\0CMVS\0\0blu.pb3\0";
    for mode in [
        "scene", "audio", "movie", "save", "commit", "restore", "text",
    ] {
        let mut code = vec![];
        command(&mut code, 17, &[0, 34]);
        command(&mut code, 23, &[0, 34]);
        if mode != "text" {
            command(&mut code, 32, &[0]);
            command(&mut code, 64, &[0]);
            command(&mut code, 48, &[0, if mode == "restore" { 35 } else { 0 }]);
            command(&mut code, 68, &[0, u32::MAX, 0, 0, 160, 96]);
        }
        command(&mut code, 0, &[]);
        match mode {
            "audio" => {
                command(&mut code, 18, &[0, 34]);
                command(&mut code, 584, &[0, 19]);
                command(&mut code, 586, &[0, 256, 1]);
            }
            "movie" => command(&mut code, 196, &[8]),
            "save" | "commit" => {
                command(&mut code, 690, &[]);
                command(&mut code, 694, &[987]);
                if mode == "commit" {
                    command(&mut code, 690, &[]);
                    command(&mut code, 694, &[988]);
                }
            }
            "restore" => {
                command(&mut code, 320, &[0, 0, 0, 0, 160, 96]);
                command(&mut code, 339, &[0, u32::MAX, u32::MAX]);
                command(&mut code, 693, &[987]);
                command(&mut code, 327, &[0, 255]);
            }
            "text" => {
                command(&mut code, 256, &[0, 34, 196]);
                command(&mut code, 259, &[0, 0, 0, 160, 96]);
                command(&mut code, 261, &[0, 20, 1, 1]);
                command(&mut code, 263, &[0, 0xffffff, 0]);
                command(&mut code, 267, &[0, 29]);
            }
            _ => {}
        }
        let target = code.len() as u32;
        command(&mut code, 0, &[]);
        code.extend(0x400u16.to_le_bytes());
        code.extend(target.to_le_bytes());
        let source = synthetic_program(&code, pool);
        let script = parse_ps2a(&source).unwrap();
        assert_eq!(
            script.resolve_private_tag_zero_string(0).unwrap(),
            "red.pb3"
        );
        assert_eq!(script.resolve_private_tag_zero_string(34).unwrap(), "");
        assert_eq!(script.bytecode, code);
        std::fs::write(directory.join(format!("{mode}.ps3")), source).unwrap();
    }
}
