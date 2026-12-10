//! Updates in the list (`crate::update`): the daily check run off the
//! screen while the list runs, the footer's word on what it found,
//! `/update` to install the latest now and `/whatsnew` for its notes in the
//! reader.

use super::app::{App, Done};
use crate::update;
use rl_core::Home;

/// How often the list looks whether a check is due (`update::EVERY`).
const LOOK: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// The daily check, for as long as the list runs: none for a build from a
/// checkout. Each looks at `setup.update` as it is then.
pub fn watch(home: Home) {
    if update::dev() {
        return;
    }
    tokio::spawn(async move {
        loop {
            let h = home.clone();
            let ran = tokio::task::spawn_blocking(move || update::check(&h, update::mode(&h), false)).await;
            if let Ok(Err(e)) = ran {
                tracing::debug!("update check: {e:#}");
            }
            tokio::time::sleep(LOOK).await;
        }
    });
}

impl App {
    /// `/update`: the latest release installed now, off the screen.
    pub(super) fn update_now(&mut self) {
        if update::dev() {
            return self.say("this rl is a build from a checkout: update it with git pull and scripts/install");
        }
        self.say("updating…");
        let home = self.home.clone();
        self.work.spawn(async move {
            let ran = tokio::task::spawn_blocking(move || update::check(&home, update::UpdateMode::Notify, true)).await;
            let said = match ran {
                Ok(Ok(o)) => o.said(),
                Ok(Err(e)) => format!("/update: {e:#}"),
                Err(e) => format!("/update: {e}"),
            };
            Done::said(&said)
        });
    }

    /// `/whatsnew`: the latest release's notes in the reader; the footer
    /// stops saying what arrived.
    pub(super) fn whats_new(&mut self) {
        let file = update::whats_new(&self.home);
        if !file.is_file() {
            return self.say("no release notes yet: they come with the first check (rl update --check)");
        }
        if let Err(e) = update::seen(&self.home) {
            tracing::debug!("whatsnew not kept as seen: {e:#}");
        }
        self.open_reader(&file.to_string_lossy());
    }

    /// The footer's word on updates, read again only when its file
    /// changed.
    pub fn update_notice(&self) -> Option<String> {
        let file = update::state_file(&self.home);
        let at = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        let mut seen = self.update.borrow_mut();
        if seen.0 != at || (at.is_none() && seen.1.is_some()) {
            *seen = (at, update::notice(&self.home));
        }
        seen.1.clone()
    }
}
