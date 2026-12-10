#![deny(unsafe_op_in_unsafe_fn)]

use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows::core::{PCWSTR, w};

use crate::error::{AppError, Result};

const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE_NAME: PCWSTR = w!("NetSpeedBar");

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was opened via RegOpenKeyExW / RegCreateKeyExW and not closed yet.
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }
}

pub fn is_enabled() -> bool {
    let mut key = HKEY::default();
    // SAFETY: Opening HKCU Run key read-only; closed by RegKeyGuard.
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_READ, &mut key) };
    if status.0 != 0 || key.is_invalid() {
        return false;
    }
    let _guard = RegKeyGuard(key);

    let mut size: u32 = 0;
    // SAFETY: Querying size of REG_SZ Run entry to check presence without allocating.
    let err = unsafe {
        RegGetValueW(
            key,
            PCWSTR::null(),
            VALUE_NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    err.0 == 0 && size > 2
}

pub fn set_enabled(enable: bool) -> Result<()> {
    let mut key = HKEY::default();
    // SAFETY: Opening/creating HKCU Run key with KEY_SET_VALUE; closed by RegKeyGuard.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            Some(0),
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    };
    if status.0 != 0 || key.is_invalid() {
        return Err(AppError::Win32("RegCreateKeyExW", status.0));
    }
    let _guard = RegKeyGuard(key);

    if !enable {
        // SAFETY: Removing Run value from open HKCU Run key.
        let del = unsafe { RegDeleteValueW(key, VALUE_NAME) };
        if del.0 != 0 && del.0 != ERROR_FILE_NOT_FOUND.0 {
            return Err(AppError::Win32("RegDeleteValueW", del.0));
        }
        return Ok(());
    }

    let mut path_buf = [0u16; 1024];
    // SAFETY: Reading current executable path into stack buffer.
    let len = unsafe { GetModuleFileNameW(None, &mut path_buf) } as usize;
    if len == 0 || len >= path_buf.len() - 4 {
        return Err(AppError::Win32("GetModuleFileNameW", 0));
    }

    let mut quoted = Vec::with_capacity(len + 3);
    quoted.push(u16::from(b'"'));
    quoted.extend_from_slice(&path_buf[..len]);
    quoted.push(u16::from(b'"'));
    quoted.push(0);

    // SAFETY: Converting u16 slice to byte slice of exact length `quoted.len() * 2` for RegSetValueExW.
    let byte_slice = unsafe {
        std::slice::from_raw_parts(
            quoted.as_ptr().cast::<u8>(),
            quoted.len() * std::mem::size_of::<u16>(),
        )
    };
    // SAFETY: Writing REG_SZ executable command into HKCU Run key.
    let set_status = unsafe { RegSetValueExW(key, VALUE_NAME, Some(0), REG_SZ, Some(byte_slice)) };
    if set_status.0 != 0 {
        return Err(AppError::Win32("RegSetValueExW", set_status.0));
    }
    Ok(())
}
