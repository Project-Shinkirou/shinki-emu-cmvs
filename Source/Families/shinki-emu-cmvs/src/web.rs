//! Cooperative single-Worker ABI for unprotected, raw instruction streams.
use crate::*;
use shinki_emu_abi as abi;
use shinki_emu_sdk::native::NativeFailure as Failure;
use std::{
    ffi::c_void,
    io::Read,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize},
    },
};
fn invalid(status: abi::Status) -> Failure {
    Failure::new(
        status,
        "SHINKI_EMU_CMVS_ABI",
        "invalid native ABI request or state",
    )
}
fn boundary(error: *mut abi::Error, run: impl FnOnce() -> Result<(), Failure>) -> abi::Status {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|_| {
        Err(Failure::new(
            abi::PANICKED,
            "SHINKI_EMU_CMVS_ABI_PANIC",
            "native entry panicked",
        ))
    });
    match result {
        Ok(()) => {
            if !error.is_null() {
                unsafe { error.write(abi::Error::default()) };
            }
            abi::OK
        }
        Err(cause) => {
            if !error.is_null() {
                unsafe { error.write(cause.diagnostic()) };
            }
            cause.status
        }
    }
}
static API: abi::CoreApi = abi::CoreApi {
    header: abi::Header::of::<abi::CoreApi>(),
    layout: abi::CORE_LAYOUT,
    describe: Some(describe),
    open: Some(open),
    input: Some(input),
    state: Some(state),
    cancel: Some(cancel),
    close: Some(close),
    extension: Some(extension),
};
/// Static registry entry, identical to the dynamic query protocol.
/// # Safety
/// `output` must be writable for one table pointer.
pub unsafe extern "C" fn cmvs_query(version: u32, output: *mut *const abi::CoreApi) -> abi::Status {
    if output.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    unsafe { output.write(std::ptr::null()) };
    if version != abi::ABI_VERSION {
        return abi::UNSUPPORTED;
    }
    unsafe { output.write(&API) };
    abi::OK
}
#[cfg(feature = "dynamic-plugin-export")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shinki_emu_query(
    version: u32,
    output: *mut *const abi::CoreApi,
) -> abi::Status {
    unsafe { cmvs_query(version, output) }
}
unsafe extern "C" fn describe(out: *mut abi::Descriptor, _: *mut abi::Error) -> abi::Status {
    let Some(out) = (unsafe { out.as_mut() }) else {
        return abi::INVALID_ARGUMENT;
    };
    const FORMATS: &[abi::Bytes] = &[abi::Bytes::from_static(b"cmvs.raw.push")];
    *out = abi::Descriptor {
        header: abi::Header::of::<abi::Descriptor>(),
        family_id: abi::Bytes::from_static(b"cmvs"),
        plugin_id: abi::Bytes::from_static(b"shinki.emu.cmvs"),
        version: abi::Bytes::from_static(env!("CARGO_PKG_VERSION").as_bytes()),
        behavior: Some(shinki_emu_abi::behaviors!(abi::CAP_CPU_SURFACE => 1)),
        formats: FORMATS.as_ptr(),
        format_count: 1,
        configuration: ptr::null(),
        configuration_count: 0,
        display_name: abi::Bytes::from_static(b"Shinki CMVS (raw subset)"),
        family_name: abi::Bytes::from_static(b"CMVS"),
        render: Default::default(),
    };
    abi::OK
}

struct Player {
    vm: Box<CmvsPs2aVmState>,
    code: Vec<u8>,
    texture: roukaku_media_core::TextureFrame,
    identity: abi::FrameIdentity,
    leases: Arc<AtomicUsize>,
    timestamp: u64,
    pcm: Vec<[f32; 2]>,
    cursor: usize,
    paused: bool,
    pressed: bool,
    cancelled: bool,
}

fn bad() -> Failure {
    Failure::new(
        abi::INVALID_ARGUMENT,
        "CMVS_WEB_RAW",
        "Expected raw PushImmediate instructions, numbered PNGs and 48 kHz WAV",
    )
}
fn read(name: &str, max: usize) -> Result<Vec<u8>, Failure> {
    let mut bytes = Vec::new();
    std::fs::File::open(format!("/game/{name}"))
        .map_err(|_| bad())?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| bad())?;
    if bytes.is_empty() || bytes.len() > max {
        return Err(bad());
    }
    Ok(bytes)
}

// The raw fixture host consumes one VM stack word as an image index per
// input edge. No container parser, native script loader or movie backend.
fn push(vm: &mut CmvsPs2aVmState, code: &[u8]) -> Result<(), Failure> {
    let offset = vm.program_counter;
    let op = code
        .get(offset as usize..)
        .and_then(|s| s.first_chunk::<8>())
        .ok_or_else(bad)?;
    let instruction =
        CmvsPs2aInstructionFrame::Control(CmvsPs2aControlInstruction::PushImmediate {
            span: CmvsPs2aSourceSpan {
                offset,
                byte_length: 8,
            },
            stack_bytes: 4,
            value: u32::from_le_bytes(op[4..].try_into().unwrap()),
        });
    execute_cmvs390_frame(vm, &instruction).map_err(|_| bad())?;
    Ok(())
}
fn next(
    vm: &mut CmvsPs2aVmState,
    code: &[u8],
) -> Result<roukaku_media_core::TextureFrame, Failure> {
    push(vm, code)?;
    let top = vm.stack_cursor_bytes as usize;
    let index = u32::from_le_bytes(vm.stack_bytes[top - 4..top].try_into().unwrap());
    let name = format!("{index}.png");
    let bytes = read(&name, 8 << 20)?;
    shinki_emu_sdk::TextureCache::new(std::num::NonZeroUsize::MIN, 16 << 20, 4096)
        .map_err(|_| bad())?
        .decode(name, &bytes)
        .map_err(|_| bad())
}
impl Player {
    fn surface(&self) -> abi::SurfaceInfo {
        let extent = abi::Extent {
            width: self.texture.width,
            height: self.texture.height,
        };
        abi::SurfaceInfo {
            kind: abi::SURFACE_CPU,
            pixel_format: abi::PIXEL_RGBA8,
            color: abi::COLOR_SRGB,
            alpha: abi::ALPHA_IGNORED,
            rows: abi::ROWS_TOP_DOWN,
            logical: extent,
            raster: extent,
            stride: u64::from(extent.width) * 4,
        }
    }
}
unsafe extern "C" fn open(
    req: *const abi::OpenRequest,
    out: *mut abi::OpenResult,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        let req = unsafe { req.as_ref() }.ok_or_else(bad)?;
        let out = unsafe { out.as_mut() }.ok_or_else(bad)?;
        out.session = ptr::null_mut();
        if !req.header.accepts::<abi::OpenRequest>()
            || req.session_epoch == 0
            || unsafe { req.game_path.text(32) }.map_err(invalid)? != "/game"
        {
            return Err(bad());
        }
        let code = read("start.raw", 8192)?;
        if code.len() % 8 != 0 || !code.chunks_exact(8).all(|op| op[..4] == [0x40, 4, 4, 0]) {
            return Err(bad());
        }
        let mut vm = Box::new(CmvsPs2aVmState::new(0));
        // Replay only VM instructions to restore the stack, without reading
        // earlier images. A checkpoint belongs to exactly one raw stream.
        if std::path::Path::new("/game/save/position.bin").exists() {
            let saved = read("save/position.bin", 8196)?;
            if saved.get(4..) == Some(code.as_slice()) {
                let pc = u32::from_le_bytes(saved[..4].try_into().unwrap());
                if pc % 8 != 0 || pc as usize >= code.len() {
                    return Err(bad());
                }
                while vm.program_counter < pc {
                    push(&mut vm, &code)?;
                }
            }
        }
        let texture = next(&mut vm, &code)?;
        let audio = shinki_emu_sdk::decode_audio(
            &read("tone.wav", 4 << 20)?,
            480000,
            &AtomicBool::new(false),
        )
        .map_err(|_| bad())?;
        if audio.sample_rate != 48000 {
            return Err(bad());
        }
        let pcm = audio.frames.iter().map(|f| [f.left, f.right]).collect();
        let player = Box::new(Player {
            vm,
            code,
            texture,
            pcm,
            identity: abi::FrameIdentity {
                session_epoch: req.session_epoch,
                output_epoch: 1,
                generation: 1,
            },
            leases: Default::default(),
            timestamp: 0,
            cursor: 0,
            paused: req.window.suspended != 0,
            pressed: false,
            cancelled: false,
        });
        let surface = player.surface();
        surface.validate().map_err(invalid)?;
        *out = abi::OpenResult {
            session: Box::into_raw(player).cast(),
            context_epoch: 1,
            output_epoch: 1,
            surface,
        };
        Ok(())
    })
}
// CoreKit serializes all calls within a dedicated Worker.
unsafe fn player<'a>(raw: abi::Session) -> Result<&'a mut Player, Failure> {
    unsafe { raw.cast::<Player>().as_mut() }.ok_or_else(bad)
}
unsafe extern "C" fn input(
    raw: abi::Session,
    events: *const abi::InputEvent,
    n: usize,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        let p = unsafe { player(raw) }?;
        let events = unsafe { abi::borrowed_array(events, n, 256) }.map_err(invalid)?;
        if !p.paused {
            p.pressed |= events
                .iter()
                .any(|e| matches!(e.kind, 1 | 3) && e.pressed == 1);
        }
        Ok(())
    })
}
unsafe extern "C" fn advance(
    raw: abi::Session,
    now: u64,
    out: *mut abi::FrameIdentity,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        let p = unsafe { player(raw) }?;
        let out = unsafe { out.as_mut() }.ok_or_else(bad)?;
        if p.cancelled {
            return Err(invalid(abi::CANCELLED));
        }
        if !p.paused
            && std::mem::take(&mut p.pressed)
            && (p.vm.program_counter as usize) < p.code.len()
        {
            p.cancelled = true;
            let texture = next(&mut p.vm, &p.code)?;
            if (texture.width, texture.height) != (p.texture.width, p.texture.height) {
                return Err(bad());
            }
            let mut saved = (p.vm.program_counter - 8).to_le_bytes().to_vec();
            saved.extend_from_slice(&p.code);
            std::fs::create_dir_all("/game/save").map_err(|_| bad())?;
            std::fs::write("/game/save/position.bin", saved).map_err(|_| bad())?;
            p.texture = texture;
            p.identity.generation += 1;
            p.timestamp = now;
            p.cancelled = false;
        }
        *out = p.identity;
        Ok(())
    })
}
unsafe extern "C" fn frame(
    raw: abi::Session,
    after: abi::FrameIdentity,
    out: *mut abi::FrameSurface,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        let p = unsafe { player(raw) }?;
        let out = unsafe { out.as_mut() }.ok_or_else(bad)?;
        *out = abi::FrameSurface {
            state: abi::FRAME_PENDING,
            reserved: 0,
            identity: p.identity,
            timestamp_ns: p.timestamp,
            info: p.surface(),
            cpu: abi::CpuLease {
                pixels: abi::Bytes::EMPTY,
                owner: ptr::null_mut(),
                release: None,
            },
        };
        if after != p.identity
            && let Some(lease) =
                shinki_emu_sdk::native::lease_cpu(&p.texture.rgba8, &p.leases, |b| b.as_slice())
        {
            out.state = abi::FRAME_READY;
            out.cpu = lease
        }
        Ok(())
    })
}
/// # Safety
/// The Worker passes a live session and writable stereo buffer for n frames.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shinki_cmvs_pcm(
    raw: abi::Session,
    out: *mut f32,
    n: usize,
) -> abi::Status {
    boundary(ptr::null_mut(), || {
        if out.is_null() || n > 16384 {
            return Err(bad());
        }
        let p = unsafe { player(raw) }?;
        let dst = unsafe { std::slice::from_raw_parts_mut(out.cast::<[f32; 2]>(), n) };
        dst.fill([0.; 2]);
        if !p.paused && !p.cancelled {
            let count = n.min(p.pcm.len() - p.cursor);
            dst[..count].copy_from_slice(&p.pcm[p.cursor..p.cursor + count]);
            p.cursor += count;
        }
        Ok(())
    })
}
unsafe extern "C" fn pause(raw: abi::Session, value: u32, error: *mut abi::Error) -> abi::Status {
    boundary(error, || {
        if value > 1 {
            return Err(bad());
        }
        unsafe { player(raw) }?.paused = value != 0;
        Ok(())
    })
}
unsafe extern "C" fn state(
    raw: abi::Session,
    out: *mut abi::SessionState,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        let p = unsafe { player(raw) }?;
        *unsafe { out.as_mut() }.ok_or_else(bad)? = abi::SessionState {
            state: if p.cancelled {
                abi::SESSION_FINISHED
            } else if p.paused {
                abi::SESSION_PAUSED
            } else {
                abi::SESSION_RUNNING
            },
            flags: 0,
            context_epoch: 1,
            output_epoch: 1,
            error: Default::default(),
        };
        Ok(())
    })
}
unsafe extern "C" fn cancel(raw: abi::Session) {
    if let Ok(p) = unsafe { player(raw) } {
        p.cancelled = true
    }
}
unsafe extern "C" fn close(raw: abi::Session, error: *mut abi::Error) -> abi::Status {
    boundary(error, || {
        if raw.is_null() {
            return Err(bad());
        }
        drop(unsafe { Box::from_raw(raw.cast::<Player>()) });
        Ok(())
    })
}
unsafe extern "C" fn extension(name: abi::Bytes, version: u32, out: *mut *const c_void) -> abi::Status {
    unsafe { abi::extensions_v1(resolve_v1, name, version, out) }
}

unsafe extern "C" fn resolve_v1(
    name: abi::Bytes,
    version: u32,
    out: *mut *const c_void,
) -> abi::Status {
    let Some(out) = (unsafe { out.as_mut() }) else {
        return abi::INVALID_ARGUMENT;
    };
    *out = ptr::null();
    let Ok(name) = (unsafe { name.as_slice(128) }) else {
        return abi::INVALID_ARGUMENT;
    };
    static STANDARD: abi::StandardExtensions =
        abi::standard_extensions!(None, None, None, Some(frame));
    static PUMP: abi::CooperativePumpV1 = abi::CooperativePumpV1 {
        header: abi::CooperativePumpV1::HEADER,
        advance: Some(advance),
    };
    static PAUSE: abi::SessionPauseV1 = abi::SessionPauseV1 {
        header: abi::SessionPauseV1::HEADER,
        set_paused: Some(pause),
    };
    if version != 1 {
        return abi::UNSUPPORTED;
    }
    *out = match name {
        abi::COOPERATIVE_PUMP_EXTENSION => ptr::from_ref(&PUMP).cast(),
        abi::SESSION_PAUSE_EXTENSION => ptr::from_ref(&PAUSE).cast(),
        _ => match STANDARD.resolve(name, version) {
            Some(t) => t,
            None => return abi::UNSUPPORTED,
        },
    };
    abi::OK
}
