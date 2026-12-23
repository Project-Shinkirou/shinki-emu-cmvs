use super::*;

pub(super) struct FilteredImage {
    uri: String,
    parameters: [u32; 3],
    key: String,
}

/// `sub_43C2A0` operates on BGRA storage; the public frame is RGBA.
fn changes_pixels(mode: u32) -> bool {
    matches!(mode, 1 | 2 | 17 | 256 | 258 | 512 | 514)
}

pub(super) fn frame(
    textures: &mut TextureCache,
    cache: &mut BTreeMap<CmvsTextureSlot, FilteredImage>,
    parent: CmvsTextureSlot,
    uri: &str,
    parameters: [u32; 3],
    mut source: TextureFrame,
) -> Result<TextureFrame, CoreError> {
    if !changes_pixels(parameters[0]) {
        return Ok(source);
    }
    if let Some(cached) = cache
        .get(&parent)
        .filter(|entry| entry.uri == uri && entry.parameters == parameters)
        && let Some(frame) = textures.get(&cached.key)
    {
        return Ok(frame);
    }
    apply(&mut source, parameters)?;
    let key = format!("cmvs.filtered.{parent:?}");
    textures
        .insert(key.clone(), source.clone())
        .map_err(|_| error("SHINKI_EMU_CMVS_TEXTURE_BUDGET"))?;
    cache.insert(
        parent,
        FilteredImage {
            uri: uri.into(),
            parameters,
            key,
        },
    );
    Ok(source)
}

pub(super) fn apply(frame: &mut TextureFrame, parameters: [u32; 3]) -> Result<(), CoreError> {
    let [mode, color, kernel] = parameters;
    if !changes_pixels(mode) {
        return Ok(());
    }
    let factors = [(color >> 16) as u8, (color >> 8) as u8, color as u8];
    let pixels = frame.rgba8.make_mut_for_update();
    use roukaku_legacy_media::raster_ops::{Tone, filter_rows, tint};
    match mode {
        1 => tint(pixels, Tone::MeanPlusOne, factors),
        2 => tint(pixels, Tone::Multiply, factors),
        17 => tint(pixels, Tone::Luma, factors),
        _ => filter_rows(
            pixels,
            frame.width as usize,
            kernel as u16,
            (kernel >> 16) as u16,
            matches!(mode, 256 | 258),
            matches!(mode, 258 | 514).then_some(factors),
        )
        .map_err(|_| error("SHINKI_EMU_CMVS_IMAGE_FILTER_KERNEL"))?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_tint_and_multiply_use_bgr_parameters_without_changing_alpha() {
        let original = vec![120, 60, 30, 77];
        let mut frame = TextureFrame {
            width: 1,
            height: 1,
            rgba8: original.clone().into(),
        };
        apply(&mut frame, [1, 0x00804020, 0]).unwrap();
        assert_eq!(frame.rgba8.as_slice(), &[35, 17, 8, 77]);
        frame.rgba8 = original.clone().into();
        apply(&mut frame, [2, 0x00ff8040, 0]).unwrap();
        assert_eq!(frame.rgba8.as_slice(), &[239, 60, 15, 77]);
        frame.rgba8 = original.into();
        apply(&mut frame, [17, 0x00ffffff, 0]).unwrap();
        assert_eq!(frame.rgba8.as_slice(), &[73, 73, 73, 77]);
    }
    #[test]
    fn row_filters_use_native_weights_and_clipped_edge_normalization() {
        let data = vec![0, 0, 0, 0, 120, 120, 120, 120, 240, 240, 240, 240];
        let mut weighted = TextureFrame {
            width: 3,
            height: 1,
            rgba8: data.clone().into(),
        };
        apply(&mut weighted, [256, 0, 0x00010001]).unwrap();
        assert_eq!(
            weighted.rgba8.as_slice(),
            &[40, 40, 40, 40, 120, 120, 120, 120, 200, 200, 200, 200]
        );
        let mut box_blur = TextureFrame {
            width: 3,
            height: 1,
            rgba8: data.into(),
        };
        apply(&mut box_blur, [512, 0, 0x00010001]).unwrap();
        assert_eq!(
            box_blur.rgba8.as_slice(),
            &[60, 60, 60, 60, 120, 120, 120, 120, 180, 180, 180, 180]
        );
    }
}
