use crate::window_info::wide;
use anyhow::{Result, anyhow};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ, RegCloseKey, RegDeleteValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "RoyoVoz";

pub fn is_enabled() -> bool {
    unsafe {
        let mut hkey: HKEY = core::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return false;
        }
        let mut size: u32 = 0;
        let rc = RegQueryValueExW(
            hkey,
            wide(VALUE_NAME).as_ptr(),
            core::ptr::null(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            &mut size,
        );
        RegCloseKey(hkey);
        rc == 0 && size > 0
    }
}

pub fn set_enabled(enabled: bool) -> Result<()> {
    unsafe {
        let mut hkey: HKEY = core::ptr::null_mut();
        let rc = RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, KEY_WRITE, &mut hkey);
        if rc != 0 {
            return Err(anyhow!("No se pudo abrir la clave de inicio de Windows (error {rc})"));
        }
        if enabled {
            let exe = std::env::current_exe()?;
            let cmd = format!("\"{}\"", exe.display());
            let wcmd = wide(&cmd);
            let bytes = (wcmd.len() * 2) as u32;
            let rc2 = RegSetValueExW(
                hkey,
                wide(VALUE_NAME).as_ptr(),
                0,
                REG_SZ,
                wcmd.as_ptr() as *const u8,
                bytes,
            );
            RegCloseKey(hkey);
            if rc2 != 0 {
                return Err(anyhow!("No se pudo registrar el inicio automático (error {rc2})"));
            }
        } else {
            let _ = RegDeleteValueW(hkey, wide(VALUE_NAME).as_ptr());
            RegCloseKey(hkey);
        }
        Ok(())
    }
}
