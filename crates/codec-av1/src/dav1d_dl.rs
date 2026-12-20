//! Optional runtime-loaded native C `libdav1d.so.7` AV1 decoder (`dlopen`).
//!
//! Zero compile-time link dependencies on `libdav1d`: builds cleanly on headless
//! Linux CI, Windows, and macOS. Always clearly marked as **software** decoding
//! (never hardware acceleration).
//!
//! Enabled for apples-to-apples benchmarking against the built-in pure-Rust
//! `rav1d 1.1.0` decoder and hardware Intel VA-API AV1 decoding on identical
//! bitstreams.

use crate::decoder::{validate_access_unit, DecodedFrame, DecodedI420Frame, MAX_FRAME_PIXELS};
use anyhow::{bail, Result};

/// Summary of `libdav1d` runtime availability.
pub struct NativeDav1dLibrary {
    #[cfg(target_os = "linux")]
    lib: linux::LibDav1d,
    version: String,
}

impl NativeDav1dLibrary {
    /// Check whether `libdav1d.so.7` (or `libdav1d.so`) can be loaded at runtime,
    /// returning its version string.
    pub fn probe() -> Result<String> {
        Ok(Self::load()?.version)
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// Load `libdav1d.so.7` (fallback `libdav1d.so`) via `libloading`.
    pub fn load() -> Result<Self> {
        #[cfg(not(target_os = "linux"))]
        {
            bail!("runtime libdav1d loader is only implemented on Linux");
        }
        #[cfg(target_os = "linux")]
        {
            let lib = linux::LibDav1d::load()?;
            let version = lib.version_string();
            Ok(Self { lib, version })
        }
    }
}

/// Low-delay native `libdav1d` decoder instance.
pub struct NativeDav1dDecoder {
    #[cfg(target_os = "linux")]
    inner: linux::InnerDecoder,
    #[cfg(not(target_os = "linux"))]
    _unavailable: (),
    version: String,
}

impl NativeDav1dDecoder {
    /// Open a native `libdav1d` decoder.
    ///
    /// Use `n_threads = 1, max_frame_delay = 1` for a direct 1-in/1-out comparison
    /// against `rav1d`'s default low-delay configuration.
    pub fn new(n_threads: i32, max_frame_delay: i32) -> Result<Self> {
        Self::with_frame_size_limit(n_threads, max_frame_delay, MAX_FRAME_PIXELS)
    }

    pub fn with_frame_size_limit(
        n_threads: i32,
        max_frame_delay: i32,
        max_pixels: u32,
    ) -> Result<Self> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (n_threads, max_frame_delay, max_pixels);
            bail!("runtime libdav1d decoder is only implemented on Linux");
        }
        #[cfg(target_os = "linux")]
        {
            let lib = NativeDav1dLibrary::load()?;
            let version = lib.version.clone();
            let inner = linux::InnerDecoder::open(lib.lib, n_threads, max_frame_delay, max_pixels)?;
            Ok(Self { inner, version })
        }
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// Decode one validated AV1 access unit, returning all ready luma frames.
    pub fn decode(&mut self, access_unit: &[u8]) -> Result<Vec<DecodedFrame>> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = access_unit;
            bail!("runtime libdav1d decoder is only implemented on Linux");
        }
        #[cfg(target_os = "linux")]
        {
            validate_access_unit(access_unit)?;
            self.inner.decode(access_unit)
        }
    }

    /// Decode one validated AV1 access unit, returning all ready 8-bit planar I420 frames.
    pub fn decode_i420(&mut self, access_unit: &[u8]) -> Result<Vec<DecodedI420Frame>> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = access_unit;
            bail!("runtime libdav1d decoder is only implemented on Linux");
        }
        #[cfg(target_os = "linux")]
        {
            validate_access_unit(access_unit)?;
            self.inner.decode_i420(access_unit)
        }
    }

    /// Drain any frames still buffered inside multi-frame delay pipelines (e.g. at EOS).
    pub fn drain_pending(&mut self) -> Result<Vec<DecodedFrame>> {
        #[cfg(not(target_os = "linux"))]
        {
            Ok(vec![])
        }
        #[cfg(target_os = "linux")]
        {
            self.inner.drain_all()
        }
    }

    /// Drain any buffered 8-bit planar I420 frames (e.g. at EOS).
    pub fn drain_pending_i420(&mut self) -> Result<Vec<DecodedI420Frame>> {
        #[cfg(not(target_os = "linux"))]
        {
            Ok(vec![])
        }
        #[cfg(target_os = "linux")]
        {
            self.inner.drain_all_i420()
        }
    }

    /// Reset internal decoder state.
    pub fn flush(&mut self) {
        #[cfg(target_os = "linux")]
        self.inner.flush();
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
    use std::ptr;

    const EAGAIN: c_int = -11;
    const DAV1D_PIXEL_LAYOUT_I420: c_uint = 1;
    const LIB_NAMES: [&str; 2] = ["libdav1d.so.7", "libdav1d.so"];

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Dav1dUserData {
        data: *const u8,
        ref_: *mut c_void,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Dav1dDataProps {
        timestamp: i64,
        duration: i64,
        offset: i64, // off_t on 64-bit Linux
        size: usize,
        user_data: Dav1dUserData,
    }

    #[repr(C)]
    struct Dav1dData {
        data: *const u8,
        sz: usize,
        ref_: *mut c_void,
        m: Dav1dDataProps,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Dav1dPictureParameters {
        w: c_int,
        h: c_int,
        layout: c_uint,
        bpc: c_int,
    }

    #[repr(C)]
    struct Dav1dPicAllocator {
        cookie: *mut c_void,
        alloc_picture_callback: *mut c_void,
        release_picture_callback: *mut c_void,
    }

    #[repr(C)]
    struct Dav1dLogger {
        cookie: *mut c_void,
        callback: *mut c_void,
    }

    // Matches libdav1d 1.0–1.5.x ABI with generous trailing padding so newer
    // minor releases never write past the struct.
    #[repr(C)]
    struct Dav1dSettingsPadded {
        n_threads: c_int,
        max_frame_delay: c_int,
        apply_grain: c_int,
        operating_point: c_int,
        all_layers: c_int,
        frame_size_limit: c_uint,
        allocator: Dav1dPicAllocator,
        logger: Dav1dLogger,
        strict_std_compliance: c_int,
        output_invisible_frames: c_int,
        inloop_filters: c_uint,
        decode_frame_type: c_uint,
        reserved: [u8; 16],
        _future_pad: [u8; 512],
    }

    // Matches libdav1d 1.0–1.5.x Dav1dPicture ABI with generous trailing padding.
    #[repr(C)]
    struct Dav1dPicturePadded {
        seq_hdr: *mut c_void,
        frame_hdr: *mut c_void,
        data: [*mut c_void; 3],
        stride: [isize; 2],
        p: Dav1dPictureParameters,
        m: Dav1dDataProps,
        _tail: [u8; 512],
    }

    // Compile-time ABI layout verification against rav1d's dav1d-compatible C headers.
    const _: () = {
        use rav1d::include::dav1d::{
            data::Dav1dData as Rav1dCData, dav1d::Dav1dSettings as Rav1dCSettings,
            picture::Dav1dPicture as Rav1dCPicture,
        };
        assert!(std::mem::offset_of!(Dav1dData, data) == std::mem::offset_of!(Rav1dCData, data));
        assert!(std::mem::offset_of!(Dav1dData, sz) == std::mem::offset_of!(Rav1dCData, sz));
        assert!(
            std::mem::offset_of!(Dav1dSettingsPadded, n_threads)
                == std::mem::offset_of!(Rav1dCSettings, n_threads)
        );
        assert!(
            std::mem::offset_of!(Dav1dSettingsPadded, max_frame_delay)
                == std::mem::offset_of!(Rav1dCSettings, max_frame_delay)
        );
        assert!(
            std::mem::offset_of!(Dav1dSettingsPadded, frame_size_limit)
                == std::mem::offset_of!(Rav1dCSettings, frame_size_limit)
        );
        assert!(
            std::mem::offset_of!(Dav1dPicturePadded, data)
                == std::mem::offset_of!(Rav1dCPicture, data)
        );
        assert!(
            std::mem::offset_of!(Dav1dPicturePadded, stride)
                == std::mem::offset_of!(Rav1dCPicture, stride)
        );
        assert!(
            std::mem::offset_of!(Dav1dPicturePadded, p) == std::mem::offset_of!(Rav1dCPicture, p)
        );
        assert!(
            std::mem::size_of::<Dav1dSettingsPadded>() >= std::mem::size_of::<Rav1dCSettings>()
        );
        assert!(std::mem::size_of::<Dav1dPicturePadded>() >= std::mem::size_of::<Rav1dCPicture>());
    };

    pub(super) struct LibDav1d {
        _lib: libloading::Library,
        version: unsafe extern "C" fn() -> *const c_char,
        default_settings: unsafe extern "C" fn(*mut Dav1dSettingsPadded),
        open: unsafe extern "C" fn(*mut *mut c_void, *const Dav1dSettingsPadded) -> c_int,
        close: unsafe extern "C" fn(*mut *mut c_void),
        data_create: unsafe extern "C" fn(*mut Dav1dData, usize) -> *mut u8,
        data_unref: unsafe extern "C" fn(*mut Dav1dData),
        send_data: unsafe extern "C" fn(*mut c_void, *mut Dav1dData) -> c_int,
        get_picture: unsafe extern "C" fn(*mut c_void, *mut Dav1dPicturePadded) -> c_int,
        picture_unref: unsafe extern "C" fn(*mut Dav1dPicturePadded),
        flush: unsafe extern "C" fn(*mut c_void),
    }

    impl LibDav1d {
        pub(super) fn load() -> Result<Self> {
            let mut last_err = String::new();
            for name in LIB_NAMES {
                // SAFETY: loading system libdav1d shared library by SONAME.
                match unsafe { libloading::Library::new(name) } {
                    Ok(lib) => return Self::from_library(lib),
                    Err(e) => last_err = format!("{name}: {e}"),
                }
            }
            bail!("could not load libdav1d ({last_err})");
        }

        fn from_library(lib: libloading::Library) -> Result<Self> {
            unsafe {
                let version = *lib.get(b"dav1d_version\0")?;
                let default_settings = *lib.get(b"dav1d_default_settings\0")?;
                let open = *lib.get(b"dav1d_open\0")?;
                let close = *lib.get(b"dav1d_close\0")?;
                let data_create = *lib.get(b"dav1d_data_create\0")?;
                let data_unref = *lib.get(b"dav1d_data_unref\0")?;
                let send_data = *lib.get(b"dav1d_send_data\0")?;
                let get_picture = *lib.get(b"dav1d_get_picture\0")?;
                let picture_unref = *lib.get(b"dav1d_picture_unref\0")?;
                let flush = *lib.get(b"dav1d_flush\0")?;
                Ok(Self {
                    _lib: lib,
                    version,
                    default_settings,
                    open,
                    close,
                    data_create,
                    data_unref,
                    send_data,
                    get_picture,
                    picture_unref,
                    flush,
                })
            }
        }

        pub(super) fn version_string(&self) -> String {
            // SAFETY: dav1d_version returns a static NUL-terminated string.
            let p = unsafe { (self.version)() };
            if p.is_null() {
                "unknown".into()
            } else {
                unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
            }
        }
    }

    pub(super) struct InnerDecoder {
        lib: LibDav1d,
        ctx: *mut c_void,
    }

    // SAFETY: `ctx` is an owned opaque decoder handle accessed only via `&mut self`.
    unsafe impl Send for InnerDecoder {}

    impl InnerDecoder {
        pub(super) fn open(
            lib: LibDav1d,
            n_threads: i32,
            max_frame_delay: i32,
            max_pixels: u32,
        ) -> Result<Self> {
            // SAFETY: zero-initializing POD settings struct before dav1d_default_settings.
            let mut settings: Dav1dSettingsPadded = unsafe { std::mem::zeroed() };
            unsafe { (lib.default_settings)(&mut settings) };
            settings.n_threads = n_threads.max(0);
            settings.max_frame_delay = max_frame_delay.max(0);
            settings.frame_size_limit = max_pixels.max(1);

            let mut ctx: *mut c_void = ptr::null_mut();
            let rc = unsafe { (lib.open)(&mut ctx, &settings) };
            if rc != 0 || ctx.is_null() {
                bail!("libdav1d dav1d_open failed: {rc}");
            }
            Ok(Self { lib, ctx })
        }

        pub(super) fn decode(&mut self, access_unit: &[u8]) -> Result<Vec<DecodedFrame>> {
            let mut data: Dav1dData = unsafe { std::mem::zeroed() };
            let buf = unsafe { (self.lib.data_create)(&mut data, access_unit.len()) };
            if buf.is_null() {
                bail!("libdav1d dav1d_data_create failed");
            }
            unsafe { ptr::copy_nonoverlapping(access_unit.as_ptr(), buf, access_unit.len()) };

            let mut frames = Vec::new();
            let mut result = Ok(());
            while data.sz > 0 {
                let rc = unsafe { (self.lib.send_data)(self.ctx, &mut data) };
                if rc != 0 && rc != EAGAIN {
                    result = Err(anyhow::anyhow!("libdav1d dav1d_send_data failed: {rc}"));
                    break;
                }
                if let Err(e) = self.drain_into(&mut frames) {
                    result = Err(e);
                    break;
                }
            }
            if result.is_ok() {
                if let Err(e) = self.drain_into(&mut frames) {
                    result = Err(e);
                }
            }
            unsafe { (self.lib.data_unref)(&mut data) };
            result.map(|()| frames)
        }

        pub(super) fn drain_all(&mut self) -> Result<Vec<DecodedFrame>> {
            let mut frames = Vec::new();
            self.drain_into(&mut frames)?;
            Ok(frames)
        }

        pub(super) fn decode_i420(&mut self, access_unit: &[u8]) -> Result<Vec<DecodedI420Frame>> {
            let mut data: Dav1dData = unsafe { std::mem::zeroed() };
            let buf = unsafe { (self.lib.data_create)(&mut data, access_unit.len()) };
            if buf.is_null() {
                bail!("libdav1d dav1d_data_create failed");
            }
            unsafe { ptr::copy_nonoverlapping(access_unit.as_ptr(), buf, access_unit.len()) };

            let mut frames = Vec::new();
            let mut result = Ok(());
            while data.sz > 0 {
                let rc = unsafe { (self.lib.send_data)(self.ctx, &mut data) };
                if rc != 0 && rc != EAGAIN {
                    result = Err(anyhow::anyhow!("libdav1d dav1d_send_data failed: {rc}"));
                    break;
                }
                if let Err(e) = self.drain_into_i420(&mut frames) {
                    result = Err(e);
                    break;
                }
            }
            if result.is_ok() {
                if let Err(e) = self.drain_into_i420(&mut frames) {
                    result = Err(e);
                }
            }
            unsafe { (self.lib.data_unref)(&mut data) };
            result.map(|()| frames)
        }

        pub(super) fn drain_all_i420(&mut self) -> Result<Vec<DecodedI420Frame>> {
            let mut frames = Vec::new();
            self.drain_into_i420(&mut frames)?;
            Ok(frames)
        }

        fn drain_into(&mut self, out: &mut Vec<DecodedFrame>) -> Result<()> {
            loop {
                let mut pic: Dav1dPicturePadded = unsafe { std::mem::zeroed() };
                let rc = unsafe { (self.lib.get_picture)(self.ctx, &mut pic) };
                if rc == EAGAIN {
                    return Ok(());
                }
                if rc != 0 {
                    bail!("libdav1d dav1d_get_picture failed: {rc}");
                }
                if pic.p.bpc != 8 {
                    let bpc = pic.p.bpc;
                    unsafe { (self.lib.picture_unref)(&mut pic) };
                    bail!("libdav1d returned {bpc}-bit picture; only 8-bit is supported");
                }
                if pic.p.w <= 0 || pic.p.h <= 0 || pic.data[0].is_null() {
                    unsafe { (self.lib.picture_unref)(&mut pic) };
                    bail!("libdav1d returned invalid picture dimensions or null luma plane");
                }
                let (w, h) = (pic.p.w as usize, pic.p.h as usize);
                let stride = pic.stride[0];
                let src = pic.data[0] as *const u8;
                let mut luma = Vec::with_capacity(w * h);
                for row in 0..h {
                    // SAFETY: libdav1d supports negative strides as well as positive strides.
                    let row_ptr = unsafe { src.offset(row as isize * stride) };
                    luma.extend_from_slice(unsafe { std::slice::from_raw_parts(row_ptr, w) });
                }
                unsafe { (self.lib.picture_unref)(&mut pic) };
                out.push(DecodedFrame {
                    width: w,
                    height: h,
                    luma,
                });
            }
        }

        fn drain_into_i420(&mut self, out: &mut Vec<DecodedI420Frame>) -> Result<()> {
            loop {
                let mut pic: Dav1dPicturePadded = unsafe { std::mem::zeroed() };
                let rc = unsafe { (self.lib.get_picture)(self.ctx, &mut pic) };
                if rc == EAGAIN {
                    return Ok(());
                }
                if rc != 0 {
                    bail!("libdav1d dav1d_get_picture failed: {rc}");
                }
                if pic.p.bpc != 8 {
                    let bpc = pic.p.bpc;
                    unsafe { (self.lib.picture_unref)(&mut pic) };
                    bail!("libdav1d returned {bpc}-bit picture; only 8-bit I420 is supported");
                }
                if pic.p.layout != DAV1D_PIXEL_LAYOUT_I420 {
                    let layout = pic.p.layout;
                    unsafe { (self.lib.picture_unref)(&mut pic) };
                    bail!("libdav1d returned layout {layout}; expected I420 (1)");
                }
                if pic.p.w <= 0
                    || pic.p.h <= 0
                    || pic.data[0].is_null()
                    || pic.data[1].is_null()
                    || pic.data[2].is_null()
                {
                    unsafe { (self.lib.picture_unref)(&mut pic) };
                    bail!("libdav1d returned invalid dimensions or null Y/U/V plane");
                }
                let (w, h) = (pic.p.w as usize, pic.p.h as usize);
                let (cw, ch) = (w / 2, h / 2);
                let y_stride = pic.stride[0];
                let uv_stride = pic.stride[1];
                let y_src = pic.data[0] as *const u8;
                let u_src = pic.data[1] as *const u8;
                let v_src = pic.data[2] as *const u8;
                let mut y = Vec::with_capacity(w * h);
                let mut u = Vec::with_capacity(cw * ch);
                let mut v = Vec::with_capacity(cw * ch);
                for row in 0..h {
                    let ptr = unsafe { y_src.offset(row as isize * y_stride) };
                    y.extend_from_slice(unsafe { std::slice::from_raw_parts(ptr, w) });
                }
                for row in 0..ch {
                    let u_ptr = unsafe { u_src.offset(row as isize * uv_stride) };
                    let v_ptr = unsafe { v_src.offset(row as isize * uv_stride) };
                    u.extend_from_slice(unsafe { std::slice::from_raw_parts(u_ptr, cw) });
                    v.extend_from_slice(unsafe { std::slice::from_raw_parts(v_ptr, cw) });
                }
                unsafe { (self.lib.picture_unref)(&mut pic) };
                out.push(DecodedI420Frame {
                    width: w,
                    height: h,
                    y,
                    u,
                    v,
                });
            }
        }

        pub(super) fn flush(&mut self) {
            if !self.ctx.is_null() {
                unsafe { (self.lib.flush)(self.ctx) };
            }
        }
    }

    impl Drop for InnerDecoder {
        fn drop(&mut self) {
            if !self.ctx.is_null() {
                unsafe { (self.lib.close)(&mut self.ctx) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Av1Config, Av1Source, Decoder};
    use holochain_moq_realtime::MediaObjectSource;

    #[tokio::test]
    async fn native_dav1d_matches_rav1d_pixel_for_pixel() {
        let Ok(ver) = NativeDav1dLibrary::probe() else {
            eprintln!("skipping: libdav1d.so.7 not installed on this host");
            return;
        };
        assert!(!ver.is_empty());

        let cfg = Av1Config {
            width: 64,
            height: 64,
            frames: 8,
            pace: false,
            fps: 15,
            keyframe_interval: 4,
            ..Default::default()
        };
        let mut src = Av1Source::new(cfg).unwrap();
        let mut rav1d = Decoder::new().unwrap();
        let mut dav1d = NativeDav1dDecoder::new(1, 1).unwrap();

        let mut decoded_count = 0usize;
        while let Some(obj) = src.next_object().await.unwrap() {
            let r_frames = rav1d.decode(&obj.payload).unwrap();
            let d_frames = dav1d.decode(&obj.payload).unwrap();
            assert_eq!(r_frames.len(), d_frames.len(), "frame count mismatch");
            for (rf, df) in r_frames.iter().zip(d_frames.iter()) {
                assert_eq!((rf.width, rf.height), (df.width, df.height));
                assert_eq!(
                    rf.luma, df.luma,
                    "pixel mismatch between rav1d and libdav1d {ver} on frame {decoded_count}"
                );
                decoded_count += 1;
            }
        }
        assert_eq!(decoded_count, 8);
    }

    #[tokio::test]
    async fn native_dav1d_matches_rav1d_full_i420_pixel_for_pixel() {
        use crate::QueuePolicy;
        use holochain_moq_video::{RawVideoFrame, VideoFrameSource, VideoSourceError};

        let Ok(ver) = NativeDav1dLibrary::probe() else {
            eprintln!("skipping: libdav1d.so.7 not installed on this host");
            return;
        };

        struct ChromaSource {
            next: u64,
        }
        #[async_trait::async_trait]
        impl VideoFrameSource for ChromaSource {
            async fn next_frame(&mut self) -> Result<Option<RawVideoFrame>, VideoSourceError> {
                if self.next >= 6 {
                    return Ok(None);
                }
                let n = self.next;
                self.next += 1;
                let (w, h) = (64usize, 64usize);
                let y: Vec<u8> = (0..w * h)
                    .map(|i| ((i % w * 3 + i / w * 2 + n as usize * 11) % 220 + 16) as u8)
                    .collect();
                let u: Vec<u8> = (0..(w / 2) * (h / 2))
                    .map(|i| ((i % 32 * 5 + n as usize * 17) % 180 + 40) as u8)
                    .collect();
                let v: Vec<u8> = (0..(w / 2) * (h / 2))
                    .map(|i| ((i / 32 * 6 + n as usize * 13) % 180 + 40) as u8)
                    .collect();
                Ok(Some(RawVideoFrame {
                    width: w,
                    height: h,
                    sequence: n,
                    capture_timestamp_ms: n * 66,
                    y,
                    u,
                    v,
                }))
            }
        }

        let cfg = Av1Config {
            width: 64,
            height: 64,
            frames: 6,
            pace: false,
            fps: 15,
            keyframe_interval: 3,
            ..Default::default()
        };
        let mut src = Av1Source::from_video_source(
            cfg,
            Box::new(ChromaSource { next: 0 }),
            QueuePolicy::Lossless,
        )
        .unwrap();
        let mut rav1d = Decoder::new().unwrap();
        let mut dav1d = NativeDav1dDecoder::new(1, 1).unwrap();

        let mut decoded_count = 0usize;
        while let Some(obj) = src.next_object().await.unwrap() {
            let r_frames = rav1d.decode_i420(&obj.payload).unwrap();
            let d_frames = dav1d.decode_i420(&obj.payload).unwrap();
            assert_eq!(r_frames.len(), d_frames.len());
            for (rf, df) in r_frames.iter().zip(d_frames.iter()) {
                assert_eq!((rf.width, rf.height), (df.width, df.height));
                assert_eq!(
                    rf.y, df.y,
                    "Y mismatch vs libdav1d {ver} on frame {decoded_count}"
                );
                assert_eq!(
                    rf.u, df.u,
                    "U mismatch vs libdav1d {ver} on frame {decoded_count}"
                );
                assert_eq!(
                    rf.v, df.v,
                    "V mismatch vs libdav1d {ver} on frame {decoded_count}"
                );
                decoded_count += 1;
            }
        }
        assert_eq!(decoded_count, 6);
    }
}
