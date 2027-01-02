//! Answers asked for in the background and given from memory: the list draws
//! what was last said and never waits. What asks, claims what is due (one
//! question is never asked twice at once) and answers it when it has heard.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Kept<T> {
    said: Option<T>,
    asked: Option<Instant>,
    heard: Option<Instant>,
    asking: bool,
}

/// What was last said, by question. A clone is the same answers.
pub struct Asked<K, T>(Arc<Mutex<HashMap<K, Kept<T>>>>);

impl<K, T> Clone for Asked<K, T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<K, T> Default for Asked<K, T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<K: Eq + Hash + Clone, T: Clone> Asked<K, T> {
    /// Whether to ask `key` now: never asked, or `due` says so of what was
    /// last said and how long ago it was asked. On yes it counts as being
    /// asked until it is answered.
    pub fn claim(&self, key: &K, due: impl FnOnce(Option<&T>, Duration) -> bool) -> bool {
        let mut all = self.0.lock().unwrap();
        let k = all.entry(key.clone()).or_insert(Kept {
            said: None,
            asked: None,
            heard: None,
            asking: false,
        });
        if k.asking || k.asked.is_some_and(|t| !due(k.said.as_ref(), t.elapsed())) {
            return false;
        }
        k.asking = true;
        k.asked = Some(Instant::now());
        true
    }

    /// The answer to a claimed question. `None`, nobody would say: what was
    /// last said stands.
    pub fn answer(&self, key: &K, said: Option<T>) {
        if let Some(k) = self.0.lock().unwrap().get_mut(key) {
            k.asking = false;
            if said.is_some() {
                k.said = said;
                k.heard = Some(Instant::now());
            }
        }
    }

    /// What was last said of `key`, unless that is older than `most`.
    pub fn said(&self, key: &K, most: Duration) -> Option<T> {
        let all = self.0.lock().unwrap();
        let k = all.get(key)?;
        k.heard.filter(|t| t.elapsed() <= most)?;
        k.said.clone()
    }

    /// Whether `key` is being asked now.
    pub fn is_asking(&self, key: &K) -> bool {
        self.0.lock().unwrap().get(key).is_some_and(|k| k.asking)
    }

    /// Waits until nothing is being asked: on that, not on a time, though
    /// not past a minute.
    #[cfg(test)]
    pub async fn idle(&self) {
        let end = Instant::now() + Duration::from_secs(60);
        while self.0.lock().unwrap().values().any(|k| k.asking) {
            assert!(Instant::now() < end, "never answered");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(3600);

    #[test]
    fn a_question_is_asked_once_at_a_time_and_a_failure_keeps_the_last_answer() {
        let a: Asked<&str, u8> = Asked::default();
        let always = |_: Option<&u8>, _| true;
        assert_eq!(a.said(&"q", LONG), None);
        assert!(a.claim(&"q", |_, _| false), "never asked: due whatever the rule");
        assert!(!a.claim(&"q", always), "being asked");
        a.answer(&"q", Some(1));
        assert_eq!(a.said(&"q", LONG), Some(1));
        assert!(
            !a.claim(&"q", |said, _| said != Some(&1)),
            "the rule sees what was said"
        );
        assert!(a.claim(&"q", always));
        assert_eq!(a.said(&"q", LONG), Some(1), "stands while asked again");
        a.answer(&"q", None);
        assert_eq!(a.said(&"q", LONG), Some(1), "and where nobody would say");
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(a.said(&"q", Duration::ZERO), None, "but not past its time");
    }
}
