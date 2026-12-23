use std::ffi::c_void;
use std::mem::{size_of, ManuallyDrop};
use std::ptr;

use windows::core::{Error, Interface, BOOL, IUnknown};
use windows::Win32::Foundation::{
    E_FAIL, HMODULE, HWND, RECT,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor,
    ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView,
    D3D11_BIND_DECODER, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_SDK_VERSION, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_VIDEO_COLOR, D3D11_VIDEO_COLOR_0, D3D11_VIDEO_COLOR_RGBA,
    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_UNKNOWN,
    DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIFactory2, IDXGIOutput, IDXGISwapChain1, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Media::MediaFoundation::{
    ICodecAPI, IMFMediaType, IMFTransform, CLSID_MSH264DecoderMFT, CODECAPI_AVLowLatencyMode,
    MFStartup, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFVideoArea,
    MFVideoFormat_H264, MFVideoFormat_NV12, MFMediaType_Video, MFSTARTUP_LITE,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_GEOMETRIC_APERTURE, MF_MT_MAJOR_TYPE,
    MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE, MF_E_NOTACCEPTING,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_VERSION,
    MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::{
    VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_UI4,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

pub struct VideoRenderer {
    swap_chain: IDXGISwapChain1,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    back_buffer: Option<ID3D11Texture2D>,
    output_view: Option<ID3D11VideoProcessorOutputView>,
    input_texture: Option<ID3D11Texture2D>,
    input_view: Option<ID3D11VideoProcessorInputView>,
    decoder: IMFTransform,
    window_width: u32,
    window_height: u32,
    video_width: u32,
    video_height: u32,
    crop_width: u32,
    crop_height: u32,
    crop_explicit: bool,
    input_stride: u32,
    output_provides_samples: bool,
    output_buffer_size: u32,
}

// COM is initialized with COINIT_MULTITHREADED, D3D11 multithread protection is enabled,
// and all access to the renderer is serialized through the Mutex in main.rs.
unsafe impl Send for VideoRenderer {}

impl VideoRenderer {
    pub fn new(hwnd: HWND) -> Result<Self, Error> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        }

        let mut client_rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            GetClientRect(hwnd, &mut client_rect)?;
        }
        let width = if client_rect.right > client_rect.left {
            (client_rect.right - client_rect.left) as u32
        } else {
            1280
        };
        let height = if client_rect.bottom > client_rect.top {
            (client_rect.bottom - client_rect.top) as u32
        } else {
            720
        };

        let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE(ptr::null_mut()),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device = device.ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let context = context.ok_or_else(|| Error::from_hresult(E_FAIL))?;

        let multithread: ID3D11Multithread = device.cast()?;
        unsafe {
            let _ = multithread.SetMultithreadProtected(true);
        }

        let video_device: ID3D11VideoDevice = device.cast()?;
        let video_context: ID3D11VideoContext = context.cast()?;

        let swap_chain = unsafe {
            let dxgi_device: IDXGIDevice = device.cast()?;
            let adapter = dxgi_device.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let description = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: BOOL(0),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: 0,
            };
            factory.CreateSwapChainForHwnd(
                &device,
                hwnd,
                &description,
                None,
                None::<&IDXGIOutput>,
            )?
        };

        let back_buffer: ID3D11Texture2D = unsafe { swap_chain.GetBuffer(0)? };

        let (enumerator, processor) =
            create_processor(&video_device, width, height, width, height)?;
        let output_view = create_output_view(&video_device, &back_buffer, &enumerator)?;
        set_processor_rects(&video_context, &processor, width, height, width, height);

        let decoder = create_decoder()?;
        let (output_provides_samples, output_buffer_size) =
            match unsafe { decoder.GetOutputStreamInfo(0).ok() } {
                Some(stream_info) => (
                    (stream_info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0,
                    if stream_info.cbSize > 0 {
                        stream_info.cbSize
                    } else {
                        width * height * 3 / 2
                    },
                ),
                None => (false, width * height * 3 / 2),
            };

        Ok(Self {
            swap_chain,
            device,
            context,
            video_device,
            video_context,
            enumerator,
            processor,
            back_buffer: Some(back_buffer),
            output_view: Some(output_view),
            input_texture: None,
            input_view: None,
            decoder,
            window_width: width,
            window_height: height,
            video_width: width,
            video_height: height,
            crop_width: width,
            crop_height: height,
            crop_explicit: false,
            input_stride: width,
            output_provides_samples,
            output_buffer_size,
        })
    }

    pub fn push_annex_b(&mut self, access_unit: &[u8], pts_hns: i64) -> Result<(), Error> {
        if access_unit.is_empty() {
            return Ok(());
        }

        let length = u32::try_from(access_unit.len())
            .map_err(|_| Error::from_hresult(E_FAIL))?;
        let sample = unsafe {
            let buffer = MFCreateMemoryBuffer(length)?;
            let mut destination: *mut u8 = ptr::null_mut();
            buffer.Lock(&mut destination, None, None)?;
            if !destination.is_null() {
                ptr::copy_nonoverlapping(access_unit.as_ptr(), destination, access_unit.len());
            }
            buffer.Unlock()?;
            buffer.SetCurrentLength(length)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(pts_hns)?;
            sample.SetSampleDuration(1_666_667)?;
            sample
        };

        let result = unsafe { self.decoder.ProcessInput(0, &sample, 0) };
        if let Err(error) = result {
            if error.code() == MF_E_NOTACCEPTING {
                self.drain_output_frames()?;
                unsafe {
                    self.decoder.ProcessInput(0, &sample, 0)?;
                }
            } else {
                return Err(error);
            }
        }

        self.drain_output_frames()
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), Error> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        if width == self.window_width && height == self.window_height {
            return Ok(());
        }

        self.output_view = None;
        self.back_buffer = None;
        unsafe {
            self.context.ClearState();
            self.context.Flush();
            self.swap_chain.ResizeBuffers(
                2,
                width,
                height,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
        }
        self.window_width = width;
        self.window_height = height;
        let back_buffer: ID3D11Texture2D = unsafe { self.swap_chain.GetBuffer(0)? };
        self.back_buffer = Some(back_buffer);
        self.rebuild_processor()?;
        if self.input_view.is_some() {
            self.blit_and_present()?;
        }
        Ok(())
    }

    fn rebuild_processor(&mut self) -> Result<(), Error> {
        let (enumerator, processor) = create_processor(
            &self.video_device,
            self.video_width,
            self.video_height,
            self.window_width,
            self.window_height,
        )?;
        let back_buffer = self
            .back_buffer
            .as_ref()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let output_view = create_output_view(&self.video_device, back_buffer, &enumerator)?;
        let input_view = match self.input_texture.as_ref() {
            Some(texture) => Some(create_input_view(
                &self.video_device,
                texture,
                &enumerator,
            )?),
            None => None,
        };
        set_processor_rects(
            &self.video_context,
            &processor,
            self.crop_width,
            self.crop_height,
            self.window_width,
            self.window_height,
        );

        self.enumerator = enumerator;
        self.processor = processor;
        self.output_view = Some(output_view);
        self.input_view = input_view;
        Ok(())
    }

    fn refresh_output_format(&mut self) -> Result<(), Error> {
        let _ = select_nv12_output_type(&self.decoder);
        let media_type = unsafe { self.decoder.GetOutputCurrentType(0)? };
        let (width, height) = match unsafe { media_type.GetUINT64(&MF_MT_FRAME_SIZE) } {
            Ok(frame_size) => (
                (frame_size >> 32) as u32,
                (frame_size & 0xFFFF_FFFF) as u32,
            ),
            Err(_) => (self.video_width, self.video_height),
        };
        if width == 0 || height == 0 {
            return Err(Error::from_hresult(E_FAIL));
        }

        let stride = unsafe { media_type.GetUINT32(&MF_MT_DEFAULT_STRIDE).ok() }
            .map(|value| (value as i32).unsigned_abs())
            .filter(|value| *value > 0)
            .unwrap_or(width);

        let aperture = aperture_crop_size(&media_type);
        let stream_info = unsafe { self.decoder.GetOutputStreamInfo(0)? };
        self.output_provides_samples =
            (stream_info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;
        self.output_buffer_size = stream_info.cbSize.max(width * height * 3 / 2);

        if width != self.video_width || height != self.video_height || self.input_texture.is_none()
        {
            self.configure_video(width, height, stride)?;
        } else {
            self.input_stride = stride;
        }

        if let Some((crop_width, crop_height)) = aperture {
            self.set_content_size(crop_width, crop_height);
        } else if !self.crop_explicit {
            self.set_content_size(width, height);
        }
        Ok(())
    }

    fn configure_video(&mut self, width: u32, height: u32, stride: u32) -> Result<(), Error> {
        let description = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_DECODER.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture: Option<ID3D11Texture2D> = None;
        unsafe {
            self.device
                .CreateTexture2D(&description, None, Some(&mut texture))?;
        }
        self.input_texture = Some(texture.ok_or_else(|| Error::from_hresult(E_FAIL))?);
        self.video_width = width;
        self.video_height = height;
        self.input_stride = stride;
        if self.crop_explicit {
            self.crop_width = self.crop_width.clamp(1, width.max(1));
            self.crop_height = self.crop_height.clamp(1, height.max(1));
        } else {
            self.crop_width = width;
            self.crop_height = height;
        }
        self.rebuild_processor()
    }

    pub fn set_content_size(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        let (crop_width, crop_height) = if self.input_texture.is_some() {
            (
                width.clamp(1, self.video_width.max(1)),
                height.clamp(1, self.video_height.max(1)),
            )
        } else {
            (width, height)
        };
        self.crop_explicit = true;
        if crop_width != self.crop_width || crop_height != self.crop_height {
            self.crop_width = crop_width;
            self.crop_height = crop_height;
            if self.input_texture.is_some() {
                set_processor_rects(
                    &self.video_context,
                    &self.processor,
                    self.crop_width,
                    self.crop_height,
                    self.window_width,
                    self.window_height,
                );
            }
        }
    }

    pub fn content_size(&self) -> (u32, u32) {
        (self.crop_width, self.crop_height)
    }

    fn drain_output_frames(&mut self) -> Result<(), Error> {
        loop {
            let sample = if self.output_provides_samples {
                None
            } else {
                Some(self.create_output_sample()?)
            };

            let mut output = MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(sample),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            };
            let mut status = 0u32;
            let result = unsafe {
                self.decoder
                    .ProcessOutput(0, std::slice::from_mut(&mut output), &mut status)
            };
            let output_sample = unsafe { ManuallyDrop::take(&mut output.pSample) };
            let events = unsafe { ManuallyDrop::take(&mut output.pEvents) };
            drop(events);

            match result {
                Ok(()) => {
                    if let Some(output_sample) = output_sample {
                        self.render_sample(&output_sample)?;
                    }
                }
                Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                    drop(output_sample);
                    break;
                }
                Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    drop(output_sample);
                    self.refresh_output_format()?;
                }
                Err(error) => {
                    drop(output_sample);
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    fn create_output_sample(&self) -> Result<windows::Win32::Media::MediaFoundation::IMFSample, Error> {
        unsafe {
            let buffer = MFCreateMemoryBuffer(self.output_buffer_size.max(1))?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            Ok(sample)
        }
    }

    fn render_sample(
        &mut self,
        sample: &windows::Win32::Media::MediaFoundation::IMFSample,
    ) -> Result<(), Error> {
        if self.input_texture.is_none() {
            self.refresh_output_format()?;
        }

        let buffer = unsafe { sample.ConvertToContiguousBuffer()? };
        let texture = self
            .input_texture
            .as_ref()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let mut data: *mut u8 = ptr::null_mut();
        unsafe {
            buffer.Lock(&mut data, None, None)?;
            if !data.is_null() {
                self.context.UpdateSubresource(
                    texture,
                    0,
                    None,
                    data as *const c_void,
                    self.input_stride,
                    0,
                );
            }
            buffer.Unlock()?;
        }

        self.blit_and_present()
    }

    fn blit_and_present(&mut self) -> Result<(), Error> {
        let input_view = self
            .input_view
            .as_ref()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let output_view = self
            .output_view
            .as_ref()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;

        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: BOOL(1),
            OutputIndex: 0,
            InputFrameOrField: 0,
            PastFrames: 0,
            FutureFrames: 0,
            ppPastSurfaces: ptr::null_mut(),
            pInputSurface: ManuallyDrop::new(Some(input_view.clone())),
            ppFutureSurfaces: ptr::null_mut(),
            ppPastSurfacesRight: ptr::null_mut(),
            pInputSurfaceRight: ManuallyDrop::new(None),
            ppFutureSurfacesRight: ptr::null_mut(),
        };

        let result = unsafe {
            self.video_context.VideoProcessorBlt(
                &self.processor,
                output_view,
                0,
                std::slice::from_ref(&stream),
            )
        };
        unsafe {
            drop(ManuallyDrop::take(&mut stream.pInputSurface));
        }
        result?;

        unsafe {
            self.swap_chain.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }
}

fn create_decoder() -> Result<IMFTransform, Error> {
    unsafe {
        let decoder: IMFTransform =
            CoCreateInstance(&CLSID_MSH264DecoderMFT, None::<&IUnknown>, CLSCTX_INPROC_SERVER)?;

        let codec_api: ICodecAPI = decoder.cast()?;
        let low_latency = variant_ui4(1);
        codec_api.SetValue(&CODECAPI_AVLowLatencyMode, &low_latency)?;

        let input_type = MFCreateMediaType()?;
        input_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        input_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        decoder.SetInputType(0, &input_type, 0)?;

        let _ = select_nv12_output_type(&decoder);

        Ok(decoder)
    }
}

fn select_nv12_output_type(decoder: &IMFTransform) -> bool {
    let mut index = 0u32;
    loop {
        let available = match unsafe { decoder.GetOutputAvailableType(0, index) } {
            Ok(media_type) => media_type,
            Err(_) => return false,
        };

        if let Ok(subtype) = unsafe { available.GetGUID(&MF_MT_SUBTYPE) } {
            if subtype == MFVideoFormat_NV12 {
                let _ = unsafe { decoder.SetOutputType(0, &available, 0) };
                return true;
            }
        }

        index += 1;
    }
}

fn aperture_crop_size(media_type: &IMFMediaType) -> Option<(u32, u32)> {
    let keys = [MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_GEOMETRIC_APERTURE];
    for key in &keys {
        let size = match unsafe { media_type.GetBlobSize(key) } {
            Ok(size) if size >= size_of::<MFVideoArea>() as u32 => size,
            _ => continue,
        };
        let mut bytes = vec![0u8; size as usize];
        if unsafe { media_type.GetBlob(key, &mut bytes, None) }.is_err() {
            continue;
        }
        let area = unsafe { ptr::read_unaligned(bytes.as_ptr().cast::<MFVideoArea>()) };
        let width = area.Area.cx as u32;
        let height = area.Area.cy as u32;
        if width > 0 && height > 0 {
            return Some((width, height));
        }
    }
    None
}

fn variant_ui4(value: u32) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_UI4,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 { ulVal: value },
            }),
        },
    }
}

fn create_processor(
    video_device: &ID3D11VideoDevice,
    input_width: u32,
    input_height: u32,
    output_width: u32,
    output_height: u32,
) -> Result<(ID3D11VideoProcessorEnumerator, ID3D11VideoProcessor), Error> {
    let frame_rate = DXGI_RATIONAL {
        Numerator: 60,
        Denominator: 1,
    };
    let description = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: frame_rate,
        InputWidth: input_width,
        InputHeight: input_height,
        OutputFrameRate: frame_rate,
        OutputWidth: output_width,
        OutputHeight: output_height,
        Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    };

    unsafe {
        let enumerator = video_device.CreateVideoProcessorEnumerator(&description)?;
        let processor = video_device.CreateVideoProcessor(&enumerator, 0)?;
        Ok((enumerator, processor))
    }
}

fn create_output_view(
    video_device: &ID3D11VideoDevice,
    back_buffer: &ID3D11Texture2D,
    enumerator: &ID3D11VideoProcessorEnumerator,
) -> Result<ID3D11VideoProcessorOutputView, Error> {
    let description = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
        },
    };
    let mut view: Option<ID3D11VideoProcessorOutputView> = None;
    unsafe {
        video_device.CreateVideoProcessorOutputView(
            back_buffer,
            enumerator,
            &description,
            Some(&mut view),
        )?;
    }
    view.ok_or_else(|| Error::from_hresult(E_FAIL))
}

fn create_input_view(
    video_device: &ID3D11VideoDevice,
    texture: &ID3D11Texture2D,
    enumerator: &ID3D11VideoProcessorEnumerator,
) -> Result<ID3D11VideoProcessorInputView, Error> {
    let description = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
        FourCC: 0,
        ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_VPIV {
                MipSlice: 0,
                ArraySlice: 0,
            },
        },
    };
    let mut view: Option<ID3D11VideoProcessorInputView> = None;
    unsafe {
        video_device.CreateVideoProcessorInputView(
            texture,
            enumerator,
            &description,
            Some(&mut view),
        )?;
    }
    view.ok_or_else(|| Error::from_hresult(E_FAIL))
}

fn set_processor_rects(
    video_context: &ID3D11VideoContext,
    processor: &ID3D11VideoProcessor,
    input_width: u32,
    input_height: u32,
    output_width: u32,
    output_height: u32,
) {
    let source = RECT {
        left: 0,
        top: 0,
        right: input_width as i32,
        bottom: input_height as i32,
    };
    let scale = (output_width as f64 / input_width as f64)
        .min(output_height as f64 / input_height as f64);
    let dst_w = ((input_width as f64 * scale).round() as i32)
        .clamp(1, output_width as i32);
    let dst_h = ((input_height as f64 * scale).round() as i32)
        .clamp(1, output_height as i32);
    let left = (output_width as i32 - dst_w) / 2;
    let top = (output_height as i32 - dst_h) / 2;
    let destination = RECT {
        left,
        top,
        right: left + dst_w,
        bottom: top + dst_h,
    };
    let full_output = RECT {
        left: 0,
        top: 0,
        right: output_width as i32,
        bottom: output_height as i32,
    };
    let black = D3D11_VIDEO_COLOR {
        Anonymous: D3D11_VIDEO_COLOR_0 {
            RGBA: D3D11_VIDEO_COLOR_RGBA {
                R: 0.0,
                G: 0.0,
                B: 0.0,
                A: 1.0,
            },
        },
    };
    unsafe {
        video_context.VideoProcessorSetStreamFrameFormat(
            processor,
            0,
            D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        );
        video_context.VideoProcessorSetStreamSourceRect(processor, 0, true, Some(&source));
        video_context.VideoProcessorSetStreamDestRect(processor, 0, true, Some(&destination));
        video_context.VideoProcessorSetOutputTargetRect(processor, true, Some(&full_output));
        video_context.VideoProcessorSetOutputBackgroundColor(processor, false, &black);
    }
}
