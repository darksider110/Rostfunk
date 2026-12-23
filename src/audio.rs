//! Low-latency waveOut AAC-ELD playback and audio endpoint enumeration.

use std::ffi::c_void;
use std::fmt;
use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle};

use rust_airplay::{airplay_db_to_fraction, AudioCodec, AudioConfig, AudioFrame, AudioStream, RenderError};
use rusty_aac::AacDecoder;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, MFEnumDeviceSources, MFShutdown, MFStartup,
    MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_VERSION,
    MFCreateAttributes,
};
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};

pub struct AudioDevice {
    pub id: String,
    pub name: String,
}

// ---------------------------------------------------------------------------
// Selected output endpoint (shared by the renderer and the settings UI)
// ---------------------------------------------------------------------------

fn selected_endpoint_cell() -> &'static Mutex<Option<String>> {
    static CELL: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(None))
}

fn normalize_endpoint(endpoint_id: Option<String>) -> Option<String> {
    endpoint_id
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub fn set_output_device(endpoint_id: Option<String>) {
    let normalized = normalize_endpoint(endpoint_id);
    let mut guard = selected_endpoint_cell()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = normalized;
}

pub fn output_device() -> Option<String> {
    selected_endpoint_cell()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

static VOLUME_BITS: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0f32

pub fn set_volume(fraction: f32) {
    let clamped = if fraction.is_nan() {
        1.0
    } else {
        fraction.clamp(0.0, 1.0)
    };
    VOLUME_BITS.store(clamped.to_bits(), Ordering::Relaxed);
}

fn current_volume() -> f32 {
    f32::from_bits(VOLUME_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0)
}

fn mapped_volume(fraction: f32) -> f32 {
    let fraction = f64::from(fraction).clamp(0.0, 1.0);
    // Convert the normalized fraction to AirPlay's -30..0 dB scale and back
    // through the crate's own mapping, then clamp the resulting gain.
    let db = -30.0 + 30.0 * fraction;
    (airplay_db_to_fraction(db) as f32).clamp(0.0, 1.0)
}

// ---------------------------------------------------------------------------
// Device enumeration:
// 1. MFEnumDeviceSources path with the AUDREND device type.
// 2. Core Audio MMDevice fallback (minimal local COM declarations).
// ---------------------------------------------------------------------------

// The windows crate does not export an AUDREND source-type constant; keep the
// name local and fall back to the enumerator below if MF returns no devices.
const MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDREND_GUID: GUID = GUID::from_u128(0);
const MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDREND_ENDPOINT_ID: GUID =
    GUID::from_u128(0x30da9258_feb9_47a7_a453_763a7a8e1c5f);

fn attribute_string(attrs: &IMFActivate, key: &GUID) -> String {
    let len = match unsafe { attrs.GetStringLength(key) } {
        Ok(len) => len,
        Err(_) => return String::new(),
    };
    if len == 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; len as usize + 1];
    if unsafe { attrs.GetString(key, &mut buffer, None) }.is_err() {
        return String::new();
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

fn enumerate_mf_devices() -> Vec<AudioDevice> {
    let mut devices = Vec::new();
    unsafe {
        let _ = MFStartup(MF_VERSION, 0);
    }
    let mut created: Option<IMFAttributes> = None;
    if unsafe { MFCreateAttributes(&mut created, 1) }.is_ok() {
        if let Some(attributes) = created {
            let set = unsafe {
                attributes.SetGUID(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDREND_GUID,
                )
            };
            if set.is_ok() {
                let mut raw: *mut Option<IMFActivate> = ptr::null_mut();
                let mut count = 0u32;
                if unsafe { MFEnumDeviceSources(&attributes, &mut raw, &mut count) }.is_ok()
                    && !raw.is_null()
                {
                    for index in 0..count as usize {
                        let activate = unsafe { ptr::read(raw.add(index)) };
                        if let Some(activate) = activate {
                            let name =
                                attribute_string(&activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME);
                            let id = attribute_string(
                                &activate,
                                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDREND_ENDPOINT_ID,
                            );
                            if !id.is_empty() {
                                devices.push(AudioDevice {
                                    name: if name.is_empty() { id.clone() } else { name },
                                    id,
                                });
                            }
                        }
                    }
                    unsafe {
                        CoTaskMemFree(Some(raw as *const c_void));
                    }
                }
            }
        }
    }
    unsafe {
        let _ = MFShutdown();
    }
    devices
}

const CLSID_MMDEVICE_ENUMERATOR: GUID =
    GUID::from_u128(0xbcde0395_e52f_467c_8e3d_c4579291692e);
const IID_IMMDEVICE_ENUMERATOR: GUID =
    GUID::from_u128(0xa95664d2_9614_4f35_a746_de8db63617e6);
const PKEY_DEVICE_FRIENDLY_NAME_FMTID: GUID =
    GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0);
const PKEY_DEVICE_FRIENDLY_NAME_PID: u32 = 14;

#[repr(C)]
struct ComBaseVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct ImmDeviceEnumeratorVtbl {
    base: ComBaseVtbl,
    enum_audio_endpoints:
        unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32,
    get_default_audio_endpoint:
        unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32,
    get_device: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut *mut c_void) -> i32,
    register_endpoint_notification_callback:
        unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    unregister_endpoint_notification_callback:
        unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
}

#[repr(C)]
struct ImmDeviceCollectionVtbl {
    base: ComBaseVtbl,
    get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    item: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct ImmDeviceVtbl {
    base: ComBaseVtbl,
    activate: unsafe extern "system" fn(
        *mut c_void,
        *const GUID,
        u32,
        *mut c_void,
        *mut *mut c_void,
    ) -> i32,
    open_property_store:
        unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
    get_id: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32,
    get_state: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
}

#[repr(C)]
struct PropertyKey {
    fmtid: GUID,
    pid: u32,
}

#[repr(C)]
struct RawPropVariant {
    vt: u16,
    _r1: u16,
    _r2: u16,
    _r3: u16,
    value: usize,
    _extra: usize,
}

#[repr(C)]
struct IPropertyStoreVtbl {
    base: ComBaseVtbl,
    get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    get_at: unsafe extern "system" fn(*mut c_void, u32, *mut PropertyKey) -> i32,
    get_value: unsafe extern "system" fn(
        *mut c_void,
        *const PropertyKey,
        *mut RawPropVariant,
    ) -> i32,
    set_value: unsafe extern "system" fn(
        *mut c_void,
        *const PropertyKey,
        *const RawPropVariant,
    ) -> i32,
    commit: unsafe extern "system" fn(*mut c_void) -> i32,
}

struct ComPtr(*mut c_void);

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let vtable = *(self.0 as *mut *const ComBaseVtbl);
                ((*vtable).release)(self.0);
            }
        }
    }
}

#[link(name = "ole32")]
unsafe extern "system" {
    #[link_name = "CoCreateInstance"]
    fn raw_co_create_instance(
        rclsid: *const GUID,
        punkouter: *mut c_void,
        dwclscontext: u32,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> i32;
    #[link_name = "PropVariantClear"]
    fn prop_variant_clear(pvar: *mut c_void) -> i32;
}

unsafe fn create_instance(clsid: &GUID, iid: &GUID) -> Option<ComPtr> {
    let mut raw: *mut c_void = ptr::null_mut();
    let hr = unsafe {
        raw_co_create_instance(
            clsid,
            ptr::null_mut(),
            1, // CLSCTX_INPROC_SERVER
            iid,
            &mut raw,
        )
    };
    if hr >= 0 && !raw.is_null() {
        Some(ComPtr(raw))
    } else {
        None
    }
}

fn pwstr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    unsafe {
        while len < 32768 && *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

fn enumerate_mmdevices() -> Vec<AudioDevice> {
    let mut devices = Vec::new();
    let Some(enumerator) = (unsafe {
        create_instance(&CLSID_MMDEVICE_ENUMERATOR, &IID_IMMDEVICE_ENUMERATOR)
    }) else {
        return devices;
    };
    let mut collection_raw: *mut c_void = ptr::null_mut();
    let hr = unsafe {
        let vtable = *(enumerator.0 as *mut *const ImmDeviceEnumeratorVtbl);
        ((*vtable).enum_audio_endpoints)(enumerator.0, 0, 1, &mut collection_raw)
    };
    if hr < 0 || collection_raw.is_null() {
        return devices;
    }
    let collection = ComPtr(collection_raw);
    let mut count = 0u32;
    let hr = unsafe {
        let vtable = *(collection.0 as *mut *const ImmDeviceCollectionVtbl);
        ((*vtable).get_count)(collection.0, &mut count)
    };
    if hr < 0 {
        return devices;
    }

    for index in 0..count {
        let mut device_raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            let vtable = *(collection.0 as *mut *const ImmDeviceCollectionVtbl);
            ((*vtable).item)(collection.0, index, &mut device_raw)
        };
        if hr < 0 || device_raw.is_null() {
            continue;
        }
        let device = ComPtr(device_raw);

        let mut id_raw: *mut u16 = ptr::null_mut();
        let hr = unsafe {
            let vtable = *(device.0 as *mut *const ImmDeviceVtbl);
            ((*vtable).get_id)(device.0, &mut id_raw)
        };
        if hr < 0 || id_raw.is_null() {
            continue;
        }
        let id = pwstr_to_string(id_raw);
        unsafe {
            CoTaskMemFree(Some(id_raw as *const c_void));
        }
        if id.is_empty() {
            continue;
        }

        let mut name = String::new();
        let mut store_raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            let vtable = *(device.0 as *mut *const ImmDeviceVtbl);
            ((*vtable).open_property_store)(device.0, 0, &mut store_raw)
        };
        if hr >= 0 && !store_raw.is_null() {
            let store = ComPtr(store_raw);
            let key = PropertyKey {
                fmtid: PKEY_DEVICE_FRIENDLY_NAME_FMTID,
                pid: PKEY_DEVICE_FRIENDLY_NAME_PID,
            };
            let mut prop = RawPropVariant {
                vt: 0,
                _r1: 0,
                _r2: 0,
                _r3: 0,
                value: 0,
                _extra: 0,
            };
            let hr = unsafe {
                let vtable = *(store.0 as *mut *const IPropertyStoreVtbl);
                ((*vtable).get_value)(store.0, &key, &mut prop)
            };
            if hr >= 0 {
                if prop.vt == 31 && prop.value != 0 {
                    // VT_LPWSTR
                    name = pwstr_to_string(prop.value as *const u16);
                }
                unsafe {
                    prop_variant_clear(&mut prop as *mut RawPropVariant as *mut c_void);
                }
            }
        }
        if name.is_empty() {
            name = id.clone();
        }
        devices.push(AudioDevice { id, name });
    }
    devices
}

pub fn list_output_devices() -> Vec<AudioDevice> {
    let mf_devices = enumerate_mf_devices();
    if !mf_devices.is_empty() {
        return mf_devices;
    }
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let initialized = hr.0 >= 0;
    if hr.0 < 0 && hr != RPC_E_CHANGED_MODE {
        return Vec::new();
    }
    let devices = enumerate_mmdevices();
    if initialized {
        unsafe {
            CoUninitialize();
        }
    }
    devices
}

// ---------------------------------------------------------------------------
// AAC-ELD AudioSpecificConfig
// ---------------------------------------------------------------------------

struct BitWriter {
    bytes: Vec<u8>,
    current: u8,
    bits: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            current: 0,
            bits: 0,
        }
    }

    fn write(&mut self, value: u32, count: u8) {
        for shift in (0..count).rev() {
            let bit = ((value >> shift) & 1) as u8;
            self.current = (self.current << 1) | bit;
            self.bits += 1;
            if self.bits == 8 {
                self.bytes.push(self.current);
                self.current = 0;
                self.bits = 0;
            }
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.current <<= 8 - self.bits;
            self.bytes.push(self.current);
        }
        self.bytes
    }
}

fn sampling_frequency_index(sample_rate: u32) -> Option<u32> {
    const RATES: [u32; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    RATES
        .iter()
        .position(|rate| *rate == sample_rate)
        .map(|index| index as u32)
}

fn build_aac_eld_config(config: &AudioConfig) -> Vec<u8> {
    let sf_index = sampling_frequency_index(config.sample_rate).unwrap_or(4);
    let channel_config = match config.channels {
        1 => 1u32,
        2 => 2u32,
        other => u32::from(other.min(7)),
    };
    let frame_length_flag = u32::from(config.samples_per_frame == 480);
    let mut writer = BitWriter::new();
    // AOT 39 (escape: 31 + 7)
    writer.write(31, 5);
    writer.write(7, 6);
    writer.write(sf_index, 4);
    writer.write(channel_config, 4);
    writer.write(frame_length_flag, 1);
    writer.write(0, 1); // aacSectionDataResilienceFlag
    writer.write(0, 1); // aacScalefactorDataResilienceFlag
    writer.write(0, 1); // aacSpectralDataResilienceFlag
    writer.write(0, 1); // ldSbrPresentFlag
    writer.write(0, 4); // eldExtType = ELDEXT_TERM
    writer.finish()
}

// ---------------------------------------------------------------------------
// winmm.dll waveOut ring buffer
// ---------------------------------------------------------------------------

const WAVE_MAPPER: u32 = u32::MAX;
const WAVE_FORMAT_PCM: u16 = 1;
const CALLBACK_NULL: u32 = 0;
const WHDR_DONE: u32 = 0x0000_0001;
const WHDR_PREPARED: u32 = 0x0000_0002;
const WAVERR_STILLPLAYING: u32 = 33;
const DRV_QUERYFUNCTIONINSTANCEID: u32 = 0x0800 + 17;
const DRV_QUERYFUNCTIONINSTANCEIDSIZE: u32 = 0x0800 + 18;
const WAVE_BUFFER_COUNT: usize = 24;

#[repr(C, packed(2))]
struct WaveFormatEx {
    w_format_tag: u16,
    n_channels: u16,
    n_samples_per_sec: u32,
    n_avg_bytes_per_sec: u32,
    n_block_align: u16,
    w_bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct WaveHdr {
    lp_data: *mut u8,
    dw_buffer_length: u32,
    dw_bytes_recorded: u32,
    dw_user: usize,
    dw_flags: u32,
    dw_loops: u32,
    lp_next: *mut WaveHdr,
    reserved: usize,
}

#[link(name = "winmm")]
unsafe extern "system" {
    fn waveOutGetNumDevs() -> u32;
    fn waveOutMessage(hwo: *mut c_void, msg: u32, dw1: usize, dw2: usize) -> u32;
    fn waveOutOpen(
        hwo: *mut *mut c_void,
        udevice: u32,
        pwfx: *const WaveFormatEx,
        dwcallback: usize,
        dwinstance: usize,
        fdwopen: u32,
    ) -> u32;
    fn waveOutPrepareHeader(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutUnprepareHeader(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutWrite(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutReset(hwo: *mut c_void) -> u32;
    fn waveOutSetVolume(hwo: *mut c_void, dwvolume: u32) -> u32;
    fn waveOutClose(hwo: *mut c_void) -> u32;
}

struct WaveSlot {
    data: Vec<u8>,
    header: Box<WaveHdr>,
    in_flight: bool,
}

struct WaveOut {
    handle: *mut c_void,
    device_index: u32,
    buffers: Vec<WaveSlot>,
    buffer_size: usize,
    dropped_frames: u64,
}

impl WaveOut {
    fn open(config: &AudioConfig, endpoint: Option<&str>) -> Result<Self, String> {
        let channels = u16::from(config.channels.max(1));
        let block_align = channels * 2;
        let format = WaveFormatEx {
            w_format_tag: WAVE_FORMAT_PCM,
            n_channels: channels,
            n_samples_per_sec: config.sample_rate,
            n_avg_bytes_per_sec: config.sample_rate.saturating_mul(u32::from(block_align)),
            n_block_align: block_align,
            w_bits_per_sample: 16,
            cb_size: 0,
        };

        let mut device_index = WAVE_MAPPER;
        if let Some(endpoint_id) = endpoint {
            match find_wave_out_device(endpoint_id) {
                Some(index) => device_index = index,
                None => eprintln!(
                    "[Rostfunk] waveOut-Gerät für Endpoint {} nicht gefunden, verwende Systemstandard",
                    endpoint_id
                ),
            }
        }

        let mut handle: *mut c_void = ptr::null_mut();
        let mut result = unsafe {
            waveOutOpen(
                &mut handle,
                device_index,
                &format,
                CALLBACK_NULL as usize,
                0,
                CALLBACK_NULL,
            )
        };
        if result != 0 && device_index != WAVE_MAPPER {
            eprintln!(
                "[Rostfunk] waveOutOpen({}) Fehler {}, verwende Systemstandard",
                device_index, result
            );
            device_index = WAVE_MAPPER;
            result = unsafe {
                waveOutOpen(
                    &mut handle,
                    device_index,
                    &format,
                    CALLBACK_NULL as usize,
                    0,
                    CALLBACK_NULL,
                )
            };
        }
        if result != 0 || handle.is_null() {
            return Err(format!("waveOutOpen: {result}"));
        }

        let buffer_size = 4096usize.max(
            usize::from(config.samples_per_frame)
                .saturating_mul(usize::from(block_align))
                .saturating_mul(2),
        );
        let mut buffers = Vec::with_capacity(WAVE_BUFFER_COUNT);
        for _ in 0..WAVE_BUFFER_COUNT {
            let data = vec![0u8; buffer_size];
            let data_ptr = data.as_ptr() as *mut u8;
            let header = Box::new(WaveHdr {
                lp_data: data_ptr,
                dw_buffer_length: 0,
                dw_bytes_recorded: 0,
                dw_user: 0,
                dw_flags: 0,
                dw_loops: 0,
                lp_next: ptr::null_mut(),
                reserved: 0,
            });
            buffers.push(WaveSlot {
                data,
                header,
                in_flight: false,
            });
        }

        let mut output = Self {
            handle,
            device_index,
            buffers,
            buffer_size,
            dropped_frames: 0,
        };
        output.set_volume(current_volume());
        Ok(output)
    }

    fn reclaim(&mut self) {
        let handle = self.handle;
        for slot in &mut self.buffers {
            if slot.in_flight {
                let flags = unsafe { ptr::read_volatile(&slot.header.dw_flags) };
                if flags & WHDR_DONE != 0 {
                    let result = unsafe {
                        waveOutUnprepareHeader(
                            handle,
                            slot.header.as_mut(),
                            size_of::<WaveHdr>() as u32,
                        )
                    };
                    if result != 0 && result != WAVERR_STILLPLAYING {
                        eprintln!("[Rostfunk] waveOutUnprepareHeader Fehler: {result}");
                    }
                    slot.in_flight = false;
                    slot.header.dw_flags = 0;
                }
            }
        }
    }

    fn write_pcm(&mut self, samples: &[f32]) -> Result<(), String> {
        let byte_len = samples.len().saturating_mul(2);
        if byte_len == 0 {
            return Ok(());
        }
        if byte_len > self.buffer_size {
            return Err(format!(
                "PCM-Frame {} Bytes größer als Puffer {} Bytes",
                byte_len, self.buffer_size
            ));
        }
        self.reclaim();
        let Some(index) = self.buffers.iter().position(|slot| !slot.in_flight) else {
            self.dropped_frames += 1;
            if self.dropped_frames == 1 || self.dropped_frames % 100 == 0 {
                eprintln!(
                    "[Rostfunk] waveOut-Puffer voll, Audio-Frame verworfen (insgesamt {})",
                    self.dropped_frames
                );
            }
            return Ok(());
        };

        let handle = self.handle;
        let slot = &mut self.buffers[index];
        let mut offset = 0usize;
        for sample in samples {
            let clamped = if sample.is_nan() {
                0.0
            } else {
                sample.clamp(-1.0, 1.0)
            };
            let value = (clamped * 32767.0).round() as i16;
            let bytes = value.to_le_bytes();
            slot.data[offset] = bytes[0];
            slot.data[offset + 1] = bytes[1];
            offset += 2;
        }

        let header = slot.header.as_mut() as *mut WaveHdr;
        unsafe {
            (*header).lp_data = slot.data.as_mut_ptr();
            (*header).dw_buffer_length = byte_len as u32;
            (*header).dw_bytes_recorded = 0;
            (*header).dw_user = 0;
            (*header).dw_flags = 0;
            (*header).dw_loops = 0;
            (*header).lp_next = ptr::null_mut();
            (*header).reserved = 0;
            let prepared =
                waveOutPrepareHeader(handle, header, size_of::<WaveHdr>() as u32);
            if prepared != 0 {
                return Err(format!("waveOutPrepareHeader: {prepared}"));
            }
            let written = waveOutWrite(handle, header, size_of::<WaveHdr>() as u32);
            if written != 0 {
                let _ = waveOutUnprepareHeader(handle, header, size_of::<WaveHdr>() as u32);
                return Err(format!("waveOutWrite: {written}"));
            }
        }
        slot.in_flight = true;
        Ok(())
    }

    fn set_volume(&mut self, fraction: f32) {
        let fraction = mapped_volume(fraction);
        let level = (fraction * 65535.0).round().clamp(0.0, 65535.0) as u32;
        let volume = level | (level << 16);
        let result = unsafe { waveOutSetVolume(self.handle, volume) };
        if result != 0 {
            eprintln!("[Rostfunk] waveOutSetVolume Fehler: {result}");
        }
    }

    fn flush(&mut self) {
        let handle = self.handle;
        let result = unsafe { waveOutReset(handle) };
        if result != 0 {
            eprintln!("[Rostfunk] waveOutReset Fehler: {result}");
        }
        for slot in &mut self.buffers {
            let flags = unsafe { ptr::read_volatile(&slot.header.dw_flags) };
            if slot.in_flight || (flags & WHDR_PREPARED) != 0 {
                let result = unsafe {
                    waveOutUnprepareHeader(
                        handle,
                        slot.header.as_mut(),
                        size_of::<WaveHdr>() as u32,
                    )
                };
                if result != 0 && result != WAVERR_STILLPLAYING {
                    eprintln!("[Rostfunk] waveOutUnprepareHeader Fehler: {result}");
                }
            }
            slot.in_flight = false;
            slot.header.dw_flags = 0;
        }
    }
}

impl Drop for WaveOut {
    fn drop(&mut self) {
        if self.handle.is_null() {
            return;
        }
        let handle = self.handle;
        let _ = unsafe { waveOutReset(handle) };
        for slot in &mut self.buffers {
            let flags = unsafe { ptr::read_volatile(&slot.header.dw_flags) };
            if slot.in_flight || (flags & WHDR_PREPARED) != 0 {
                let result = unsafe {
                    waveOutUnprepareHeader(
                        handle,
                        slot.header.as_mut(),
                        size_of::<WaveHdr>() as u32,
                    )
                };
                if result != 0 && result != WAVERR_STILLPLAYING {
                    eprintln!("[Rostfunk] waveOutUnprepareHeader Fehler: {result}");
                }
            }
            slot.in_flight = false;
            slot.header.dw_flags = 0;
        }
        let result = unsafe { waveOutClose(handle) };
        if result != 0 {
            eprintln!("[Rostfunk] waveOutClose Fehler: {result}");
        }
        self.handle = ptr::null_mut();
    }
}

fn query_wave_out_instance_id(index: u32) -> Option<String> {
    let mut size_bytes: u32 = 0;
    let result = unsafe {
        waveOutMessage(
            index as usize as *mut c_void,
            DRV_QUERYFUNCTIONINSTANCEIDSIZE,
            &mut size_bytes as *mut u32 as usize,
            0,
        )
    };
    if result != 0 || size_bytes == 0 {
        return None;
    }
    let units = (size_bytes as usize).div_ceil(2) + 1;
    let mut buffer = vec![0u16; units];
    let result = unsafe {
        waveOutMessage(
            index as usize as *mut c_void,
            DRV_QUERYFUNCTIONINSTANCEID,
            buffer.as_mut_ptr() as usize,
            size_bytes as usize,
        )
    };
    if result != 0 {
        return None;
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    if end == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buffer[..end]))
}

fn find_wave_out_device(endpoint_id: &str) -> Option<u32> {
    let wanted = endpoint_id.trim().trim_end_matches('\0');
    if wanted.is_empty() {
        return None;
    }
    let count = unsafe { waveOutGetNumDevs() };
    for index in 0..count {
        if let Some(device_id) = query_wave_out_instance_id(index) {
            if device_id
                .trim()
                .trim_end_matches('\0')
                .eq_ignore_ascii_case(wanted)
            {
                return Some(index);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Decode/playback worker
// ---------------------------------------------------------------------------

enum WorkerCommand {
    Push(Vec<u8>),
    Flush,
    Close,
}

struct AppState {
    decoder: AacDecoder,
    asc: Vec<u8>,
    config: AudioConfig,
    output: WaveOut,
    active_endpoint: Option<String>,
    output_pts: i64,
    last_volume: f32,
    first_frame_logged: bool,
}

fn error_text<E: fmt::Display>(context: &str, error: E) -> RenderError {
    RenderError::Failed(format!("{context}: {error}"))
}

fn decode_and_push(app: &mut AppState, data: &[u8]) -> Result<(), RenderError> {
    let decoded = app
        .decoder
        .decode(data, Some(app.output_pts))
        .map_err(|e| error_text("rusty_aac decode", e))?;
    if decoded.samples.is_empty() {
        return Ok(());
    }
    let channels = u32::from(decoded.channels.max(1));
    let frames = (decoded.samples.len() as u32) / channels;
    if frames == 0 {
        return Ok(());
    }
    let sample_rate = decoded.sample_rate.max(1);
    let duration = ((i64::from(frames) * 10_000_000) / i64::from(sample_rate)).max(1);
    app.output_pts = app.output_pts.saturating_add(duration);

    match app.output.write_pcm(&decoded.samples) {
        Ok(()) => {
            if !app.first_frame_logged {
                eprintln!(
                    "[Rostfunk] Erstes Audio-Frame dekodiert: samples={} rate={} ch={}",
                    decoded.samples.len(),
                    decoded.sample_rate,
                    decoded.channels
                );
                app.first_frame_logged = true;
            }
        }
        Err(error) => eprintln!("[Rostfunk] waveOut-Fehler: {error}"),
    }
    Ok(())
}

fn sync_volume(app: &mut AppState) {
    let volume = current_volume();
    if (volume - app.last_volume).abs() > f32::EPSILON {
        app.output.set_volume(volume);
        app.last_volume = volume;
    }
}

fn sync_endpoint(app: &mut AppState) -> Result<(), RenderError> {
    let desired = output_device();
    if desired != app.active_endpoint {
        match WaveOut::open(&app.config, desired.as_deref()) {
            Ok(output) => {
                let old = std::mem::replace(&mut app.output, output);
                drop(old);
                app.active_endpoint = desired;
                app.last_volume = -1.0;
                sync_volume(app);
            }
            Err(error) => {
                eprintln!("[Rostfunk] Audio-Gerätewechsel fehlgeschlagen: {error}");
            }
        }
    }
    Ok(())
}

fn worker_main(
    config: AudioConfig,
    initial_endpoint: Option<String>,
    commands: Receiver<WorkerCommand>,
    init_tx: mpsc::SyncSender<Result<(), RenderError>>,
) {
    let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let com_initialized = com_hr.0 >= 0;
    if com_hr.0 < 0 && com_hr != RPC_E_CHANGED_MODE {
        let _ = init_tx.send(Err(RenderError::Unavailable(format!(
            "COM initialization failed: {com_hr:?}"
        ))));
        return;
    }

    let init_result = (|| -> Result<AppState, RenderError> {
        if config.codec != AudioCodec::AacEld {
            return Err(RenderError::Unavailable(format!(
                "audio backend supports AAC-ELD mirroring audio, got {}",
                config.codec.name()
            )));
        }
        let asc = build_aac_eld_config(&config);
        let decoder = AacDecoder::with_config_bytes(&asc).map_err(|e| {
            RenderError::Unavailable(format!("rusty_aac AAC-ELD init failed: {e}"))
        })?;
        let output = WaveOut::open(&config, initial_endpoint.as_deref())
            .map_err(RenderError::Unavailable)?;
        let mut state = AppState {
            decoder,
            asc,
            config,
            output,
            active_endpoint: normalize_endpoint(initial_endpoint),
            output_pts: 0,
            last_volume: -1.0,
            first_frame_logged: false,
        };
        state.output.set_volume(current_volume());
        state.last_volume = current_volume();
        Ok(state)
    })();

    let mut state = match init_result {
        Ok(state) => {
            eprintln!(
                "[Rostfunk] Audio gestartet: {} Hz, {} ch, 16 Bit PCM, waveOut-Gerät {}",
                state.config.sample_rate, state.config.channels, state.output.device_index
            );
            let _ = init_tx.send(Ok(()));
            state
        }
        Err(error) => {
            let _ = init_tx.send(Err(error));
            if com_initialized {
                unsafe {
                    CoUninitialize();
                }
            }
            return;
        }
    };

    while let Ok(command) = commands.recv() {
        match command {
            WorkerCommand::Push(data) => {
                if data.is_empty() || data.as_slice() == [0x00, 0x68, 0x34, 0x00] {
                    continue;
                }
                sync_volume(&mut state);
                if let Err(error) = sync_endpoint(&mut state) {
                    eprintln!("[Rostfunk] Audio-Gerätewechsel fehlgeschlagen: {error}");
                }
                if let Err(error) = decode_and_push(&mut state, &data) {
                    eprintln!("[Rostfunk] Audio-Dekodierung fehlgeschlagen: {error}");
                }
            }
            WorkerCommand::Flush => {
                state.output.flush();
                match AacDecoder::with_config_bytes(&state.asc) {
                    Ok(decoder) => state.decoder = decoder,
                    Err(error) => {
                        eprintln!("[Rostfunk] Audio-Decoder-Reset fehlgeschlagen: {error}");
                    }
                }
            }
            WorkerCommand::Close => break,
        }
    }

    drop(state);
    if com_initialized {
        unsafe {
            CoUninitialize();
        }
    }
}

// ---------------------------------------------------------------------------
// AudioStream wrapper
// ---------------------------------------------------------------------------

pub struct WaveOutAudioStream {
    sender: Mutex<Sender<WorkerCommand>>,
    join: Mutex<Option<JoinHandle<()>>>,
    closed: AtomicBool,
}

impl fmt::Debug for WaveOutAudioStream {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WaveOutAudioStream")
            .field("closed", &self.closed.load(Ordering::Relaxed))
            .finish()
    }
}

impl WaveOutAudioStream {
    fn send(&self, command: WorkerCommand) -> Result<(), RenderError> {
        let sender = self
            .sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        sender
            .send(command)
            .map_err(|_| RenderError::Failed("audio worker stopped".into()))
    }

    fn shutdown(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.send(WorkerCommand::Close);
        if let Some(handle) = self
            .join
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = handle.join();
        }
    }
}

impl AudioStream for WaveOutAudioStream {
    fn push(&self, frame: AudioFrame) -> Result<(), RenderError> {
        if self.closed.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.send(WorkerCommand::Push(frame.data))
    }

    fn flush(&self) -> Result<(), RenderError> {
        if self.closed.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.send(WorkerCommand::Flush)
    }

    fn close(&self) -> Result<(), RenderError> {
        self.shutdown();
        Ok(())
    }
}

impl Drop for WaveOutAudioStream {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn open_stream(
    config: AudioConfig,
    endpoint_id: Option<String>,
) -> Result<Box<dyn AudioStream>, RenderError> {
    let initial = normalize_endpoint(endpoint_id);
    let (tx, rx) = mpsc::channel::<WorkerCommand>();
    let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), RenderError>>(1);
    let join = thread::Builder::new()
        .name("rostfunk-audio".to_owned())
        .spawn(move || worker_main(config, initial, rx, init_tx))
        .map_err(|e| RenderError::Failed(format!("cannot start audio thread: {e}")))?;

    match init_rx.recv() {
        Ok(Ok(())) => Ok(Box::new(WaveOutAudioStream {
            sender: Mutex::new(tx),
            join: Mutex::new(Some(join)),
            closed: AtomicBool::new(false),
        })),
        Ok(Err(error)) => {
            let _ = join.join();
            Err(error)
        }
        Err(_) => {
            let _ = join.join();
            Err(RenderError::Failed(
                "audio thread exited before initialization".into(),
            ))
        }
    }
}
