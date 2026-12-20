//! Direct `dlopen`-loaded Linux VA-API capability probe (`libva.so.2` + `libva-drm.so.2`).
//!
//! Zero compile-time link dependencies on `libva`: builds cleanly on headless
//! Linux CI, Windows, and macOS. Non-Linux platforms receive a truthful
//! `UnsupportedPlatform` report.

use super::{
    BackendAvailability, CodecProfileCapability, HwBackendKind, HwBackendReport, VideoCodec,
};
#[cfg(target_os = "linux")]
use std::path::PathBuf;

/// Probe available Linux DRM render nodes via `libva.so.2` and `libva-drm.so.2`.
pub fn probe_vaapi() -> HwBackendReport {
    #[cfg(target_os = "linux")]
    {
        let render_nodes = discover_render_nodes();
        probe_vaapi_with_overrides("libva.so.2", "libva-drm.so.2", &render_nodes)
    }
    #[cfg(not(target_os = "linux"))]
    {
        HwBackendReport {
            backend: HwBackendKind::IntelVaApi,
            device_path: None,
            driver_vendor: None,
            api_version: None,
            availability: BackendAvailability::UnsupportedPlatform {
                detail: "VA-API is only available on Linux".into(),
            },
            codecs: vec![],
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn discover_render_nodes() -> Vec<PathBuf> {
    let mut nodes: Vec<PathBuf> = match std::fs::read_dir("/dev/dri") {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name();
                let s = name.to_string_lossy();
                if s.starts_with("renderD") {
                    Some(e.path())
                } else {
                    None
                }
            })
            .collect(),
        Err(_) => vec![],
    };
    nodes.sort();
    nodes
}

#[cfg(target_os = "linux")]
pub(crate) fn probe_vaapi_with_overrides(
    va_lib_name: &str,
    va_drm_lib_name: &str,
    render_nodes: &[PathBuf],
) -> HwBackendReport {
    linux::probe(va_lib_name, va_drm_lib_name, render_nodes)
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
    use std::fs::{File, OpenOptions};
    use std::os::unix::io::AsRawFd;
    use std::path::Path;
    use std::sync::Mutex;

    // Frozen libva 2.x C-ABI types & constants (va/va.h).
    type VaDisplay = *mut c_void;
    type VaStatus = c_int;
    type VaProfile = c_int;
    type VaEntrypoint = c_int;
    type VaMessageCallback = Option<unsafe extern "C" fn(*mut c_void, *const c_char)>;

    const VA_STATUS_SUCCESS: VaStatus = 0;

    // VAProfile enum values (libva 2.x va/va.h).
    const VA_PROFILE_H264_MAIN: VaProfile = 6;
    const VA_PROFILE_H264_HIGH: VaProfile = 7;
    const VA_PROFILE_H264_CONSTRAINED_BASELINE: VaProfile = 13;
    const VA_PROFILE_HEVC_MAIN: VaProfile = 17;
    const VA_PROFILE_HEVC_MAIN10: VaProfile = 18;
    const VA_PROFILE_VP9_PROFILE0: VaProfile = 19;
    const VA_PROFILE_AV1_PROFILE0: VaProfile = 32;
    const VA_PROFILE_AV1_PROFILE1: VaProfile = 33;

    // VAEntrypoint enum values (libva 2.x va/va.h).
    const VA_ENTRYPOINT_VLD: VaEntrypoint = 1;
    const VA_ENTRYPOINT_ENC_SLICE: VaEntrypoint = 6;
    const VA_ENTRYPOINT_ENC_SLICE_LP: VaEntrypoint = 8;

    // VAConfigAttribType enum values (libva 2.x va/va.h).
    const VA_CONFIG_ATTRIB_MAX_PICTURE_WIDTH: c_int = 18;
    const VA_CONFIG_ATTRIB_MAX_PICTURE_HEIGHT: c_int = 19;
    const VA_ATTRIB_NOT_SUPPORTED: c_uint = 0x8000_0000;

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    struct VaConfigAttrib {
        type_: c_int,
        value: c_uint,
    }

    const _: () = assert!(std::mem::size_of::<VaConfigAttrib>() == 8);

    struct LibVa {
        _va: libloading::Library,
        _va_drm: libloading::Library,
        get_display_drm: unsafe extern "C" fn(c_int) -> VaDisplay,
        initialize: unsafe extern "C" fn(VaDisplay, *mut c_int, *mut c_int) -> VaStatus,
        terminate: unsafe extern "C" fn(VaDisplay) -> VaStatus,
        query_vendor_string: unsafe extern "C" fn(VaDisplay) -> *const c_char,
        max_num_profiles: unsafe extern "C" fn(VaDisplay) -> c_int,
        query_config_profiles:
            unsafe extern "C" fn(VaDisplay, *mut VaProfile, *mut c_int) -> VaStatus,
        max_num_entrypoints: unsafe extern "C" fn(VaDisplay) -> c_int,
        query_config_entrypoints:
            unsafe extern "C" fn(VaDisplay, VaProfile, *mut VaEntrypoint, *mut c_int) -> VaStatus,
        get_config_attributes: unsafe extern "C" fn(
            VaDisplay,
            VaProfile,
            VaEntrypoint,
            *mut VaConfigAttrib,
            c_int,
        ) -> VaStatus,
        error_str: unsafe extern "C" fn(VaStatus) -> *const c_char,
        set_error_callback: Option<
            unsafe extern "C" fn(VaDisplay, VaMessageCallback, *mut c_void) -> VaMessageCallback,
        >,
        set_info_callback: Option<
            unsafe extern "C" fn(VaDisplay, VaMessageCallback, *mut c_void) -> VaMessageCallback,
        >,
    }

    impl LibVa {
        fn load(va_name: &str, va_drm_name: &str) -> Result<Self, String> {
            // SAFETY: loading standard libva/libva-drm shared objects by name.
            let va = unsafe { libloading::Library::new(va_name) }
                .map_err(|e| format!("{va_name}: {e}"))?;
            let va_drm = unsafe { libloading::Library::new(va_drm_name) }
                .map_err(|e| format!("{va_drm_name}: {e}"))?;

            unsafe {
                let get_display_drm = *va_drm
                    .get::<unsafe extern "C" fn(c_int) -> VaDisplay>(b"vaGetDisplayDRM\0")
                    .map_err(|e| format!("vaGetDisplayDRM: {e}"))?;
                let initialize = *va
                    .get::<unsafe extern "C" fn(VaDisplay, *mut c_int, *mut c_int) -> VaStatus>(
                        b"vaInitialize\0",
                    )
                    .map_err(|e| format!("vaInitialize: {e}"))?;
                let terminate = *va
                    .get::<unsafe extern "C" fn(VaDisplay) -> VaStatus>(b"vaTerminate\0")
                    .map_err(|e| format!("vaTerminate: {e}"))?;
                let query_vendor_string = *va
                    .get::<unsafe extern "C" fn(VaDisplay) -> *const c_char>(
                        b"vaQueryVendorString\0",
                    )
                    .map_err(|e| format!("vaQueryVendorString: {e}"))?;
                let max_num_profiles = *va
                    .get::<unsafe extern "C" fn(VaDisplay) -> c_int>(b"vaMaxNumProfiles\0")
                    .map_err(|e| format!("vaMaxNumProfiles: {e}"))?;
                let query_config_profiles = *va
                    .get::<unsafe extern "C" fn(VaDisplay, *mut VaProfile, *mut c_int) -> VaStatus>(
                        b"vaQueryConfigProfiles\0",
                    )
                    .map_err(|e| format!("vaQueryConfigProfiles: {e}"))?;
                let max_num_entrypoints = *va
                    .get::<unsafe extern "C" fn(VaDisplay) -> c_int>(b"vaMaxNumEntrypoints\0")
                    .map_err(|e| format!("vaMaxNumEntrypoints: {e}"))?;
                let query_config_entrypoints = *va
                    .get::<unsafe extern "C" fn(
                        VaDisplay,
                        VaProfile,
                        *mut VaEntrypoint,
                        *mut c_int,
                    ) -> VaStatus>(b"vaQueryConfigEntrypoints\0")
                    .map_err(|e| format!("vaQueryConfigEntrypoints: {e}"))?;
                let get_config_attributes = *va
                    .get::<unsafe extern "C" fn(
                        VaDisplay,
                        VaProfile,
                        VaEntrypoint,
                        *mut VaConfigAttrib,
                        c_int,
                    ) -> VaStatus>(b"vaGetConfigAttributes\0")
                    .map_err(|e| format!("vaGetConfigAttributes: {e}"))?;
                let error_str = *va
                    .get::<unsafe extern "C" fn(VaStatus) -> *const c_char>(b"vaErrorStr\0")
                    .map_err(|e| format!("vaErrorStr: {e}"))?;
                let set_error_callback = va
                    .get::<unsafe extern "C" fn(
                        VaDisplay,
                        VaMessageCallback,
                        *mut c_void,
                    ) -> VaMessageCallback>(b"vaSetErrorCallback\0")
                    .ok()
                    .map(|s| *s);
                let set_info_callback = va
                    .get::<unsafe extern "C" fn(
                        VaDisplay,
                        VaMessageCallback,
                        *mut c_void,
                    ) -> VaMessageCallback>(b"vaSetInfoCallback\0")
                    .ok()
                    .map(|s| *s);

                Ok(Self {
                    _va: va,
                    _va_drm: va_drm,
                    get_display_drm,
                    initialize,
                    terminate,
                    query_vendor_string,
                    max_num_profiles,
                    query_config_profiles,
                    max_num_entrypoints,
                    query_config_entrypoints,
                    get_config_attributes,
                    error_str,
                    set_error_callback,
                    set_info_callback,
                })
            }
        }

        fn err_string(&self, status: VaStatus) -> String {
            // SAFETY: vaErrorStr returns a static NUL-terminated string.
            let p = unsafe { (self.error_str)(status) };
            if p.is_null() {
                format!("VAStatus({status})")
            } else {
                unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
            }
        }
    }

    unsafe extern "C" fn capture_error_cb(user_ctx: *mut c_void, message: *const c_char) {
        // Never unwind across an `extern "C"` boundary into libva.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if user_ctx.is_null() || message.is_null() {
                return;
            }
            let msgs = &*(user_ctx as *const Mutex<Vec<String>>);
            let msg = CStr::from_ptr(message).to_string_lossy().trim().to_string();
            if !msg.is_empty() {
                if let Ok(mut guard) = msgs.lock() {
                    guard.push(msg);
                }
            }
        }));
    }

    unsafe extern "C" fn ignore_info_cb(_user_ctx: *mut c_void, _message: *const c_char) {}

    /// RAII guard for a `VADisplay`.
    ///
    /// Drop order guarantees callbacks are detached before `errors` is dropped,
    /// and `vaTerminate` completes before `_file` (the DRM FD) is closed.
    struct DisplayGuard<'a> {
        lib: &'a LibVa,
        dpy: VaDisplay,
        initialized: bool,
        errors: Box<Mutex<Vec<String>>>,
        _file: File,
    }

    impl Drop for DisplayGuard<'_> {
        fn drop(&mut self) {
            if !self.dpy.is_null() {
                if let Some(set_err) = self.lib.set_error_callback {
                    // Detach callback before dropping `errors`.
                    unsafe { set_err(self.dpy, None, std::ptr::null_mut()) };
                }
                if let Some(set_info) = self.lib.set_info_callback {
                    unsafe { set_info(self.dpy, None, std::ptr::null_mut()) };
                }
                if self.initialized {
                    unsafe { (self.lib.terminate)(self.dpy) };
                }
            }
        }
    }

    fn map_profile(profile: VaProfile) -> Option<(VideoCodec, &'static str)> {
        match profile {
            VA_PROFILE_AV1_PROFILE0 => Some((VideoCodec::Av1, "AV1Profile0")),
            VA_PROFILE_AV1_PROFILE1 => Some((VideoCodec::Av1, "AV1Profile1")),
            VA_PROFILE_H264_CONSTRAINED_BASELINE => {
                Some((VideoCodec::H264, "H264ConstrainedBaseline"))
            }
            VA_PROFILE_H264_MAIN => Some((VideoCodec::H264, "H264Main")),
            VA_PROFILE_H264_HIGH => Some((VideoCodec::H264, "H264High")),
            VA_PROFILE_HEVC_MAIN => Some((VideoCodec::Hevc, "HEVCMain")),
            VA_PROFILE_HEVC_MAIN10 => Some((VideoCodec::Hevc, "HEVCMain10")),
            VA_PROFILE_VP9_PROFILE0 => Some((VideoCodec::Vp9, "VP9Profile0")),
            _ => None,
        }
    }

    fn classify_backend(vendor: Option<&str>, device_path: &Path) -> HwBackendKind {
        if let Some(v) = vendor {
            let lower = v.to_ascii_lowercase();
            if lower.contains("amd")
                || lower.contains("radeonsi")
                || lower.contains("mesa gallium driver for amd")
            {
                return HwBackendKind::AmdVaApiAmf;
            }
            if lower.contains("intel") || lower.contains("ihd") || lower.contains("i965") {
                return HwBackendKind::IntelVaApi;
            }
        }
        // Fallback: inspect sysfs vendor ID (0x8086 = Intel, 0x1002 = AMD).
        if let Some(name) = device_path.file_name().and_then(|n| n.to_str()) {
            let sysfs = format!("/sys/class/drm/{name}/device/vendor");
            if let Ok(vid) = std::fs::read_to_string(sysfs) {
                if vid.trim().eq_ignore_ascii_case("0x1002") {
                    return HwBackendKind::AmdVaApiAmf;
                }
            }
        }
        HwBackendKind::IntelVaApi
    }

    fn query_max_size(
        lib: &LibVa,
        dpy: VaDisplay,
        profile: VaProfile,
        entrypoint: VaEntrypoint,
    ) -> (Option<u32>, Option<u32>) {
        let mut attribs = [
            VaConfigAttrib {
                type_: VA_CONFIG_ATTRIB_MAX_PICTURE_WIDTH,
                value: 0,
            },
            VaConfigAttrib {
                type_: VA_CONFIG_ATTRIB_MAX_PICTURE_HEIGHT,
                value: 0,
            },
        ];
        // SAFETY: `dpy` is initialized and `attribs` has length 2.
        let status = unsafe {
            (lib.get_config_attributes)(dpy, profile, entrypoint, attribs.as_mut_ptr(), 2)
        };
        if status != VA_STATUS_SUCCESS {
            return (None, None);
        }
        let max_w = (attribs[0].value != VA_ATTRIB_NOT_SUPPORTED && attribs[0].value > 0)
            .then_some(attribs[0].value);
        let max_h = (attribs[1].value != VA_ATTRIB_NOT_SUPPORTED && attribs[1].value > 0)
            .then_some(attribs[1].value);
        (max_w, max_h)
    }

    pub fn probe(
        va_lib_name: &str,
        va_drm_lib_name: &str,
        render_nodes: &[PathBuf],
    ) -> HwBackendReport {
        if render_nodes.is_empty() {
            return HwBackendReport {
                backend: HwBackendKind::IntelVaApi,
                device_path: None,
                driver_vendor: None,
                api_version: None,
                availability: BackendAvailability::DeviceMissing {
                    detail: "no /dev/dri/renderD* DRM render nodes found".into(),
                },
                codecs: vec![],
            };
        }

        let lib = match LibVa::load(va_lib_name, va_drm_lib_name) {
            Ok(lib) => lib,
            Err(e) => {
                return HwBackendReport {
                    backend: HwBackendKind::IntelVaApi,
                    device_path: render_nodes.first().map(|p| p.display().to_string()),
                    driver_vendor: None,
                    api_version: None,
                    availability: BackendAvailability::LibraryMissing { detail: e },
                    codecs: vec![],
                };
            }
        };

        let mut last_failure: Option<HwBackendReport> = None;

        for node in render_nodes {
            let file = match OpenOptions::new().read(true).write(true).open(node) {
                Ok(f) => f,
                Err(e) => {
                    last_failure = Some(HwBackendReport {
                        backend: classify_backend(None, node),
                        device_path: Some(node.display().to_string()),
                        driver_vendor: None,
                        api_version: None,
                        availability: BackendAvailability::DriverInitFailed {
                            detail: format!("opening {}: {e}", node.display()),
                        },
                        codecs: vec![],
                    });
                    continue;
                }
            };

            let dpy = unsafe { (lib.get_display_drm)(file.as_raw_fd()) };
            if dpy.is_null() {
                last_failure = Some(HwBackendReport {
                    backend: classify_backend(None, node),
                    device_path: Some(node.display().to_string()),
                    driver_vendor: None,
                    api_version: None,
                    availability: BackendAvailability::DriverInitFailed {
                        detail: format!("vaGetDisplayDRM returned null for {}", node.display()),
                    },
                    codecs: vec![],
                });
                continue;
            }

            let errors = Box::new(Mutex::new(Vec::<String>::new()));
            let errors_ptr = (&*errors as *const Mutex<Vec<String>>) as *mut c_void;
            if let Some(set_err) = lib.set_error_callback {
                unsafe { set_err(dpy, Some(capture_error_cb), errors_ptr) };
            }
            if let Some(set_info) = lib.set_info_callback {
                unsafe { set_info(dpy, Some(ignore_info_cb), std::ptr::null_mut()) };
            }

            let mut guard = DisplayGuard {
                lib: &lib,
                dpy,
                initialized: false,
                errors,
                _file: file,
            };

            let mut major: c_int = 0;
            let mut minor: c_int = 0;
            let init_status = unsafe { (lib.initialize)(dpy, &mut major, &mut minor) };
            if init_status != VA_STATUS_SUCCESS {
                let err_msgs = guard
                    .errors
                    .lock()
                    .map(|v| v.join("; "))
                    .unwrap_or_default();
                let base_err = lib.err_string(init_status);
                let detail = if err_msgs.is_empty() {
                    format!("vaInitialize failed: {base_err} ({init_status})")
                } else {
                    format!("vaInitialize failed: {base_err} ({init_status}): {err_msgs}")
                };
                last_failure = Some(HwBackendReport {
                    backend: classify_backend(None, node),
                    device_path: Some(node.display().to_string()),
                    driver_vendor: None,
                    api_version: None,
                    availability: BackendAvailability::DriverInitFailed { detail },
                    codecs: vec![],
                });
                continue;
            }
            guard.initialized = true;

            let vendor_ptr = unsafe { (lib.query_vendor_string)(dpy) };
            let vendor = if vendor_ptr.is_null() {
                None
            } else {
                Some(
                    unsafe { CStr::from_ptr(vendor_ptr) }
                        .to_string_lossy()
                        .into_owned(),
                )
            };

            let backend = classify_backend(vendor.as_deref(), node);
            let max_profiles = unsafe { (lib.max_num_profiles)(dpy) }.max(0) as usize;
            let max_entrypoints = unsafe { (lib.max_num_entrypoints)(dpy) }.max(0) as usize;
            let mut profiles = vec![0 as VaProfile; max_profiles];
            let mut num_profiles: c_int = 0;
            let mut codecs = vec![];

            if max_profiles > 0 && max_entrypoints > 0 {
                let st = unsafe {
                    (lib.query_config_profiles)(dpy, profiles.as_mut_ptr(), &mut num_profiles)
                };
                if st == VA_STATUS_SUCCESS {
                    let count = (num_profiles.max(0) as usize).min(profiles.len());
                    let mut entrypoints = vec![0 as VaEntrypoint; max_entrypoints];
                    for &prof in &profiles[..count] {
                        let Some((codec, profile_name)) = map_profile(prof) else {
                            continue;
                        };
                        let mut num_eps: c_int = 0;
                        let eps_st = unsafe {
                            (lib.query_config_entrypoints)(
                                dpy,
                                prof,
                                entrypoints.as_mut_ptr(),
                                &mut num_eps,
                            )
                        };
                        if eps_st != VA_STATUS_SUCCESS {
                            continue;
                        }
                        let ep_slice =
                            &entrypoints[..(num_eps.max(0) as usize).min(entrypoints.len())];
                        let hw_decode = ep_slice.contains(&VA_ENTRYPOINT_VLD);
                        let hw_encode = ep_slice.contains(&VA_ENTRYPOINT_ENC_SLICE)
                            || ep_slice.contains(&VA_ENTRYPOINT_ENC_SLICE_LP);
                        if !hw_decode && !hw_encode {
                            continue;
                        }
                        let size_ep = if hw_decode {
                            VA_ENTRYPOINT_VLD
                        } else if ep_slice.contains(&VA_ENTRYPOINT_ENC_SLICE_LP) {
                            VA_ENTRYPOINT_ENC_SLICE_LP
                        } else {
                            VA_ENTRYPOINT_ENC_SLICE
                        };
                        let (max_width, max_height) = query_max_size(&lib, dpy, prof, size_ep);
                        codecs.push(CodecProfileCapability {
                            codec,
                            profile: profile_name.to_string(),
                            hw_encode,
                            hw_decode,
                            max_width,
                            max_height,
                        });
                    }
                }
            }

            return HwBackendReport {
                backend,
                device_path: Some(node.display().to_string()),
                driver_vendor: vendor,
                api_version: Some(format!("{major}.{minor}")),
                availability: BackendAvailability::Available,
                codecs,
            };
        }

        last_failure.unwrap_or_else(|| HwBackendReport {
            backend: HwBackendKind::IntelVaApi,
            device_path: None,
            driver_vendor: None,
            api_version: None,
            availability: BackendAvailability::DeviceMissing {
                detail: "no usable /dev/dri/renderD* node".into(),
            },
            codecs: vec![],
        })
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn missing_render_nodes_reports_device_missing() {
        let report = probe_vaapi_with_overrides("libva.so.2", "libva-drm.so.2", &[]);
        assert_eq!(report.availability.status_str(), "device_missing");
        assert!(!report.availability.is_available());
    }

    #[test]
    fn missing_library_reports_library_missing() {
        let fake_node = vec![PathBuf::from("/dev/dri/renderD128")];
        let report = probe_vaapi_with_overrides(
            "libva_nonexistent_test_999.so",
            "libva-drm.so.2",
            &fake_node,
        );
        assert_eq!(report.availability.status_str(), "library_missing");
        assert!(!report.availability.is_available());
    }

    #[test]
    fn live_probe_never_panics_and_reports_truthfully() {
        let report = probe_vaapi();
        if report.availability.is_available() {
            assert!(report.device_path.is_some());
            assert!(report.api_version.is_some());
        } else {
            assert!(report.codecs.is_empty());
            assert!(report.availability.detail().is_some());
        }
    }
}
