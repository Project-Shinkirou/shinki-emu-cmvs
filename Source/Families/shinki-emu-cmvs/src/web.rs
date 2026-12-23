//! Single-Worker driver for the same CMVS runtime as the native owner.
use crate::*;
use shinki_emu_abi as abi;
use shinki_emu_sdk::native::NativeFailure as Failure;
use std::{
    ffi::c_void,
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
    const FORMATS: &[abi::Bytes] = &[abi::Bytes::from_static(b"cmvs.ps2a")];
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
        display_name: abi::Bytes::from_static(b"Shinki CMVS"),
        family_name: abi::Bytes::from_static(b"CMVS"),
        render: Default::default(),
    };
    abi::OK
}

pub(crate) mod files;
use crate::session::{AudioBridge, CmvsSession};
use roukaku_media_core::Extent2D;
use shinki_emu_sdk::{
    StageCanvas,
    native::ServiceContext,
    runtime::{RuntimeEvent, RuntimeStatus, WindowState},
};

fn bad() -> Failure {
    invalid(abi::INVALID_ARGUMENT)
}
struct Player {
    session: Box<CmvsSession>,
    files: files::Mount,
    services: ServiceContext,
    canvas: StageCanvas,
    events: Vec<RuntimeEvent>,
    surface: abi::SurfaceInfo,
    identity: abi::FrameIdentity,
    leases: Arc<AtomicUsize>,
    timestamp: u64,
    paused: bool,
    cancelled: bool,
    finished: bool,
}
unsafe extern "C" fn open(
    req: *const abi::OpenRequest,
    out: *mut abi::OpenResult,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        let out = unsafe { out.as_mut() }.ok_or_else(bad)?;
        out.session = ptr::null_mut();
        let req = unsafe { req.as_ref() }.ok_or_else(bad)?;
        if !req.header.accepts::<abi::OpenRequest>()
            || req.session_epoch == 0
            || unsafe { req.game_path.text(32) }.map_err(invalid)? != "/game"
        {
            return Err(bad());
        }
        let lease = family::Lease::acquire()?;
        let tree = unsafe { abi::FileTreeV1::from_request(req) }
            .map_err(invalid)?
            .ok_or_else(|| invalid(abi::UNSUPPORTED))?;
        let output = unsafe { abi::AudioOutputV1::from_request(req) }
            .map_err(invalid)?
            .ok_or_else(|| {
                Failure::new(
                    abi::UNSUPPORTED,
                    "CMVS_AUDIO_CLOCK",
                    "48 kHz audio feedback required",
                )
            })?;
        let files = files::Mount::open(
            tree,
            unsafe { abi::FileCommitV1::from_request(req) }.map_err(invalid)?,
        )?;
        let root = std::path::PathBuf::from("/game");
        let archive = Arc::new(CmvsArchive::loose(root.clone()).map_err(family::core)?);
        let window = WindowState {
            width: req.window.drawable_width,
            height: req.window.drawable_height,
            focused: req.window.focused != 0,
            visible: req.window.suspended == 0,
        };
        window.validate()?;
        let mut session = Box::new(CmvsSession::new_with_audio(
            archive,
            root,
            "start.ps3",
            window,
            lease,
            || AudioBridge::portable(output),
        )?);
        let info = session.frame_info()?;
        let surface = abi::SurfaceInfo {
            kind: abi::SURFACE_CPU,
            pixel_format: abi::PIXEL_RGBA8,
            color: abi::COLOR_SRGB,
            alpha: abi::ALPHA_IGNORED,
            rows: abi::ROWS_TOP_DOWN,
            logical: abi::Extent {
                width: info.logical_width,
                height: info.logical_height,
            },
            raster: abi::Extent {
                width: info.width,
                height: info.height,
            },
            stride: info.stride as u64,
        };
        surface.validate().map_err(invalid)?;
        let canvas = StageCanvas::new(
            Extent2D::new(info.logical_width, info.logical_height),
            Extent2D::new(info.width, info.height),
        )
        .map_err(|_| bad())?;
        let services = ServiceContext {
            session: req.session_epoch,
            epoch: std::sync::atomic::AtomicU64::new(1),
            cancelled: AtomicBool::new(false),
            waiting: AtomicBool::new(false),
            text: None,
            window: None,
            host_cancel: Some(req.host.cancellation),
        };
        let paused = req.window.suspended != 0;
        if paused {
            session.native_pause(true)?
        }
        let player = Box::new(Player {
            session,
            files,
            services,
            canvas,
            events: vec![],
            surface,
            identity: abi::FrameIdentity {
                session_epoch: req.session_epoch,
                output_epoch: 1,
                generation: 0,
            },
            leases: Default::default(),
            timestamp: 0,
            paused,
            cancelled: false,
            finished: false,
        });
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
        if !p.paused && !p.cancelled {
            let batch =
                unsafe { shinki_emu_sdk::native_input::translate(&p.services, &p.canvas, events) }
                    .map_err(invalid)?;
            if p.events.len() + batch.len() > 512 {
                return Err(invalid(abi::CAPACITY));
            }
            p.events.extend(batch);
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
        if !p.paused && !p.finished {
            if p.services.is_cancelled() {
                return Err(invalid(abi::CANCELLED));
            }
            if p.session.pending_write.is_some() {
                let Some(len) = p.files.poll()? else {
                    p.session.pump_pcm()?;
                    *out = p.identity;
                    p.timestamp = 0;
                    return Ok(());
                };
                p.session.confirm_write(len)?;
            }
            let elapsed = if p.timestamp == 0 {
                16_666_667
            } else {
                now.saturating_sub(p.timestamp).min(33_333_333)
            };
            let response = p.session.advance(elapsed, &p.events)?;
            if let Some((slot, _)) = p.session.pending_write {
                p.files.submit(slot)?;
            }
            p.events.clear();
            p.session.pump_pcm()?;
            p.finished = response.status == RuntimeStatus::Finished;
            p.timestamp = if response.reset_clock { 0 } else { now };
            p.identity.generation += 1;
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
            info: p.surface,
            cpu: abi::CpuLease {
                pixels: abi::Bytes::EMPTY,
                owner: ptr::null_mut(),
                release: None,
            },
        };
        if after != p.identity
            && let Some(lease) =
                shinki_emu_sdk::native::lease_cpu(&p.session.native_frame()?.1, &p.leases, |b| {
                    b.as_slice()
                })
        {
            out.state = abi::FRAME_READY;
            out.cpu = lease
        }
        Ok(())
    })
}
unsafe extern "C" fn pause(raw: abi::Session, value: u32, error: *mut abi::Error) -> abi::Status {
    boundary(error, || {
        if value > 1 {
            return Err(bad());
        }
        let p = unsafe { player(raw) }?;
        p.session.native_pause(value != 0)?;
        p.paused = value != 0;
        p.timestamp = 0;
        if p.paused && p.session.pending_write.is_none() {
            p.files.flush()?;
        }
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
            state: if p.cancelled || p.finished {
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
        p.files.abandon();
        p.cancelled = true
    }
}
unsafe extern "C" fn close(raw: abi::Session, error: *mut abi::Error) -> abi::Status {
    boundary(error, || {
        if raw.is_null() {
            return Err(bad());
        }
        let mut p = unsafe { Box::from_raw(raw.cast::<Player>()) };
        let incomplete = p.session.pending_write.is_some();
        if incomplete {
            p.files.abandon();
        }
        let closed = p.session.close();
        if !incomplete {
            p.files.flush()?;
        }
        closed?;
        Ok(())
    })
}
unsafe extern "C" fn extension(
    name: abi::Bytes,
    version: u32,
    out: *mut *const c_void,
) -> abi::Status {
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
        abi::AUDIO_OUTPUT_EXTENSION => ptr::from_ref(&abi::AUDIO_OUTPUT_MARKER).cast(),
        abi::COOPERATIVE_PUMP_EXTENSION => ptr::from_ref(&PUMP).cast(),
        abi::SESSION_PAUSE_EXTENSION => ptr::from_ref(&PAUSE).cast(),
        _ => match STANDARD.resolve(name, version) {
            Some(t) => t,
            None => return abi::UNSUPPORTED,
        },
    };
    abi::OK
}
