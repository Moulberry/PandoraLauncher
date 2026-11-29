/// Mod profile data model.
///
/// A profile is a named snapshot of which mods are enabled/disabled in an
/// instance.  It is stored as a simple list of *disabled* mod filenames
/// (without the `.disabled` extension suffix) so that adding new mods to the
/// instance automatically makes them "enabled" in every existing profile.

use std::{collections::BTreeSet, sync::Arc};

use serde::{Deserialize, Serialize};

/// Unique identifier for a mod profile within an instance.
pub type ModProfileId = u64;

/// A single named mod profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModProfile {
    /// Stable numeric id, never reused within the same instance.
    pub id: ModProfileId,
    /// Human-readable name chosen by the user (e.g. "Full" or "Server-safe").
    pub name: Arc<str>,
    /// Set of mod filenames (stem only, no `.disabled` extension) that are
    /// **disabled** when this profile is active.
    #[serde(default)]
    pub disabled_mods: BTreeSet<Arc<str>>,
}

/// All profiles for one instance plus which one is currently active.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ModProfiles {
    /// All defined profiles.
    #[serde(default)]
    pub profiles: Vec<ModProfile>,
    /// `None` = no profile selected (mods are whatever is on disk).
    /// `Some(id)` = the profile with that id is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile: Option<ModProfileId>,
    /// Counter used to generate unique ids.
    #[serde(default)]
    next_id: ModProfileId,
}

impl ModProfiles {
    /// Create a new profile with the given name and disabled-mod set,
    /// returning its assigned id.
    pub fn create_profile(&mut self, name: Arc<str>, disabled_mods: BTreeSet<Arc<str>>) -> ModProfileId {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.profiles.push(ModProfile { id, name, disabled_mods });
        id
    }

    /// Remove a profile by id.  Returns `true` if it existed.
    pub fn delete_profile(&mut self, id: ModProfileId) -> bool {
        let len_before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        if self.active_profile == Some(id) {
            self.active_profile = None;
        }
        self.profiles.len() != len_before
    }

    /// Rename a profile.  Returns `true` if it existed.
    pub fn rename_profile(&mut self, id: ModProfileId, name: Arc<str>) -> bool {
        if let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) {
            p.name = name;
            true
        } else {
            false
        }
    }

    /// Return the currently active `ModProfile`, if any.
    pub fn active(&self) -> Option<&ModProfile> {
        self.active_profile
            .and_then(|id| self.profiles.iter().find(|p| p.id == id))
    }
}
