//! Décodage H.264 par Media Foundation (fourni avec Windows).

use std::{mem::ManuallyDrop, time::Duration};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D10::ID3D10Multithread,
            Direct3D11::{
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
                ID3D11Device,
            },
        },
        Media::MediaFoundation::*,
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
    },
    core::{Interface, Result},
};

/// Image NV12 : `stride * rows` octets de luminance, puis la chrominance.
pub struct Picture {
    pub data: Vec<u8>,
    pub stride: usize,
    pub rows: usize,
    pub width: usize,
    pub height: usize,
    pub bt709: bool,
    pub full_range: bool,
}

#[derive(Clone, Copy, Default)]
struct Layout {
    stride: usize,
    rows: usize,
    width: usize,
    height: usize,
    bt709: bool,
    full_range: bool,
}

pub struct Decoder {
    mft: IMFTransform,
    layout: Layout,
    time: i64,
    /// Doit vivre aussi longtemps que le décodeur.
    _gpu: Option<IMFDXGIDeviceManager>,
}

/// Prépare la carte graphique pour le décodage matériel.
fn gpu() -> Result<IMFDXGIDeviceManager> {
    unsafe {
        let mut device: Option<ID3D11Device> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        let device = device.ok_or(windows::core::Error::from(MF_E_UNEXPECTED))?;
        let _ = device.cast::<ID3D10Multithread>()?.SetMultithreadProtected(true);
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or(windows::core::Error::from(MF_E_UNEXPECTED))?;
        manager.ResetDevice(&device, token)?;
        Ok(manager)
    }
}

impl Decoder {
    /// À créer et utiliser sur un seul et même thread. `hardware` utilise la
    /// carte graphique ; en cas d'échec, recommencer sans.
    pub fn new(hardware: bool) -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            let mft: IMFTransform = CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            // Rendre chaque image immédiatement au lieu d'en garder plusieurs.
            mft.GetAttributes()?.SetUINT32(&MF_LOW_LATENCY, 1)?;
            let gpu = if hardware {
                let g = gpu()?;
                mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, g.as_raw() as usize)?;
                Some(g)
            } else {
                None
            };
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            mft.SetInputType(0, &input, 0)?;
            let mut d = Self { mft, layout: Layout::default(), time: 0, _gpu: gpu };
            d.choose_output()?;
            d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            Ok(d)
        }
    }

    fn choose_output(&mut self) -> Result<()> {
        unsafe {
            for i in 0.. {
                let t = self.mft.GetOutputAvailableType(0, i)?;
                if t.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                self.mft.SetOutputType(0, &t, 0)?;
                let size = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
                let (w, rows) = ((size >> 32) as usize, size as u32 as usize);
                let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w, |s| s as i32 as usize);
                // MFVideoArea : décalages x et y (4 octets chacun), puis largeur et hauteur.
                let mut area = [0u8; 16];
                let (width, height) = match t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None) {
                    Ok(()) => {
                        let at = |i: usize| u32::from_le_bytes(area[i..i + 4].try_into().unwrap()) as usize;
                        (at(8).min(w), at(12).min(rows))
                    }
                    Err(_) => (w, rows),
                };
                let matrix = t.GetUINT32(&MF_MT_YUV_MATRIX).ok();
                self.layout = Layout {
                    stride,
                    rows,
                    width,
                    height,
                    bt709: matrix.map_or(width.min(height) >= 720, |m| m == MFVideoTransferMatrix_BT709.0 as u32),
                    full_range: t
                        .GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE)
                        .is_ok_and(|r| r == MFNominalRange_0_255.0 as u32),
                };
                break;
            }
            Ok(())
        }
    }

    /// Décode une image encodée et passe à `out` les images prêtes.
    pub fn decode(&mut self, data: &[u8], mut out: impl FnMut(Picture)) -> Result<()> {
        unsafe {
            let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(data.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(self.time)?;
            self.time += Duration::from_millis(10).as_nanos() as i64 / 100;
            if let Err(e) = self.mft.ProcessInput(0, &sample, 0) {
                if e.code() != MF_E_NOTACCEPTING {
                    return Err(e);
                }
                self.drain(&mut out)?;
                self.mft.ProcessInput(0, &sample, 0)?;
            }
            self.drain(&mut out)
        }
    }

    fn drain(&mut self, out: &mut impl FnMut(Picture)) -> Result<()> {
        loop {
            unsafe {
                let info = self.mft.GetOutputStreamInfo(0)?;
                // En décodage matériel, le décodeur fournit lui-même l'image.
                let own = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0;
                let sample = if own {
                    let s = MFCreateSample()?;
                    s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1))?)?;
                    Some(s)
                } else {
                    None
                };
                let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                    pSample: ManuallyDrop::new(sample),
                    ..Default::default()
                }];
                let mut status = 0;
                let result = self.mft.ProcessOutput(0, &mut buffers, &mut status);
                let sample = ManuallyDrop::take(&mut buffers[0].pSample);
                ManuallyDrop::drop(&mut buffers[0].pEvents);
                match result {
                    Ok(()) => {
                        if let Some(s) = sample
                            && let Some(p) = self.picture(&s)?
                        {
                            out(p);
                        }
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.choose_output()?,
                    Err(e) => return Err(e),
                }
            }
        }
    }

    fn picture(&self, sample: &IMFSample) -> Result<Option<Picture>> {
        let l = self.layout;
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut ptr, mut len) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut ptr, None, Some(&mut len))?;
            let data = std::slice::from_raw_parts(ptr, len as usize).to_vec();
            buffer.Unlock()?;
            let complete = l.width > 0 && data.len() >= l.stride * l.rows * 3 / 2;
            Ok(complete.then_some(Picture {
                data,
                stride: l.stride,
                rows: l.rows,
                width: l.width,
                height: l.height,
                bt709: l.bt709,
                full_range: l.full_range,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// MIROTEL_H264=fichier cargo test --release -- --ignored --nocapture
    #[test]
    #[ignore = "demande un fichier H.264"]
    fn decodes_file_without_delay() {
        let file = std::fs::read(std::env::var("MIROTEL_H264").unwrap()).unwrap();
        let units = mirotel_core::h264::access_units(&file);
        let hardware = std::env::var_os("MIROTEL_CPU").is_none();
        let mut d = Decoder::new(hardware).unwrap();
        let (mut shown, mut worst, mut late) = (0, Duration::ZERO, 0);
        let start = Instant::now();
        let mut last = None;
        for u in &units {
            let t = Instant::now();
            let before = shown;
            d.decode(u, |p| {
                shown += 1;
                last = Some((p.width, p.height, p.stride, p.rows, p.bt709, p.full_range));
            })
            .unwrap();
            late += (shown == before) as u32;
            worst = worst.max(t.elapsed());
        }
        println!(
            "carte graphique {hardware} : {} images, {shown} affichées, {late} sans sortie, {:?}/image, pire {worst:?}, {last:?}",
            units.len(),
            start.elapsed() / units.len() as u32
        );
        assert!(late <= 1 && shown + 1 >= units.len());
    }
}
