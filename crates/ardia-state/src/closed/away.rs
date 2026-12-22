use super::{ClosedLists, ClosedTab, PURGED_AFTER_MS};
use crate::ProfileId;
use crate::model::Millis;

pub type CleanedUp = (ProfileId, String, Millis);

impl ClosedTab {
    pub fn sync_key(&self) -> Option<String> {
        let id = || self.tab_id.as_ref().map(|id| id.as_str().to_owned());
        self.pin_key.clone().or_else(id)
    }

    pub fn cleaned_up(&self) -> Option<CleanedUp> {
        Some((
            self.tab.profile_id.clone(),
            self.sync_key()?,
            self.closed_at,
        ))
    }
}

impl ClosedLists {
    pub fn purge_week_old(&mut self, now: Millis) {
        let young = |closed_at: Millis| now - closed_at < PURGED_AFTER_MS;
        self.deleted_groups.retain(|c| young(c.closed_at));
        let aged_out = self.cleaned_tabs.iter().filter(|c| !young(c.closed_at));
        self.away_since_load = aged_out.filter_map(ClosedTab::cleaned_up).collect();
        self.cleaned_tabs.retain(|c| young(c.closed_at));
        for list in self.private_cleaned.values_mut() {
            list.retain(|c| young(c.closed_at));
        }
    }

    pub fn keep_away(&mut self, left_out: Vec<CleanedUp>) {
        self.away_since_load.extend(left_out);
    }
}
