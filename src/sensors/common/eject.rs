//! Eject results as notifications, for the Disk launcher and
//! Eject USB: the drive's name as the title, and what happened and what to do next as the body.

use crate::i18n::{t, t_args};
use crate::platform::EjectError;

/// The notification for ejecting the drive called `name`.
pub fn notice(name: &str, result: &Result<(), EjectError>) -> (String, String) {
    let body = match result {
        Ok(()) => t("eject.done"),
        Err(EjectError::InUse(Some(app))) => t_args("eject.inUseBy", &[("app", app)]),
        Err(EjectError::InUse(None)) => t("eject.inUse"),
        Err(EjectError::NotEjectable) => t("eject.notEjectable"),
        Err(EjectError::Failed(reason)) => {
            tracing::warn!("ejecting {name} failed: {reason}");
            t("eject.failed")
        }
    };
    (name.to_owned(), body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wording_of_each_result() {
        let name = "STICK (E:)";
        assert_eq!(
            notice(name, &Ok(())),
            (name.into(), "Ejected. You can take it out now.".into())
        );
        let body = |error| notice(name, &Err(error)).1;
        assert_eq!(
            body(EjectError::InUse(Some("WINWORD.EXE".into()))),
            "WINWORD.EXE has something open on it. Close that, then eject again."
        );
        assert_eq!(
            body(EjectError::InUse(None)),
            "Something on it is still open. Close its files and windows, then eject again."
        );
        assert_eq!(
            body(EjectError::NotEjectable),
            "This drive is built in, or already gone."
        );
        assert_eq!(
            body(EjectError::Failed("x".into())),
            "Windows could not eject it. If it fails again, shut down before taking it out."
        );
    }
}
