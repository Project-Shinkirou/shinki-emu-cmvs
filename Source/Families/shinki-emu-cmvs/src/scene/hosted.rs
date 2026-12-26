//! Final scene transport. Mask readbacks, projective meshes and crossfades
//! stay on the original offscreen renderer. Both outputs use one timeline.
use super::*;
use shinki_emu_abi as abi;
use shinki_emu_sdk::gpu_scene::{GpuSceneHost, SceneRequirements, register_scaled_assets};
use std::sync::Arc;

pub(super) fn gpu_error(cause: impl std::fmt::Display) -> CoreError {
    CoreError::invalid("SHINKI_EMU_CMVS_GPU_RENDER", cause.to_string())
}

impl CmvsScene {
    pub(crate) fn attach_display(
        &mut self,
        host: Option<GpuSceneHost>,
        initial: &TextureFrame,
    ) -> Result<(), CoreError> {
        if let Some(output) =
            SceneOutput::try_hosted(host, SceneRequirements::SpritesWithNativeRaster)
                .map_err(gpu_error)?
        {
            self.hosted = Some(Display::new(output));
            self.activate_display(initial)?;
        }
        Ok(())
    }

    pub(crate) fn is_hosted(&self) -> bool {
        self.hosted.is_some()
    }

    // A restored candidate must not present anything until the VM commits it.
    pub(crate) fn activate_display(&mut self, initial: &TextureFrame) -> Result<(), CoreError> {
        if let Some(display) = &mut self.hosted {
            let logical = self
                .logical
                .ok_or_else(|| error("SHINKI_EMU_CMVS_CANVAS"))?;
            display
                .output
                .present_native_raster(
                    self.sequence,
                    abi::Extent {
                        width: logical.width,
                        height: logical.height,
                    },
                    abi::Extent {
                        width: initial.width,
                        height: initial.height,
                    },
                    &initial.rgba8,
                )
                .map_err(gpu_error)?;
            display.active = true;
        }
        Ok(())
    }

    pub(crate) fn capture_hosted(&mut self) -> Result<Option<Arc<[u8]>>, CoreError> {
        let Some(display) = &mut self.hosted else {
            return Ok(None);
        };
        let Some((frame, logical)) = &display.last else {
            return Ok(None);
        };
        if let Ok(rgba) = display.output.capture() {
            return Ok(Some(rgba));
        }
        // A deferred/mobile host need not support synchronous readback.
        // Materialize only on explicit save, never for normal presentation.
        let mut replay = frame.clone();
        display.offscreen_pending.prepend(&mut replay.commands);
        self.output.submit(&replay, *logical).map_err(gpu_error)
    }
}

pub(super) struct Display {
    output: SceneOutput,
    active: bool,
    hosted_pending: Pending,
    offscreen_pending: Pending,
    last: Option<(SceneFrame, abi::Extent)>,
}

// CMVS emits whole immutable uploads with generation-scoped IDs. A dormant
// renderer needs only live changes: a skipped upload and release cancel out.
#[derive(Default)]
struct Pending(BTreeMap<String, SceneCommand>);

impl Pending {
    fn observe(&mut self, commands: &[SceneCommand]) {
        for command in commands {
            match command {
                SceneCommand::UploadTexture { resource_id, .. }
                | SceneCommand::UploadGlyph { resource_id, .. } => {
                    self.0.insert(resource_id.clone(), command.clone());
                }
                SceneCommand::ReleaseResource { resource_id } => {
                    if self.0.remove(resource_id).is_none() {
                        self.0.insert(resource_id.clone(), command.clone());
                    }
                }
                _ => {}
            }
        }
    }

    fn prepend(&mut self, commands: &mut Vec<SceneCommand>) {
        if self.0.is_empty() {
            return;
        }
        let mut changes: Vec<_> = std::mem::take(&mut self.0).into_values().collect();
        changes.sort_by_key(|c| !matches!(c, SceneCommand::ReleaseResource { .. }));
        changes.append(commands);
        *commands = changes;
    }
}

impl Display {
    fn new(output: SceneOutput) -> Self {
        Self {
            output,
            active: false,
            hosted_pending: Pending::default(),
            offscreen_pending: Pending::default(),
            last: None,
        }
    }

    pub(super) fn restore_candidate(&self) -> Result<Self, CoreError> {
        self.output.rebuild().map(Self::new).map_err(gpu_error)
    }

    pub(super) fn draw(
        &mut self,
        offscreen: &mut SceneOutput,
        mut frame: SceneFrame,
        logical: abi::Extent,
        canvas: StageCanvas,
        present: bool,
    ) -> Result<Option<Arc<[u8]>>, CoreError> {
        if self.active
            && present
            && let Some(mut commands) =
                lower(&frame.commands, self.output.supports_sprite_sampling())
            && commands.len() + self.hosted_pending.0.len() <= abi::GPU_MAX_COMMANDS
        {
            self.offscreen_pending.observe(&frame.commands);
            self.hosted_pending.prepend(&mut commands);
            if self.output.supports_asset_filter() && canvas.logical() != canvas.raster() {
                register_surfaces(
                    canvas,
                    &mut commands,
                    |id, source, pixels, target, flags| {
                        self.output
                            .register_filtered_asset(id, source, pixels, target, flags)
                    },
                )?;
            }
            let original = std::mem::replace(&mut frame.commands, commands);
            self.output.submit(&frame, logical).map_err(gpu_error)?;
            frame.commands = original;
            frame.commands.retain(|c| {
                !matches!(
                    c,
                    SceneCommand::UploadTexture { .. }
                        | SceneCommand::UploadGlyph { .. }
                        | SceneCommand::ReleaseResource { .. }
                )
            });
            self.last = Some((frame, logical));
            return Ok(None);
        }

        self.hosted_pending.observe(&frame.commands);
        self.offscreen_pending.prepend(&mut frame.commands);
        let pixels = offscreen
            .submit(&frame, logical)
            .map_err(gpu_error)?
            .ok_or_else(|| error("SHINKI_EMU_CMVS_INTERMEDIATE"))?;
        if self.active && present {
            self.output
                .present_native_raster(
                    frame.sequence,
                    logical,
                    abi::Extent {
                        width: frame.width,
                        height: frame.height,
                    },
                    &pixels.clone().into(),
                )
                .map_err(gpu_error)?;
            self.last = None;
        }
        Ok(Some(pixels))
    }
}

// CMVS encodes scaling in transforms rather than in sprite destinations.
// Measure texture axes after all local and camera transforms, leaving the
// submitted geometry and source coordinates untouched.
fn projected(stack: &[Transform2D], mut x: f32, mut y: f32) -> u32 {
    for t in stack {
        (x, y) = (t.m11 * x + t.m21 * y, t.m12 * x + t.m22 * y);
    }
    x.hypot(y).ceil() as u32
}

fn register_surfaces<E: std::fmt::Display>(
    canvas: StageCanvas,
    commands: &mut Vec<SceneCommand>,
    mut register: impl FnMut(
        &str,
        abi::Extent,
        &roukaku_media_core::OwnedPixelBuffer,
        abi::Extent,
        u32,
    ) -> Result<bool, E>,
) -> Result<(), CoreError> {
    use SceneCommand::*;
    // Only CMVS immutable surface uploads are eligible. Omit movies,
    // presentation masks, glyphs, dynamic filters and composed rasters.
    let mut measured: Vec<_> = commands
        .iter()
        .filter(|cmd| {
            matches!(cmd,
                UploadTexture {resource_id,..} if resource_id.starts_with("cmvs.surface.")
            )
        })
        .cloned()
        .collect();
    if measured.is_empty() {
        return Ok(());
    }
    let mut stack = Vec::new();
    for cmd in commands.iter() {
        match cmd {
            PushTransform { transform } => stack.push(*transform),
            PopTransform => {
                stack.pop();
            }
            Sprite { texture_id, .. } | SampledSprite { texture_id, .. }
                if texture_id.starts_with("cmvs.surface.") =>
            {
                let mut sample = cmd.clone();
                if let Sprite { destination, .. } | SampledSprite { destination, .. } = &mut sample
                {
                    destination.width = projected(&stack, destination.width as f32, 0.);
                    destination.height = projected(&stack, 0., destination.height as f32);
                }
                measured.push(sample);
            }
            _ => {}
        }
    }
    let mut accepted = std::collections::BTreeSet::new();
    let physical = StageCanvas::new(canvas.raster(), canvas.raster())?;
    register_scaled_assets(
        physical,
        &mut measured,
        |_| true,
        |id, source, pixels, target, flags| {
            let ok = register(id, source, pixels, target, flags)?;
            if ok {
                accepted.insert(id.to_owned());
            }
            Ok::<_, E>(ok)
        },
    )
    .map_err(gpu_error)?;
    commands.retain(
        |cmd| !matches!(cmd, UploadTexture{resource_id,..} if accepted.contains(resource_id)),
    );
    Ok(())
}

// The scene ABI has no SetCamera. Roukaku applies the camera AFTER the
// transform stack. Scope it around each draw/clip, never below local transforms.
fn lower(commands: &[SceneCommand], sampling: bool) -> Option<Vec<SceneCommand>> {
    use SceneCommand::*;
    let mut camera = Transform2D::IDENTITY;
    let mut result = Vec::with_capacity(commands.len());
    for command in commands {
        match command {
            SetCamera { transform } => {
                camera = *transform;
            }
            UploadTexture { .. }
            | UploadGlyph { .. }
            | ReleaseResource { .. }
            | Clear { .. }
            | PushTransform { .. }
            | PopTransform
            | PopClip => result.push(command.clone()),
            SampledSprite { .. } if !sampling => return None,
            Sprite { .. }
            | SampledSprite { .. }
            | Rect { .. }
            | GlyphRun { .. }
            | PushClip { .. }
            | Texture { .. }
            | MaskReveal { .. } => {
                surface::extend_transformed(&mut result, camera, [command.clone()]);
            }
            _ => return None,
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use SceneCommand::*;

    fn upload(id: &str) -> SceneCommand {
        UploadTexture {
            resource_id: id.into(),
            frame: TextureFrame::from_vec(1, 1, vec![24, 51, 32, 128]).unwrap(),
        }
    }

    fn sprite(id: &str) -> SceneCommand {
        Sprite {
            id: "slot".into(),
            texture_id: id.into(),
            source: Some(RectI::new(0, 0, 1, 1)),
            destination: RectI::new(0, 0, 1, 1),
            opacity: 1.0,
            blend: BlendMode::Alpha,
        }
    }

    #[test]
    fn hosted_camera_is_applied_after_the_local_transform() {
        let local = Transform2D {
            tx: 17.,
            ty: 42.,
            ..Transform2D::IDENTITY
        };
        let camera = Transform2D {
            m11: 2.,
            m22: 2.,
            tx: 9.,
            ..Transform2D::IDENTITY
        };
        let cmd = sprite("art");
        let original = [
            SetCamera { transform: camera },
            PushTransform { transform: local },
            cmd.clone(),
            PopTransform,
        ];
        assert_eq!(
            lower(&original, false).unwrap(),
            [
                PushTransform { transform: local },
                PushTransform { transform: camera },
                cmd,
                PopTransform,
                PopTransform,
            ]
        );
        let unsupported = CrossfadeSprite {
            id: "fade".into(),
            previous_texture_id: "before".into(),
            current_texture_id: "after".into(),
            source: None,
            destination: RectI::new(0, 0, 10, 10),
            opacity: 1.,
            progress: 0.3,
        };
        assert!(lower(&[unsupported], true).is_none());
    }

    #[test]
    fn hosted_resource_history_cancels_skipped_uploads() {
        let mut cache = Pending::default();
        let release = |name: &str| ReleaseResource {
            resource_id: name.into(),
        };
        cache.observe(&[upload("transient"), upload("next"), sprite("next")]);
        cache.observe(&[release("old"), release("transient")]);
        let mut commands = vec![sprite("next")];
        cache.prepend(&mut commands);
        assert_eq!(commands, [release("old"), upload("next"), sprite("next")]);
        assert!(cache.0.is_empty());
    }

    #[test]
    fn hosted_asset_registration_keeps_original_sprite_crop() {
        let id = "cmvs.surface.7";
        let canvas = StageCanvas::new(Extent2D::new(960, 540), Extent2D::new(3840, 2160)).unwrap();
        let mut commands = vec![
            upload(id),
            upload("cmvs.dynamic.1"),
            PushTransform {
                transform: Transform2D {
                    m11: 1.5,
                    m22: 0.5,
                    ..Transform2D::IDENTITY
                },
            },
            PushTransform {
                transform: canvas.logical_to_raster_transform(),
            },
            sprite(id),
            sprite("cmvs.dynamic.1"),
            PopTransform,
            PopTransform,
        ];
        let original = commands.clone();
        let mut calls = 0;
        register_surfaces::<std::io::Error>(
            canvas,
            &mut commands,
            |name, source, _, target, flags| {
                calls += 1;
                assert_eq!(name, id);
                assert_eq!((source.width, source.height), (1, 1));
                assert_eq!((target.width, target.height), (6, 2));
                assert_eq!(flags, abi::GPU_ASSET_FILTER_ALPHA_SAFE);
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(commands, original[1..]);
    }

    // This exercises the actual V1 wire encoder and the V2 native-raster escape.
    // No VM or audio device is opened. The host intentionally declines readback
    // so the save path must replay the retained original texture offscreen.
    #[test]
    #[ignore = "requires a hardware GPU for CMVS intermediate passes"]
    fn hosted_wire_switches_between_independent_sprites_and_native_passes() {
        use shinki_emu_sdk::gpu_scene::{decode, decode_asset_scale, decode_raster};
        use std::ffi::c_void;
        #[derive(Default)]
        struct Probe {
            uploads: u32,
            raster: Vec<u64>,
            scenes: Vec<u64>,
            destroyed: bool,
        }
        unsafe extern "C" fn create(
            _: *mut c_void,
            _: u64,
            id: *mut u64,
            _: *mut abi::Error,
        ) -> abi::Status {
            unsafe { id.write(1) };
            abi::OK
        }
        unsafe extern "C" fn scene(
            ctx: *mut c_void,
            _: u64,
            frame: *const abi::GpuSceneFrameV1,
            _: *mut abi::Error,
        ) -> abi::Status {
            let probe = unsafe { &mut *ctx.cast::<Probe>() };
            let input = unsafe { &*frame };
            let mut commands = Vec::new();
            if let Err(status) = unsafe { decode(input, &mut commands) } {
                return status;
            }
            if input.logical.width != 1
                || input.raster.width != 4
                || commands.iter().any(|c| matches!(c, UploadTexture { .. }))
            {
                return abi::INVALID_ARGUMENT;
            }
            probe.scenes.push(input.sequence);
            abi::OK
        }
        unsafe extern "C" fn raster(
            ctx: *mut c_void,
            _: u64,
            frame: *const abi::GpuRasterFrameV2,
            _: *mut abi::Error,
        ) -> abi::Status {
            let input = unsafe { &*frame };
            if let Err(status) = unsafe { decode_raster(input) } {
                return status;
            }
            unsafe { &mut *ctx.cast::<Probe>() }
                .raster
                .push(input.sequence);
            abi::OK
        }
        unsafe extern "C" fn capture(
            _: *mut c_void,
            _: u64,
            _: *mut u8,
            _: usize,
            _: *mut abi::Error,
        ) -> abi::Status {
            abi::UNSUPPORTED
        }
        unsafe extern "C" fn destroy(ctx: *mut c_void, _: u64) {
            unsafe { &mut *ctx.cast::<Probe>() }.destroyed = true;
        }
        unsafe extern "C" fn register(
            ctx: *mut c_void,
            _: u64,
            req: *const abi::GpuAssetScaleRequestV3,
            _: *mut abi::Error,
        ) -> abi::Status {
            let Ok(asset) = (unsafe { decode_asset_scale(&*req) }) else {
                return abi::INVALID_ARGUMENT;
            };
            if asset.resource != "cmvs.surface.1"
                || asset.target.width != 4
                || asset.source.width != 1
                || asset.flags != abi::GPU_ASSET_FILTER_ALPHA_SAFE
            {
                return abi::INVALID_ARGUMENT;
            }
            unsafe { &mut *ctx.cast::<Probe>() }.uploads += 1;
            abi::OK
        }
        let mut probe = Probe::default();
        let gpu = abi::GpuSceneServiceV2 {
            base: abi::GpuSceneServiceV1 {
                version: abi::GPU_SCENE_VERSION,
                size: std::mem::size_of::<abi::GpuSceneServiceV2>() as u32,
                context: std::ptr::from_mut(&mut probe).cast(),
                create: Some(create),
                submit: Some(scene),
                capture: Some(capture),
                destroy: Some(destroy),
            },
            present_raster: Some(raster),
        };
        let filter = abi::AssetUpscaleV1 {
            register_filtered_asset: Some(register),
        };
        let services = [
            abi::ServiceEntry::new(abi::GPU_SCENE_SERVICE, 1, &gpu),
            abi::ServiceEntry::new(abi::ASSET_UPSCALE_SERVICE, 1, &filter),
        ];
        let mut request: abi::OpenRequest = unsafe { std::mem::zeroed() };
        request.header = abi::Header::of::<abi::OpenRequest>();
        request.session_epoch = 7;
        request.services = services.as_ptr();
        request.service_count = services.len();
        let host = unsafe { GpuSceneHost::from_request(&request) }
            .unwrap()
            .unwrap();
        let mut renderer = CmvsScene::new(crate::scene::tests::gpu_instance()).unwrap();
        renderer.resize_raster(4, 4).unwrap();
        let initial = renderer.clear(1, 1).unwrap();
        renderer.attach_display(Some(host), &initial).unwrap();
        let id = "cmvs.surface.1";
        let run = |renderer: &mut CmvsScene, commands| {
            let map = renderer.draw_mapping(1, 1, None).unwrap();
            renderer.draw_mapped(map, commands, true).unwrap()
        };
        assert!(run(&mut renderer, vec![upload(id), sprite(id)]).is_none());
        let snapshot = renderer.capture_hosted().unwrap().unwrap();
        assert_eq!(snapshot.len(), 4 * 4 * 4);
        assert!(snapshot[0] > 0);
        // Native crossfades retain the same sprite uploaded while the
        // compatibility renderer was dormant.
        let transition = CrossfadeSprite {
            id: "fade".into(),
            previous_texture_id: id.into(),
            current_texture_id: id.into(),
            source: Some(RectI::new(0, 0, 1, 1)),
            destination: RectI::new(0, 0, 1, 1),
            progress: 0.5,
            opacity: 1.,
        };
        let fallback = run(&mut renderer, vec![transition]).unwrap();
        assert!(fallback.rgba8.as_ref()[0] > 0);
        assert!(run(&mut renderer, vec![sprite(id)]).is_none());
        drop(renderer);
        assert_eq!(probe.uploads, 1);
        assert_eq!(probe.scenes, [2, 4]);
        assert_eq!(probe.raster, [1, 3]);
        assert!(probe.destroyed);
    }
}
