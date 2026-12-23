//! Same retained scene commands as the native offscreen target.
use roukaku_media_core::{
    CpuRendererProvider, HeadlessRenderer, MediaError, RenderTargetFormat, Renderer2DProvider,
    RendererCreateRequest, SceneCommand,
};
use roukaku_platform::SceneFrame;
use shinki_emu_abi::Extent;

#[derive(Default)]
pub(super) struct SceneOutput(Option<(u32, u32, HeadlessRenderer)>);
impl SceneOutput {
    pub(super) fn rebuild(&self) -> Result<Self, MediaError> {
        Ok(Self::default())
    }
    pub(super) fn validate_raster(&self, e: Extent) -> Result<(), MediaError> {
        if e.width == 0 || e.height == 0 || u64::from(e.width) * u64::from(e.height) > 4096 * 4096 {
            return Err(MediaError::message("CMVS raster budget exceeded"));
        }
        Ok(())
    }
    pub(super) fn submit(
        &mut self,
        frame: &SceneFrame,
        _: Extent,
    ) -> Result<Option<Vec<u8>>, MediaError> {
        self.validate_raster(Extent {
            width: frame.width,
            height: frame.height,
        })?;
        if self
            .0
            .as_ref()
            .is_none_or(|(w, h, _)| (*w, *h) != (frame.width, frame.height))
        {
            let mut renderer = CpuRendererProvider.create(RendererCreateRequest {
                width: frame.width,
                height: frame.height,
                format: RenderTargetFormat::Rgba8Srgb,
                profile: "cmvs".into(),
            })?;
            if let Some((_, _, previous)) = &self.0 {
                renderer.submit_frame(&previous.retained_resource_commands())?
            }
            self.0 = Some((frame.width, frame.height, renderer));
        }
        let renderer = &mut self.0.as_mut().unwrap().2;
        let mut commands = Vec::with_capacity(frame.commands.len() + 1);
        commands.push(SceneCommand::clear(frame.clear_rgba));
        commands.extend_from_slice(&frame.commands);
        Ok(Some(renderer.capture_frame(&commands)?.bytes))
    }
}
