//! No window: this version of the companion has none yet, and a session without a graphical login has none at
//! all. The page's request answers `confirmation-unavailable` with the command to run in a terminal instead.

use super::{Confirmer, Outcome, Request};
use std::sync::atomic::AtomicBool;

pub struct UnavailableConfirmer;

impl Confirmer for UnavailableConfirmer {
    fn available(&self) -> bool {
        false
    }

    fn confirm(&self, _request: &Request, _cancel: &AtomicBool) -> Outcome {
        Outcome::Unavailable
    }
}
