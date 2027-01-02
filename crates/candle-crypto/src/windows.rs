//! User-scoped DPAPI for local secrets and portable API key wrappers.
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB as Blob, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};
use zeroize::Zeroize;

/// Call DPAPI without any UI or machine-wide scope. Bind the opaque blob
/// to a caller-defined purpose so a renamed credential cannot be substituted.
pub fn user_data(input: &[u8], purpose: &[u8], protect: bool) -> Result<Vec<u8>, &'static str> {
    fn blob(data: &[u8]) -> Result<Blob, &'static str> {
        Ok(Blob {
            cbData: u32::try_from(data.len()).map_err(|_| "DPAPI input too large")?,
            pbData: data.as_ptr().cast_mut(),
        })
    }
    let source = blob(input)?;
    let entropy = blob(purpose)?;
    let mut result = Blob {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: both input blobs borrow live, immutable bytes for the duration
    // of the synchronous call. DPAPI allocates the output with LocalAlloc.
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &source,
                null(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        } else {
            CryptUnprotectData(
                &source,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        }
    };
    if ok == 0 || result.pbData.is_null() {
        return Err("Windows user protection failed");
    }
    // SAFETY: the successful call supplies exactly cbData bytes, which remain
    // writable and owned by this call until released with LocalFree.
    unsafe {
        let data = std::slice::from_raw_parts_mut(result.pbData, result.cbData as usize);
        let owned = data.to_vec();
        data.zeroize();
        LocalFree(result.pbData.cast());
        Ok(owned)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn purpose_bound_roundtrip() {
        let data = super::user_data(b"sample", b"first", true).unwrap();
        assert_ne!(data, b"sample");
        assert_eq!(super::user_data(&data, b"first", false).unwrap(), b"sample");
        assert!(super::user_data(&data, b"second", false).is_err());
    }
}
