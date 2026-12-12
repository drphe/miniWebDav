use anyhow::Result;

#[cfg(windows)]
pub(crate) fn protect(input: &mut [u8], encrypt: bool) -> Result<Vec<u8>> {
    use std::ptr;
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let length = u32::try_from(input.len())?;
    let source = CRYPT_INTEGER_BLOB {
        pbData: input.as_mut_ptr(),
        cbData: length,
    };
    let mut target = CRYPT_INTEGER_BLOB::default();
    // DPAPI allocates the output and binds protected data to this Windows user.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &source,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut target,
            )
        } else {
            CryptUnprotectData(
                &source,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut target,
            )
        };
        input.fill(0);
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let buffer = std::slice::from_raw_parts_mut(target.pbData, target.cbData as usize);
        let result = buffer.to_vec();
        buffer.fill(0);
        LocalFree(target.pbData.cast());
        Ok(result)
    }
}

#[cfg(not(windows))]
pub(crate) fn protect(input: &mut [u8], _: bool) -> Result<Vec<u8>> {
    // NamedTempFile creates a user-only file on Unix.
    Ok(input.to_vec())
}
