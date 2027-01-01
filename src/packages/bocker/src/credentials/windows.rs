//! The Windows Credential Manager, which lists an entry as
//! `bocker:https://ghcr.io` under Generic Credentials.

use std::io;
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_NO_SUCH_LOGON_SESSION, ERROR_NOT_FOUND};
use windows_sys::Win32::Security::Credentials::{
    CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW,
    CredDeleteW, CredFree, CredReadW, CredWriteW,
};

use super::Problem;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn target(registry: &str) -> Vec<u16> {
    wide(&format!("bocker:{registry}"))
}

/// The last call's problem, or nothing when it only found no entry.
fn problem() -> Option<Problem> {
    let error = io::Error::last_os_error();
    let message = format!("the Windows Credential Manager: {error}");
    match error.raw_os_error().unwrap_or_default() as u32 {
        ERROR_NOT_FOUND => None,
        // A session without the user's password, such as over SSH.
        ERROR_NO_SUCH_LOGON_SESSION => Some(Problem::Unavailable(message)),
        _ => Some(Problem::Failed(message)),
    }
}

pub fn save(registry: &str, login: &str) -> Result<(), Problem> {
    // Some registries' access tokens are longer.
    if login.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
        return Err(Problem::Unavailable(format!(
            "the Windows Credential Manager takes only {CRED_MAX_CREDENTIAL_BLOB_SIZE} bytes, and this login has {}",
            login.len()
        )));
    }
    let (mut target, mut user) = (target(registry), wide("Bocker"));
    // SAFETY: every field of a CREDENTIALW may be zero.
    let mut entry: CREDENTIALW = unsafe { std::mem::zeroed() };
    entry.Type = CRED_TYPE_GENERIC;
    entry.TargetName = target.as_mut_ptr();
    entry.UserName = user.as_mut_ptr();
    entry.CredentialBlobSize = login.len() as u32;
    entry.CredentialBlob = login.as_ptr().cast_mut();
    entry.Persist = CRED_PERSIST_LOCAL_MACHINE;
    // SAFETY: the strings end with a zero and outlive the call, which only
    // reads the entry.
    if unsafe { CredWriteW(&entry, 0) } != 0 {
        return Ok(());
    }
    Err(problem().unwrap_or_else(|| {
        Problem::Failed("the Windows Credential Manager didn't save the login".into())
    }))
}

pub fn load(registry: &str) -> Result<Option<String>, Problem> {
    let target = target(registry);
    let mut entry: *mut CREDENTIALW = ptr::null_mut();
    // SAFETY: the name ends with a zero, and `entry` takes the result.
    if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut entry) } == 0 {
        return problem().map_or(Ok(None), Err);
    }
    // SAFETY: on success `entry` is valid until CredFree. An empty entry may
    // have no data at all.
    let login = unsafe {
        let login = if (*entry).CredentialBlob.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(
                (*entry).CredentialBlob,
                (*entry).CredentialBlobSize as usize,
            )
            .to_vec()
        };
        CredFree(entry.cast());
        login
    };
    String::from_utf8(login)
        .map(Some)
        .map_err(|_| Problem::Failed("the Credential Manager has a login that isn't text".into()))
}

pub fn forget(registry: &str) -> Result<(), Problem> {
    let target = target(registry);
    // SAFETY: the name ends with a zero.
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0 {
        return Ok(());
    }
    problem().map_or(Ok(()), Err)
}
