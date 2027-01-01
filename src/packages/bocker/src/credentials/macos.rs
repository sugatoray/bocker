//! The macOS keychain. Keychain Access shows an entry as `Bocker`, with the
//! registry's address as its account.

use security_framework::base::Error;
use security_framework::passwords::{
    PasswordOptions, delete_generic_password, generic_password, set_generic_password,
};

use super::Problem;

const SERVICE: &str = "Bocker";

const ITEM_NOT_FOUND: i32 = -25300;
/// No keychain at all, none chosen as the default, or one that is locked in a
/// session that can't show a window, such as over SSH.
const ABSENT: [i32; 3] = [-25291, -25307, -25308];

fn problem(error: Error) -> Problem {
    let message = format!("the macOS keychain: {error}");
    if ABSENT.contains(&error.code()) {
        Problem::Unavailable(message)
    } else {
        Problem::Failed(message)
    }
}

pub fn save(registry: &str, login: &str) -> Result<(), Problem> {
    set_generic_password(SERVICE, registry, login.as_bytes()).map_err(problem)
}

pub fn load(registry: &str) -> Result<Option<String>, Problem> {
    match generic_password(PasswordOptions::new_generic_password(SERVICE, registry)) {
        Ok(login) => String::from_utf8(login)
            .map(Some)
            .map_err(|_| Problem::Failed("the keychain has a login that isn't text".into())),
        Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
        Err(error) => Err(problem(error)),
    }
}

pub fn forget(registry: &str) -> Result<(), Problem> {
    match delete_generic_password(SERVICE, registry) {
        Err(error) if error.code() != ITEM_NOT_FOUND => Err(problem(error)),
        _ => Ok(()),
    }
}
