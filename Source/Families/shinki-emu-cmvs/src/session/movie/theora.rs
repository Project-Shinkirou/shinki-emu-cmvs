//! CMVS separates Vorbis from Theora in MGV1. Consume the video-only
//! logical stream a packet at a time on the owning browser Worker.
use super::MovieFrame;
use ogg::reading::PacketReader;
use oxideav_theora::{
    FrameDecoder, PixelFormat, decode_identification_header, decode_setup_header,
};
use shinki_emu_sdk::CoreError;
use std::io::Cursor;
type Reader = PacketReader<Cursor<Vec<u8>>>;
pub(super) struct Video {
    reader: Reader,
    decoder: FrameDecoder,
    serial: u32,
    sequence: u64,
}
fn invalid() -> CoreError {
    CoreError::invalid("CMVS_WEB_THEORA", "Invalid or oversized MGV1 Theora stream")
}
impl Video {
    pub(super) fn open(bytes: &[u8]) -> Result<Self, CoreError> {
        if bytes.len() > 32 << 20 {
            return Err(invalid());
        }
        let mut reader = PacketReader::new(Cursor::new(bytes.to_vec()));
        let mut header = || {
            reader
                .read_packet()
                .map_err(|_| invalid())?
                .ok_or_else(invalid)
        };
        let first = header()?;
        let serial = first.stream_serial();
        let ident = decode_identification_header(&first.data).map_err(|_| invalid())?;
        if u64::from(ident.coded_width()) * u64::from(ident.coded_height()) > 2048 * 2048
            || ident.picw == 0
            || ident.pich == 0
            || u32::from(ident.picx) + ident.picw > ident.coded_width()
            || u32::from(ident.picy) + ident.pich > ident.coded_height()
        {
            return Err(invalid());
        }
        let comment = header()?;
        let setup = header()?;
        if comment.stream_serial() != serial
            || setup.stream_serial() != serial
            || !comment.data.starts_with(b"\x81theora")
        {
            return Err(invalid());
        }
        let setup = decode_setup_header(&setup.data).map_err(|_| invalid())?;
        let mut decoder = FrameDecoder::new(ident, setup).map_err(|_| invalid())?;
        decoder.set_threads(1);
        Ok(Self {
            reader,
            decoder,
            serial,
            sequence: 0,
        })
    }
    pub(super) fn next(&mut self) -> Result<Option<(u64, MovieFrame)>, CoreError> {
        let Some(packet) = self.reader.read_packet().map_err(|_| invalid())? else {
            return Ok(None);
        };
        if packet.stream_serial() != self.serial || packet.data.len() > 8 << 20 {
            return Err(invalid());
        }
        self.decoder
            .decode_frame_in_place(&packet.data)
            .map_err(|_| invalid())?;
        let image = self.decoder.reference_store();
        let info = self.decoder.ident();
        let (sx, sy) = match info.pf {
            PixelFormat::Yuv420 => (2, 2),
            PixelFormat::Yuv422 => (2, 1),
            PixelFormat::Yuv444 => (1, 1),
        };
        let (width, height) = (info.picw, info.pich);
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        // Theora crops in bottom-up coded space. Convert limited BT.601 to RGBA.
        for row in (0..height as usize).rev() {
            let y = row + usize::from(info.picy);
            for col in 0..width as usize {
                let x = col + usize::from(info.picx);
                let y8 =
                    298 * (i32::from(image.previous_y[y * image.dims_y.width as usize + x]) - 16);
                let uv = (y / sy) * image.dims_c.width as usize + x / sx;
                let u = i32::from(image.previous_cb[uv]) - 128;
                let v = i32::from(image.previous_cr[uv]) - 128;
                let channel = |delta: i32| ((y8 + delta + 128) >> 8).clamp(0, 255) as u8;
                rgba.extend([
                    channel(409 * v),
                    channel(-100 * u - 208 * v),
                    channel(516 * u),
                    255,
                ]);
            }
        }
        let sequence = self.sequence;
        self.sequence += 1;
        Ok(Some((
            sequence,
            MovieFrame {
                width,
                height,
                rgba8: rgba.into(),
            },
        )))
    }
    pub(super) fn close(self) -> Result<(), CoreError> {
        Ok(())
    }
}
