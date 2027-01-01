//! NVAPI Driver Settings (DRS) global Optimus fallback for fixed-Optimus laptops
//! without a BIOS GPU MUX switch or NVIDIA Advanced Optimus (DDS).
//!
//! Uses `nvapi64.dll` via `nvapi_QueryInterface` and targets the global base
//! profile (`NvAPI_DRS_GetBaseProfile`) with standard NVIDIA Optimus shim settings.

use std::ffi::c_void;

use preysense_contracts::GpuModeTile;

use crate::power_gate::guard_ffi_call;
use crate::raw_rm::{ensure_shared_nvapi_loaded_with_wake, safe_query_nvapi_interface_with_wake};

pub const NVAPI_ID_INITIALIZE: u32 = 0x0150_E828;
pub const NVAPI_ID_DRS_CREATE_SESSION: u32 = 0x0694_D52E;
pub const NVAPI_ID_DRS_DESTROY_SESSION: u32 = 0xDAD9_CFF8;
pub const NVAPI_ID_DRS_LOAD_SETTINGS: u32 = 0x375D_BD6B;
pub const NVAPI_ID_DRS_SAVE_SETTINGS: u32 = 0xFCBC_7E14;
pub const NVAPI_ID_DRS_GET_BASE_PROFILE: u32 = 0xDA84_66A0;
pub const NVAPI_ID_DRS_GET_SETTING: u32 = 0x73BF_8338;
pub const NVAPI_ID_DRS_SET_SETTING: u32 = 0x577D_D202;
pub const NVAPI_ID_DRS_RESTORE_PROFILE_DEFAULT_SETTING: u32 = 0x53F0_381E;

pub const SHIM_MCCOMPAT_ID: u32 = 0x10F9_DC81;
pub const SHIM_RENDERING_MODE_ID: u32 = 0x10F9_DC84;
pub const SHIM_RENDERING_OPTIONS_ID: u32 = 0x10F9_DC80;

pub const SHIM_MCCOMPAT_ENABLE: u32 = 0x0000_0001;
pub const SHIM_MCCOMPAT_INTEGRATED: u32 = 0x0000_0010;
pub const SHIM_RENDERING_MODE_INTEGRATED: u32 = 0x0000_0000;
pub const SHIM_RENDERING_MODE_ENABLE: u32 = 0x0000_0001;
pub const SHIM_RENDERING_OPTIONS_IGPU_TRANSCODING: u32 = 0x0000_0001;

const NVAPI_OK: i32 = 0;
const NVAPI_SETTING_NOT_FOUND: i32 = -160;
const NVDRS_DWORD_TYPE: u32 = 0;
const NVDRS_CURRENT_PROFILE_LOCATION: u32 = 0;
const NVDRS_SETTING_LEN: usize = 12_320;
const NVDRS_SETTING_VER: u32 = (1 << 16) | (NVDRS_SETTING_LEN as u32);

/// Global NVIDIA Optimus preference represented in the NVAPI DRS base profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DrsGpuPreference {
    #[default]
    Auto,
    Dgpu,
    IgpuOnly,
}

/// Individual DRS base-profile operation for applying a [`DrsGpuPreference`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrsSettingOp {
    SetDword(u32, u32),
    RestoreDefault(u32),
}

/// Maps a [`DrsGpuPreference`] to the exact sequence of DRS base-profile operations.
#[must_use]
pub fn drs_ops_for_preference(pref: DrsGpuPreference) -> [DrsSettingOp; 3] {
    match pref {
        DrsGpuPreference::Auto => [
            DrsSettingOp::RestoreDefault(SHIM_MCCOMPAT_ID),
            DrsSettingOp::RestoreDefault(SHIM_RENDERING_MODE_ID),
            DrsSettingOp::RestoreDefault(SHIM_RENDERING_OPTIONS_ID),
        ],
        DrsGpuPreference::Dgpu => [
            DrsSettingOp::SetDword(SHIM_MCCOMPAT_ID, SHIM_MCCOMPAT_ENABLE),
            DrsSettingOp::SetDword(SHIM_RENDERING_MODE_ID, SHIM_RENDERING_MODE_ENABLE),
            DrsSettingOp::RestoreDefault(SHIM_RENDERING_OPTIONS_ID),
        ],
        DrsGpuPreference::IgpuOnly => [
            DrsSettingOp::SetDword(SHIM_MCCOMPAT_ID, SHIM_MCCOMPAT_INTEGRATED),
            DrsSettingOp::SetDword(SHIM_RENDERING_MODE_ID, SHIM_RENDERING_MODE_INTEGRATED),
            DrsSettingOp::SetDword(
                SHIM_RENDERING_OPTIONS_ID,
                SHIM_RENDERING_OPTIONS_IGPU_TRANSCODING,
            ),
        ],
    }
}

/// Maps a UI [`GpuModeTile`] to its corresponding [`DrsGpuPreference`].
/// `DgpuOnly` requires a physical BIOS MUX and returns `None`.
#[must_use]
pub const fn preference_for_tile(tile: GpuModeTile) -> Option<DrsGpuPreference> {
    match tile {
        GpuModeTile::Auto | GpuModeTile::Optimus => Some(DrsGpuPreference::Auto),
        GpuModeTile::Dgpu => Some(DrsGpuPreference::Dgpu),
        GpuModeTile::IgpuOnly => Some(DrsGpuPreference::IgpuOnly),
        GpuModeTile::DgpuOnly => None,
    }
}

/// Decodes the live base-profile Optimus shim DWORDs into a [`DrsGpuPreference`].
#[must_use]
pub const fn decode_optimus_preference(
    mccompat: Option<u32>,
    rendering_mode: Option<u32>,
    rendering_options: Option<u32>,
) -> DrsGpuPreference {
    if matches!(mccompat, Some(SHIM_MCCOMPAT_INTEGRATED))
        || (matches!(rendering_mode, Some(SHIM_RENDERING_MODE_INTEGRATED))
            && matches!(
                rendering_options,
                Some(SHIM_RENDERING_OPTIONS_IGPU_TRANSCODING)
            ))
    {
        DrsGpuPreference::IgpuOnly
    } else if matches!(mccompat, Some(SHIM_MCCOMPAT_ENABLE))
        && matches!(rendering_mode, Some(SHIM_RENDERING_MODE_ENABLE))
    {
        DrsGpuPreference::Dgpu
    } else {
        DrsGpuPreference::Auto
    }
}

/// Win64 `NVDRS_SETTING_V1` value union (`4,100` bytes).
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct NvDrsSettingValue {
    dword_value: u32,
    _union_pad: [u8; 4096],
}

impl Default for NvDrsSettingValue {
    fn default() -> Self {
        Self {
            dword_value: 0,
            _union_pad: [0; 4096],
        }
    }
}

/// Win64 `NVDRS_SETTING_V1` layout (`12,320` bytes, `NVDRS_SETTING_VER = 0x0001_3020`).
#[repr(C)]
#[allow(dead_code)]
struct NvDrsSetting {
    version: u32,
    setting_name: [u16; 2048],
    setting_id: u32,
    setting_type: u32,
    setting_location: u32,
    is_current_predefined: u32,
    is_predefined_valid: u32,
    predefined_value: NvDrsSettingValue,
    current_value: NvDrsSettingValue,
}

impl NvDrsSetting {
    fn empty_query(setting_id: u32) -> Box<Self> {
        Box::new(Self {
            version: NVDRS_SETTING_VER,
            setting_name: [0; 2048],
            setting_id,
            setting_type: NVDRS_DWORD_TYPE,
            setting_location: NVDRS_CURRENT_PROFILE_LOCATION,
            is_current_predefined: 0,
            is_predefined_valid: 0,
            predefined_value: NvDrsSettingValue::default(),
            current_value: NvDrsSettingValue::default(),
        })
    }

    fn dword(setting_id: u32, value: u32) -> Box<Self> {
        let mut out = Self::empty_query(setting_id);
        out.current_value.dword_value = value;
        out
    }
}

/// Abstraction over an open NVAPI DRS base-profile session for deterministic tests.
pub trait NvapiDrsSession {
    fn get_dword_setting(&mut self, setting_id: u32) -> Result<Option<u32>, String>;
    fn set_dword_setting(&mut self, setting_id: u32, value: u32) -> Result<(), String>;
    fn restore_default_setting(&mut self, setting_id: u32) -> Result<(), String>;
    fn save_settings(&mut self) -> Result<(), String>;
}

struct WindowsNvapiDrsSession {
    session: usize,
    base_profile: usize,
    fn_destroy: unsafe extern "C" fn(usize) -> i32,
    fn_save: unsafe extern "C" fn(usize) -> i32,
    fn_get_setting: unsafe extern "C" fn(usize, usize, u32, *mut NvDrsSetting) -> i32,
    fn_set_setting: unsafe extern "C" fn(usize, usize, *mut NvDrsSetting) -> i32,
    fn_restore_default: unsafe extern "C" fn(usize, usize, u32) -> i32,
}

impl Drop for WindowsNvapiDrsSession {
    fn drop(&mut self) {
        if self.session != 0 {
            let session = self.session;
            let destroy = self.fn_destroy;
            let _ = guard_ffi_call(-1, || {
                // SAFETY: `session` is a live handle from `NvAPI_DRS_CreateSession`.
                unsafe { destroy(session) }
            });
            self.session = 0;
        }
    }
}

impl WindowsNvapiDrsSession {
    fn open(allow_wake: bool) -> Result<Self, String> {
        let qi_ptr = ensure_shared_nvapi_loaded_with_wake(allow_wake)?;
        // SAFETY: Shared, process-pinned System32 `nvapi_QueryInterface` export.
        let qi: unsafe extern "C" fn(u32) -> *const c_void = unsafe { std::mem::transmute(qi_ptr) };
        let query = |id| safe_query_nvapi_interface_with_wake(qi, id, allow_wake);

        let init_ptr = query(NVAPI_ID_INITIALIZE).ok_or("NvAPI_Initialize export unavailable.")?;
        let create_ptr = query(NVAPI_ID_DRS_CREATE_SESSION)
            .ok_or("NvAPI_DRS_CreateSession export unavailable.")?;
        let destroy_ptr = query(NVAPI_ID_DRS_DESTROY_SESSION)
            .ok_or("NvAPI_DRS_DestroySession export unavailable.")?;
        let load_ptr = query(NVAPI_ID_DRS_LOAD_SETTINGS)
            .ok_or("NvAPI_DRS_LoadSettings export unavailable.")?;
        let save_ptr = query(NVAPI_ID_DRS_SAVE_SETTINGS)
            .ok_or("NvAPI_DRS_SaveSettings export unavailable.")?;
        let base_ptr = query(NVAPI_ID_DRS_GET_BASE_PROFILE)
            .ok_or("NvAPI_DRS_GetBaseProfile export unavailable.")?;
        let get_ptr =
            query(NVAPI_ID_DRS_GET_SETTING).ok_or("NvAPI_DRS_GetSetting export unavailable.")?;
        let set_ptr =
            query(NVAPI_ID_DRS_SET_SETTING).ok_or("NvAPI_DRS_SetSetting export unavailable.")?;
        let restore_ptr = query(NVAPI_ID_DRS_RESTORE_PROFILE_DEFAULT_SETTING)
            .ok_or("NvAPI_DRS_RestoreProfileDefaultSetting export unavailable.")?;

        // SAFETY: Non-null pointer returned by `nvapi_QueryInterface` for `NVAPI_ID_INITIALIZE` matching `fn() -> i32`.
        let fn_init: unsafe extern "C" fn() -> i32 = unsafe { std::mem::transmute(init_ptr) };
        // SAFETY: Non-null pointer returned by `nvapi_QueryInterface` for `NVAPI_ID_DRS_CREATE_SESSION` matching `fn(*mut usize) -> i32`.
        let fn_create: unsafe extern "C" fn(*mut usize) -> i32 =
            unsafe { std::mem::transmute(create_ptr) };
        // SAFETY: Non-null pointer returned by `nvapi_QueryInterface` for `NVAPI_ID_DRS_DESTROY_SESSION` matching `fn(usize) -> i32`.
        let fn_destroy: unsafe extern "C" fn(usize) -> i32 =
            unsafe { std::mem::transmute(destroy_ptr) };
        // SAFETY: Non-null pointer returned by `nvapi_QueryInterface` for `NVAPI_ID_DRS_LOAD_SETTINGS` matching `fn(usize) -> i32`.
        let fn_load: unsafe extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(load_ptr) };
        // SAFETY: Non-null pointer returned by `nvapi_QueryInterface` for `NVAPI_ID_DRS_SAVE_SETTINGS` matching `fn(usize) -> i32`.
        let fn_save: unsafe extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(save_ptr) };
        // SAFETY: Non-null pointer returned by `nvapi_QueryInterface` for `NVAPI_ID_DRS_GET_BASE_PROFILE` matching `fn(usize, *mut usize) -> i32`.
        let fn_get_base: unsafe extern "C" fn(usize, *mut usize) -> i32 =
            unsafe { std::mem::transmute(base_ptr) };
        // SAFETY: Non-null pointer returned by `nvapi_QueryInterface` for `NVAPI_ID_DRS_GET_SETTING` matching `fn(usize, usize, u32, *mut NvDrsSetting) -> i32`.
        let fn_get_setting: unsafe extern "C" fn(usize, usize, u32, *mut NvDrsSetting) -> i32 =
            unsafe { std::mem::transmute(get_ptr) };
        // SAFETY: Non-null pointer returned by `nvapi_QueryInterface` for `NVAPI_ID_DRS_SET_SETTING` matching `fn(usize, usize, *mut NvDrsSetting) -> i32`.
        let fn_set_setting: unsafe extern "C" fn(usize, usize, *mut NvDrsSetting) -> i32 =
            unsafe { std::mem::transmute(set_ptr) };
        // SAFETY: Non-null pointer returned by `nvapi_QueryInterface` for `NVAPI_ID_DRS_RESTORE_PROFILE_DEFAULT_SETTING` matching `fn(usize, usize, u32) -> i32`.
        let fn_restore_default: unsafe extern "C" fn(usize, usize, u32) -> i32 =
            unsafe { std::mem::transmute(restore_ptr) };

        // SAFETY: `fn_init` takes no arguments.
        let init_status = guard_ffi_call(-1, || unsafe { fn_init() });
        if init_status != NVAPI_OK {
            return Err(format!(
                "NvAPI_Initialize failed with NvAPI_Status={init_status}."
            ));
        }

        let mut session: usize = 0;
        // SAFETY: `session` is writable stack storage for `NvDRSSessionHandle`.
        let create_status = guard_ffi_call(-1, || unsafe { fn_create(&mut session) });
        if create_status != NVAPI_OK || session == 0 {
            return Err(format!(
                "NvAPI_DRS_CreateSession failed with NvAPI_Status={create_status}."
            ));
        }

        let mut drs = Self {
            session,
            base_profile: 0,
            fn_destroy,
            fn_save,
            fn_get_setting,
            fn_set_setting,
            fn_restore_default,
        };

        // SAFETY: `drs.session` is a live DRS session handle.
        let load_status = guard_ffi_call(-1, || unsafe { fn_load(drs.session) });
        if load_status != NVAPI_OK {
            return Err(format!(
                "NvAPI_DRS_LoadSettings failed with NvAPI_Status={load_status}."
            ));
        }

        let mut base_profile: usize = 0;
        // SAFETY: `base_profile` is writable stack storage for `NvDRSProfileHandle`.
        let base_status = guard_ffi_call(-1, || unsafe {
            fn_get_base(drs.session, &mut base_profile)
        });
        if base_status != NVAPI_OK || base_profile == 0 {
            return Err(format!(
                "NvAPI_DRS_GetBaseProfile failed with NvAPI_Status={base_status}."
            ));
        }
        drs.base_profile = base_profile;
        Ok(drs)
    }
}

impl NvapiDrsSession for WindowsNvapiDrsSession {
    fn get_dword_setting(&mut self, setting_id: u32) -> Result<Option<u32>, String> {
        let mut setting = NvDrsSetting::empty_query(setting_id);
        let ptr = setting.as_mut() as *mut NvDrsSetting;
        let session = self.session;
        let profile = self.base_profile;
        let func = self.fn_get_setting;
        // SAFETY: `session` and `profile` are valid DRS handles and `ptr` is a heap-allocated `NvDrsSetting`.
        let status = guard_ffi_call(-1, || unsafe { func(session, profile, setting_id, ptr) });
        if status == NVAPI_OK {
            Ok((setting.setting_type == NVDRS_DWORD_TYPE)
                .then_some(setting.current_value.dword_value))
        } else if status == NVAPI_SETTING_NOT_FOUND {
            Ok(None)
        } else {
            Err(format!(
                "NvAPI_DRS_GetSetting(0x{setting_id:08X}) failed with NvAPI_Status={status}."
            ))
        }
    }

    fn set_dword_setting(&mut self, setting_id: u32, value: u32) -> Result<(), String> {
        let mut setting = NvDrsSetting::dword(setting_id, value);
        let ptr = setting.as_mut() as *mut NvDrsSetting;
        let session = self.session;
        let profile = self.base_profile;
        let func = self.fn_set_setting;
        // SAFETY: `session` and `profile` are valid DRS handles and `ptr` is a heap-allocated `NvDrsSetting`.
        let status = guard_ffi_call(-1, || unsafe { func(session, profile, ptr) });
        if status == NVAPI_OK {
            Ok(())
        } else {
            Err(format!(
                "NvAPI_DRS_SetSetting(0x{setting_id:08X}=0x{value:X}) failed with NvAPI_Status={status}."
            ))
        }
    }

    fn restore_default_setting(&mut self, setting_id: u32) -> Result<(), String> {
        let session = self.session;
        let profile = self.base_profile;
        let func = self.fn_restore_default;
        // SAFETY: `session` and `profile` are valid DRS handles.
        let status = guard_ffi_call(-1, || unsafe { func(session, profile, setting_id) });
        if status == NVAPI_OK || status == NVAPI_SETTING_NOT_FOUND {
            Ok(())
        } else {
            Err(format!(
                "NvAPI_DRS_RestoreProfileDefaultSetting(0x{setting_id:08X}) failed with NvAPI_Status={status}."
            ))
        }
    }

    fn save_settings(&mut self) -> Result<(), String> {
        let session = self.session;
        let func = self.fn_save;
        // SAFETY: `session` is a valid DRS handle.
        let status = guard_ffi_call(-1, || unsafe { func(session) });
        if status == NVAPI_OK {
            Ok(())
        } else {
            Err(format!(
                "NvAPI_DRS_SaveSettings failed with NvAPI_Status={status}."
            ))
        }
    }
}

/// Reads the live global NVIDIA Optimus DRS preference using `session`.
pub fn read_global_optimus_preference_with<S: NvapiDrsSession>(
    session: &mut S,
) -> Result<DrsGpuPreference, String> {
    let mccompat = session.get_dword_setting(SHIM_MCCOMPAT_ID)?;
    let rendering_mode = session.get_dword_setting(SHIM_RENDERING_MODE_ID)?;
    let rendering_options = session.get_dword_setting(SHIM_RENDERING_OPTIONS_ID)?;
    Ok(decode_optimus_preference(
        mccompat,
        rendering_mode,
        rendering_options,
    ))
}

/// Writes `pref` to the global NVIDIA DRS base profile using `session` and saves.
pub fn set_global_optimus_preference_with<S: NvapiDrsSession>(
    session: &mut S,
    pref: DrsGpuPreference,
) -> Result<DrsGpuPreference, String> {
    for op in drs_ops_for_preference(pref) {
        match op {
            DrsSettingOp::SetDword(id, val) => session.set_dword_setting(id, val)?,
            DrsSettingOp::RestoreDefault(id) => session.restore_default_setting(id)?,
        }
    }
    session.save_settings()?;
    Ok(pref)
}

/// Probes NVAPI DRS availability by calling `NvAPI_Initialize`, creating a DRS session,
/// loading settings, and acquiring the base profile.
pub fn probe_drs_available(allow_wake: bool) -> Result<(), String> {
    WindowsNvapiDrsSession::open(allow_wake).map(|_| ())
}

/// Returns `true` when NVAPI (`NvAPI_Initialize`) and DRS base-profile session open succeed.
pub fn is_drs_available(allow_wake: bool) -> bool {
    match probe_drs_available(allow_wake) {
        Ok(()) => true,
        Err(err) => {
            if allow_wake {
                eprintln!("[PreySense][NVAPI DRS] is_drs_available(true) failed: {err}");
            }
            false
        }
    }
}

/// Reads the live global NVIDIA Control Panel Optimus preference from the NVAPI DRS base profile.
pub fn read_global_optimus_preference(allow_wake: bool) -> Result<DrsGpuPreference, String> {
    let mut session = match WindowsNvapiDrsSession::open(allow_wake) {
        Ok(s) => s,
        Err(err) => {
            if allow_wake {
                eprintln!(
                    "[PreySense][NVAPI DRS] read_global_optimus_preference open failed: {err}"
                );
            }
            return Err(err);
        }
    };
    read_global_optimus_preference_with(&mut session).inspect_err(|err| {
        if allow_wake {
            eprintln!("[PreySense][NVAPI DRS] read_global_optimus_preference failed: {err}");
        }
    })
}

/// Applies the global NVIDIA Control Panel Optimus preference on the NVAPI DRS base profile.
pub fn set_global_optimus_preference(pref: DrsGpuPreference) -> Result<DrsGpuPreference, String> {
    let mut session = WindowsNvapiDrsSession::open(true)?;
    set_global_optimus_preference_with(&mut session, pref)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct MockDrsSession {
        settings: BTreeMap<u32, u32>,
        saved_count: usize,
        fail_on_save: bool,
    }

    impl NvapiDrsSession for MockDrsSession {
        fn get_dword_setting(&mut self, setting_id: u32) -> Result<Option<u32>, String> {
            Ok(self.settings.get(&setting_id).copied())
        }

        fn set_dword_setting(&mut self, setting_id: u32, value: u32) -> Result<(), String> {
            self.settings.insert(setting_id, value);
            Ok(())
        }

        fn restore_default_setting(&mut self, setting_id: u32) -> Result<(), String> {
            self.settings.remove(&setting_id);
            Ok(())
        }

        fn save_settings(&mut self) -> Result<(), String> {
            if self.fail_on_save {
                return Err("mock save failure".into());
            }
            self.saved_count += 1;
            Ok(())
        }
    }

    #[test]
    fn nvdrs_setting_abi_size_and_version_match_nvapi_v1() {
        assert_eq!(std::mem::size_of::<NvDrsSetting>(), NVDRS_SETTING_LEN);
        assert_eq!(NVDRS_SETTING_VER, 0x0001_3020);
        let s = NvDrsSetting::dword(SHIM_MCCOMPAT_ID, SHIM_MCCOMPAT_ENABLE);
        assert_eq!(s.version, 0x0001_3020);
        assert_eq!(s.setting_id, SHIM_MCCOMPAT_ID);
        assert_eq!(s.current_value.dword_value, SHIM_MCCOMPAT_ENABLE);
    }

    #[test]
    fn drs_ops_and_readback_roundtrip_auto_dgpu_and_igpu_only() {
        let mut session = MockDrsSession::default();
        assert_eq!(
            read_global_optimus_preference_with(&mut session).unwrap(),
            DrsGpuPreference::Auto
        );

        assert_eq!(
            set_global_optimus_preference_with(&mut session, DrsGpuPreference::Dgpu).unwrap(),
            DrsGpuPreference::Dgpu
        );
        assert_eq!(
            session.settings.get(&SHIM_MCCOMPAT_ID),
            Some(&SHIM_MCCOMPAT_ENABLE)
        );
        assert_eq!(
            session.settings.get(&SHIM_RENDERING_MODE_ID),
            Some(&SHIM_RENDERING_MODE_ENABLE)
        );
        assert_eq!(session.settings.get(&SHIM_RENDERING_OPTIONS_ID), None);
        assert_eq!(
            read_global_optimus_preference_with(&mut session).unwrap(),
            DrsGpuPreference::Dgpu
        );

        assert_eq!(
            set_global_optimus_preference_with(&mut session, DrsGpuPreference::IgpuOnly).unwrap(),
            DrsGpuPreference::IgpuOnly
        );
        assert_eq!(
            session.settings.get(&SHIM_MCCOMPAT_ID),
            Some(&SHIM_MCCOMPAT_INTEGRATED)
        );
        assert_eq!(
            session.settings.get(&SHIM_RENDERING_MODE_ID),
            Some(&SHIM_RENDERING_MODE_INTEGRATED)
        );
        assert_eq!(
            session.settings.get(&SHIM_RENDERING_OPTIONS_ID),
            Some(&SHIM_RENDERING_OPTIONS_IGPU_TRANSCODING)
        );
        assert_eq!(
            read_global_optimus_preference_with(&mut session).unwrap(),
            DrsGpuPreference::IgpuOnly
        );

        assert_eq!(
            set_global_optimus_preference_with(&mut session, DrsGpuPreference::Auto).unwrap(),
            DrsGpuPreference::Auto
        );
        assert!(session.settings.is_empty());
        assert_eq!(session.saved_count, 3);
        assert_eq!(
            read_global_optimus_preference_with(&mut session).unwrap(),
            DrsGpuPreference::Auto
        );
    }

    #[test]
    fn tile_mapping_and_unavailable_nvapi_fail_gracefully() {
        assert_eq!(
            preference_for_tile(GpuModeTile::Auto),
            Some(DrsGpuPreference::Auto)
        );
        assert_eq!(
            preference_for_tile(GpuModeTile::Optimus),
            Some(DrsGpuPreference::Auto)
        );
        assert_eq!(
            preference_for_tile(GpuModeTile::Dgpu),
            Some(DrsGpuPreference::Dgpu)
        );
        assert_eq!(
            preference_for_tile(GpuModeTile::IgpuOnly),
            Some(DrsGpuPreference::IgpuOnly)
        );
        assert_eq!(preference_for_tile(GpuModeTile::DgpuOnly), None);

        // Passive call without D0 fails gracefully when no NVIDIA GPU is awake/present.
        assert!(!is_drs_available(false));
        assert!(read_global_optimus_preference(false).is_err());

        let mut failing = MockDrsSession {
            fail_on_save: true,
            ..Default::default()
        };
        assert!(set_global_optimus_preference_with(&mut failing, DrsGpuPreference::Dgpu).is_err());
    }
}
