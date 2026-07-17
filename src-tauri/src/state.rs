use std::sync::Mutex;

use crate::config::Settings;
use crate::pipeline::SessionHandle;

/// Shared app state: the current live/test analysis session (if any) and the
/// persisted user settings.
pub struct AppState {
    pub session: Mutex<Option<SessionHandle>>,
    pub settings: Mutex<Settings>,
}

impl AppState {
    pub fn new(settings: Settings) -> Self {
        Self {
            session: Mutex::new(None),
            settings: Mutex::new(settings),
        }
    }
}
