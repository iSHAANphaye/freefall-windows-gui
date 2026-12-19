//! JPEG encoding & local target cropping with the Windows Imaging Component:
//! part of Windows, so no third-party encoder/decoder ships in the client.

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR,
    IWICBitmapFrameEncode, IWICImagingFactory, WICBitmapEncoderNoCache, WICDecodeOptions, WICRect,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, IPropertyBag2, PROPBAG2};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_R4};
use windows::core::{GUID, PWSTR, w};

use crate::frame::{Bgra, to_bgr24};

/// Same quality as the macOS client's frames.
pub const QUALITY: f32 = 0.7;

pub struct Jpeg {
    factory: IWICImagingFactory,
}

fn err(what: &str) -> impl Fn(windows::core::Error) -> String + '_ {
    move |e| format!("jpeg: {what}: {e}")
}

impl Jpeg {
    pub fn new() -> Result<Jpeg, String> {
        // SAFETY: COM is initialized on this thread by win::init.
        let factory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(err("factory"))?;
        Ok(Jpeg { factory })
    }

    pub fn encode(&self, img: &Bgra) -> Result<Vec<u8>, String> {
        let (stride, rows) = to_bgr24(img);
        // SAFETY: every pointer below is valid for its call; COM objects are
        // released when they drop.
        unsafe {
            let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).map_err(err("stream"))?;
            let encoder = self
                .factory
                .CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())
                .map_err(err("encoder"))?;
            encoder
                .Initialize(&stream, WICBitmapEncoderNoCache)
                .map_err(err("init"))?;
            let mut frame: Option<IWICBitmapFrameEncode> = None;
            let mut props: Option<IPropertyBag2> = None;
            encoder.CreateNewFrame(&mut frame, &mut props).map_err(err("frame"))?;
            let frame = frame.ok_or("jpeg: no frame")?;
            if let Some(props) = &props {
                let name = w!("ImageQuality");
                let bag = PROPBAG2 {
                    pstrName: PWSTR(name.as_ptr() as *mut u16),
                    ..Default::default()
                };
                let value = VARIANT {
                    Anonymous: VARIANT_0 {
                        Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                            vt: VT_R4,
                            Anonymous: VARIANT_0_0_0 { fltVal: QUALITY },
                            ..Default::default()
                        }),
                    },
                };
                props.Write(1, &bag, &value).map_err(err("quality"))?;
            }
            frame.Initialize(props.as_ref()).map_err(err("frame init"))?;
            frame.SetSize(img.width, img.height).map_err(err("size"))?;
            let mut format: GUID = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut format).map_err(err("format"))?;
            if format != GUID_WICPixelFormat24bppBGR {
                return Err("jpeg: encoder refused 24-bit BGR".into());
            }
            frame.WritePixels(img.height, stride, &rows).map_err(err("pixels"))?;
            frame.Commit().map_err(err("frame commit"))?;
            encoder.Commit().map_err(err("commit"))?;

            read_stream_bytes(&stream)
        }
    }

    /// Decodes `jpeg` and crops a `crop_w × crop_h` box centered around
    /// `(center_x, center_y)` (clamped to image bounds), re-encoding as JPEG.
    pub fn crop_around(
        &self,
        jpeg: &[u8],
        center_x: f64,
        center_y: f64,
        crop_w: u32,
        crop_h: u32,
    ) -> Result<Vec<u8>, String> {
        if jpeg.is_empty() {
            return Err("jpeg: empty input".into());
        }
        // SAFETY: COM pointers and stream buffers remain valid for the duration of the WIC call.
        unsafe {
            let in_stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).map_err(err("in stream"))?;
            let mut written = 0u32;
            in_stream
                .Write(jpeg.as_ptr().cast(), jpeg.len() as u32, Some(&mut written))
                .ok()
                .map_err(err("write in stream"))?;
            in_stream.Seek(0, STREAM_SEEK_SET, None).map_err(err("seek in stream"))?;

            let decoder = self
                .factory
                .CreateDecoderFromStream(&in_stream, std::ptr::null(), WICDecodeOptions(0))
                .map_err(err("decoder"))?;
            let frame = decoder.GetFrame(0).map_err(err("decode frame"))?;
            let mut w = 0u32;
            let mut h = 0u32;
            frame.GetSize(&mut w, &mut h).map_err(err("frame size"))?;
            if w == 0 || h == 0 {
                return Err("jpeg: zero-sized decoded frame".into());
            }

            let cw = crop_w.max(1).min(w);
            let ch = crop_h.max(1).min(h);
            let cx = center_x.round().clamp(0.0, w as f64) as i32;
            let cy = center_y.round().clamp(0.0, h as f64) as i32;
            let x = (cx - (cw as i32) / 2).clamp(0, (w - cw) as i32);
            let y = (cy - (ch as i32) / 2).clamp(0, (h - ch) as i32);

            let clipper = self.factory.CreateBitmapClipper().map_err(err("clipper"))?;
            let rect = WICRect {
                X: x,
                Y: y,
                Width: cw as i32,
                Height: ch as i32,
            };
            clipper.Initialize(&frame, &rect).map_err(err("clipper init"))?;

            let out_stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).map_err(err("out stream"))?;
            let encoder = self
                .factory
                .CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())
                .map_err(err("crop encoder"))?;
            encoder
                .Initialize(&out_stream, WICBitmapEncoderNoCache)
                .map_err(err("crop enc init"))?;
            let mut enc_frame: Option<IWICBitmapFrameEncode> = None;
            encoder
                .CreateNewFrame(&mut enc_frame, std::ptr::null_mut())
                .map_err(err("crop enc frame"))?;
            let enc_frame = enc_frame.ok_or("jpeg: no crop frame")?;
            enc_frame.Initialize(None).map_err(err("crop frame init"))?;
            enc_frame.SetSize(cw, ch).map_err(err("crop size"))?;
            enc_frame.WriteSource(&clipper, std::ptr::null()).map_err(err("write source"))?;
            enc_frame.Commit().map_err(err("crop frame commit"))?;
            encoder.Commit().map_err(err("crop commit"))?;

            read_stream_bytes(&out_stream)
        }
    }
}

unsafe fn read_stream_bytes(stream: &IStream) -> Result<Vec<u8>, String> {
    // SAFETY: valid IStream.
    unsafe {
        let mut stat = STATSTG::default();
        stream.Stat(&mut stat, STATFLAG_NONAME).map_err(err("stat"))?;
        let len = usize::try_from(stat.cbSize).map_err(|_| "jpeg: too large")?;
        stream.Seek(0, STREAM_SEEK_SET, None).map_err(err("seek"))?;
        let mut out = vec![0u8; len];
        let mut read = 0u32;
        stream
            .Read(out.as_mut_ptr().cast(), len as u32, Some(&mut read))
            .ok()
            .map_err(err("read"))?;
        out.truncate(read as usize);
        if out.len() < 4 || out[..2] != [0xFF, 0xD8] {
            return Err("jpeg: encoder wrote no JPEG".into());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win;

    #[test]
    fn crop_around_produces_smaller_valid_jpeg() {
        let _ = win::init();
        let jpeg = Jpeg::new().expect("WIC factory");
        let img = Bgra {
            width: 64,
            height: 64,
            data: vec![0x80; 64 * 64 * 4],
        };
        let encoded = jpeg.encode(&img).expect("encode");
        let cropped = jpeg.crop_around(&encoded, 32.0, 32.0, 24, 24).expect("crop");
        assert!(cropped.starts_with(&[0xFF, 0xD8]));
        assert!(cropped.len() < encoded.len());
    }
}
