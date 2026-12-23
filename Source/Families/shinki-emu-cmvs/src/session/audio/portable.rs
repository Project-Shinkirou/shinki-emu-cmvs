//! The Worker runs the existing command dispatcher inline, including
//! synchronous stream queries. Each pump mixes at most one 50 ms block.
use super::*;
use shinki_emu_abi::{AudioOutputV1, AudioProgressV1, OK};

#[derive(Default)]
struct Clock(Mutex<AudioProgressV1>);
impl streams::progress::PlaybackSource for Clock {
    fn progress(&self) -> AudioProgressV1 {
        *self.0.lock().unwrap()
    }
}
struct Sink {
    table: AudioOutputV1,
    clock: Arc<Clock>,
}
fn failure() -> SessionError {
    error("CMVS_WEB_AUDIO", "portable PCM service failed")
}
impl Sink {
    fn refresh(&self) -> SessionResult<AudioProgressV1> {
        let mut progress = AudioProgressV1::default();
        if unsafe { self.table.progress.ok_or_else(failure)?(self.table.context, &mut progress) }
            != OK
            || progress.played_frames > progress.accepted_frames
        {
            return Err(failure());
        }
        *self.clock.0.lock().unwrap() = progress;
        Ok(progress)
    }
}
impl Output for Sink {
    fn check(&self) -> SessionResult<()> {
        Ok(())
    }
    fn write(&mut self, samples: Vec<f32>, stop: &AtomicBool) -> SessionResult<Option<Vec<f32>>> {
        if unsafe {
            self.table.write.ok_or_else(failure)?(
                self.table.context,
                samples.as_ptr(),
                samples.len() / 2,
            )
        } != OK
        {
            return Err(failure());
        }
        self.flush(stop)?;
        self.refresh()?;
        Ok(Some(samples))
    }
    fn flush(&mut self, _: &AtomicBool) -> SessionResult<Option<()>> {
        if unsafe { self.table.flush.ok_or_else(failure)?(self.table.context) } != OK {
            return Err(failure());
        }
        Ok(Some(()))
    }
}
pub(super) struct Pump {
    state: Box<Worker>,
    commands: std::sync::mpsc::Receiver<Command>,
    sink: Sink,
}
impl AudioBridge {
    pub(crate) fn portable(table: AudioOutputV1) -> SessionResult<Self> {
        let clock = Arc::new(Clock::default());
        let sink = Sink {
            table,
            clock: clock.clone(),
        };
        sink.refresh()?;
        let (commands, rx) = std::sync::mpsc::channel();
        let state = Box::new(Worker {
            bgm: [None, None],
            active_bgm: 0,
            channels: std::array::from_fn(|_| None),
            static_voices: std::array::from_fn(|_| Vec::new()),
            retired_stream_markers: [NativeStreamMarker::default(); CHANNEL_SOUNDS],
        });
        Ok(Self {
            portable: std::cell::RefCell::new(Pump {
                state,
                commands: rx,
                sink,
            }),
            cancellation: Cancellation {
                requested: Default::default(),
                commands,
                wake_output: WakeOutput::Portable,
            },
            worker: None,
            playback: clock,
            pending_drains: Arc::new(Mutex::new([None; CHANNEL_SOUNDS])),
            failure: Default::default(),
            movie_playback: Default::default(),
            channel_generations: Arc::new(std::array::from_fn(|_| AtomicU64::new(0))),
            next_generation: 0,
            native: Default::default(),
            native_source_missing: false,
        })
    }
    pub(in crate::session) fn pump(&self, mix: bool) -> SessionResult<()> {
        let mut pump = self.portable.try_borrow_mut().map_err(|_| failure())?;
        let Pump {
            state,
            commands,
            sink,
        } = &mut *pump;
        let p = sink.refresh()?;
        // Accepted minus played bounds even in-flight worklet chunks.
        let room = p.accepted_frames - p.played_frames <= CHUNK_FRAMES as u64;
        run_worker(
            sink,
            commands,
            state,
            mix && room,
            self.cancellation.flag(),
            &self.failure,
            &self.movie_playback,
            &self.channel_generations,
            self.playback.as_ref(),
            &self.pending_drains,
        );
        self.check_failure()
    }
}
