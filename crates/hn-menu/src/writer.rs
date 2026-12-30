//! Ordered full-durability writes. Until a write finishes, keep only the newest waiting snapshot.
use crate::{MatchPlan, Places, Since, memory::Preferences};
use std::thread::JoinHandle;

#[derive(Default, Debug)]
pub struct Writer {
    running: Option<JoinHandle<(Since, Result<(), String>)>>,
    pending: Option<(Places, Preferences)>,
}
impl Writer {
    pub fn request(
        &mut self,
        places: &Places,
        plan: &MatchPlan,
        set_up: bool,
        since: &mut Since,
    ) -> Result<(), String> {
        self.pending = Some((places.clone(), Preferences::of(plan, set_up)));
        self.poll(since)
    }
    pub fn poll(&mut self, since: &mut Since) -> Result<(), String> {
        if self.running.as_ref().is_some_and(|job| !job.is_finished()) {
            return Ok(());
        }
        self.advance(since)
    }
    fn advance(&mut self, since: &mut Since) -> Result<(), String> {
        let mut result = Ok(());
        if let Some(job) = self.running.take() {
            let (saved, done) = job.join().map_err(|_| "The settings writer stopped.")?;
            *since = saved;
            result = done;
        }
        if let Some((places, prefs)) = self.pending.take()
            && since.0.as_ref() != Some(&prefs)
        {
            let mut last = since.clone();
            self.running = Some(
                std::thread::Builder::new()
                    .name("Lobby settings".into())
                    .spawn(move || {
                        let done = places.store_preferences(prefs, &mut last);
                        (last, done)
                    })
                    .map_err(|e| e.to_string())?,
            );
        }
        result
    }
    pub fn flush(&mut self, since: &mut Since) -> Result<(), String> {
        let mut result = Ok(());
        while self.running.is_some() || self.pending.is_some() {
            result = result.and(self.advance(since));
        }
        result
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        if let Err(e) = self.flush(&mut Since::default()) {
            eprintln!("Couldn’t save settings. {e}");
        }
    }
}
