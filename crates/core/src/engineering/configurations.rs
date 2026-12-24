use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::{PlanError, project_records::AcceptedException};

use super::{ArtefactId, EngineeringGraph, ExternalReference, invalid};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ConfigurationId(pub u32);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Configuration {
    pub manifest: DraftManifest,
    pub predecessor: Option<ConfigurationId>,
    pub release: Option<ReleasedConfiguration>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DraftManifest {
    pub title: String,
    pub owner: String,
    pub revision: String,
    pub entries: BTreeMap<String, DraftEntry>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DraftEntry {
    pub kind: ComponentKind,
    pub required: bool,
    pub pin: Option<ArtefactPin>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentKind {
    Pcb,
    Mechanical,
    Firmware,
    Bom,
    Other,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ArtefactPin {
    pub artefact: ArtefactId,
    pub assurance: RevisionAssurance,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionAssurance {
    VersionLabel,
    ContentHash,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ManifestEntry {
    pub kind: ComponentKind,
    pub required: bool,
    pub source: Option<ManifestSource>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ManifestSource {
    pub pin: ArtefactPin,
    pub title: String,
    pub reference: ExternalReference,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReleasedConfiguration {
    pub released: NaiveDate,
    pub released_by: String,
    pub entries: BTreeMap<String, ManifestEntry>,
    pub exceptions: BTreeMap<String, AcceptedException>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ReleaseApproval {
    pub released: NaiveDate,
    pub released_by: String,
    pub reviewed: DraftManifest,
    pub reviewed_entries: BTreeMap<String, ManifestEntry>,
    pub exceptions: BTreeMap<String, AcceptedException>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct EntryChange {
    pub component: String,
    pub before: Option<ManifestEntry>,
    pub after: Option<ManifestEntry>,
}

impl EngineeringGraph {
    pub fn configurations(&self) -> &BTreeMap<ConfigurationId, Configuration> {
        &self.configurations
    }

    pub fn configuration_entries(
        &self,
        id: ConfigurationId,
    ) -> Result<BTreeMap<String, ManifestEntry>, PlanError> {
        let configuration = self
            .configurations
            .get(&id)
            .ok_or_else(missing_configuration)?;
        if let Some(snapshot) = &configuration.release {
            return Ok(snapshot.entries.clone());
        }
        self.resolve_manifest(&configuration.manifest)
    }

    pub fn compare_configurations(
        &self,
        before: ConfigurationId,
        after: ConfigurationId,
    ) -> Result<Vec<EntryChange>, PlanError> {
        let before = self.configuration_entries(before)?;
        let after = self.configuration_entries(after)?;
        let components: BTreeSet<_> = before.keys().chain(after.keys()).collect();
        Ok(components
            .into_iter()
            .filter_map(|component| {
                let previous = before.get(component);
                let revised = after.get(component);
                (!matches!((previous, revised), (Some(a), Some(b)) if a.same_reference(b))).then(
                    || EntryChange {
                        component: component.clone(),
                        before: previous.cloned(),
                        after: revised.cloned(),
                    },
                )
            })
            .collect())
    }

    pub(super) fn save_configuration(
        &mut self,
        id: Option<ConfigurationId>,
        manifest: DraftManifest,
    ) -> Result<(), PlanError> {
        if let Some(id) = id {
            let configuration = self
                .configurations
                .get_mut(&id)
                .ok_or_else(missing_configuration)?;
            if configuration.release.is_some() {
                return Err(invalid(
                    "A released configuration is immutable. Copy it to a new revision before editing.",
                ));
            }
            configuration.manifest = manifest;
        } else {
            let id = ConfigurationId(self.allocate_identity()?);
            self.configurations.insert(
                id,
                Configuration {
                    manifest,
                    predecessor: None,
                    release: None,
                },
            );
        }
        Ok(())
    }

    pub(super) fn revise_configuration(
        &mut self,
        id: ConfigurationId,
        revision: String,
    ) -> Result<(), PlanError> {
        let source = self
            .configurations
            .get(&id)
            .ok_or_else(missing_configuration)?;
        let released = source.release.as_ref().ok_or_else(|| {
            invalid("Release this configuration before creating its next revision.")
        })?;
        let entries = released.entries.clone();
        let mut manifest = source.manifest.clone();
        manifest.revision = revision;
        for (component, entry) in entries {
            if let Some(source) = entry.source {
                let matches = |artefact: &super::Artefact| {
                    artefact.title == source.title && artefact.reference == source.reference
                };
                if self
                    .artefacts
                    .get(&source.pin.artefact)
                    .is_some_and(matches)
                {
                    continue;
                }
                let artefact = if let Some(id) = self
                    .artefacts
                    .iter()
                    .find_map(|(&id, artefact)| matches(artefact).then_some(id))
                {
                    id
                } else {
                    let id = ArtefactId(self.allocate_identity()?);
                    self.artefacts.insert(
                        id,
                        super::Artefact {
                            title: source.title,
                            reference: source.reference,
                            archived: true,
                        },
                    );
                    id
                };
                if let Some(draft) = manifest.entries.get_mut(&component) {
                    draft.pin = Some(ArtefactPin {
                        artefact,
                        assurance: source.pin.assurance,
                    });
                }
            }
        }
        let revised = ConfigurationId(self.allocate_identity()?);
        self.configurations.insert(
            revised,
            Configuration {
                manifest,
                predecessor: Some(id),
                release: None,
            },
        );
        Ok(())
    }

    pub(super) fn release_configuration(
        &mut self,
        id: ConfigurationId,
        approval: ReleaseApproval,
    ) -> Result<(), PlanError> {
        let configuration = self
            .configurations
            .get(&id)
            .ok_or_else(missing_configuration)?;
        if configuration.release.is_some() {
            return Err(invalid(
                "This configuration is already released. Create a new revision to make changes.",
            ));
        }
        let entries = self.resolve_manifest(&configuration.manifest)?;
        if configuration.manifest != approval.reviewed || entries != approval.reviewed_entries {
            return Err(invalid(
                "The configuration or its references changed after review. Review the current manifest before releasing it.",
            ));
        }
        let released = ReleasedConfiguration {
            released: approval.released,
            released_by: approval.released_by,
            entries,
            exceptions: approval.exceptions,
        };
        released.validate(&configuration.manifest)?;
        self.configurations
            .get_mut(&id)
            .ok_or_else(missing_configuration)?
            .release = Some(released);
        Ok(())
    }

    pub(super) fn validate_configurations(&self) -> Result<(), PlanError> {
        let mut revisions = BTreeSet::new();
        for (&id, configuration) in &self.configurations {
            let manifest = &configuration.manifest;
            if [
                manifest.title.trim(),
                manifest.owner.trim(),
                manifest.revision.trim(),
            ]
            .contains(&"")
            {
                return Err(invalid("Enter a configuration name, owner, and revision."));
            }
            if !revisions.insert((manifest.title.trim(), manifest.revision.trim())) {
                return Err(invalid(
                    "Use a different revision for each configuration with the same name.",
                ));
            }
            if let Some(predecessor) = configuration.predecessor
                && (predecessor >= id
                    || !self
                        .configurations
                        .get(&predecessor)
                        .is_some_and(|source| source.release.is_some()))
            {
                return Err(invalid(
                    "The configuration is missing its released predecessor.",
                ));
            }
            if let Some(released) = &configuration.release {
                released.validate(manifest)?;
            } else {
                self.resolve_manifest(manifest)?;
            }
        }
        Ok(())
    }

    pub fn preserves_released_configurations(&self, previous: &Self) -> bool {
        previous
            .configurations
            .iter()
            .all(|(id, old)| old.release.is_none() || self.configurations.get(id) == Some(old))
    }

    pub(crate) fn validates_new_releases(&self, previous: &Self) -> Result<(), PlanError> {
        for (id, configuration) in &self.configurations {
            if let Some(released) = &configuration.release
                && previous
                    .configurations
                    .get(id)
                    .is_none_or(|old| old.release.is_none())
                && released.entries != self.resolve_manifest(&configuration.manifest)?
            {
                return Err(invalid(
                    "Newly released entries must match the reviewed source references.",
                ));
            }
        }
        Ok(())
    }

    fn resolve_manifest(
        &self,
        manifest: &DraftManifest,
    ) -> Result<BTreeMap<String, ManifestEntry>, PlanError> {
        manifest
            .entries
            .iter()
            .map(|(component, entry)| {
                if component.trim().is_empty() {
                    return Err(invalid("Enter a name for each configuration component."));
                }
                let source = entry
                    .pin
                    .map(|pin| {
                        let artefact = self.artefacts.get(&pin.artefact).ok_or_else(|| {
                            invalid(format!(
                                "Choose an existing engineering artefact for {component}."
                            ))
                        })?;
                        let source = ManifestSource {
                            pin,
                            title: artefact.title.clone(),
                            reference: artefact.reference.clone(),
                        };
                        source.validate()?;
                        Ok(source)
                    })
                    .transpose()?;
                Ok((
                    component.clone(),
                    ManifestEntry {
                        kind: entry.kind,
                        required: entry.required,
                        source,
                    },
                ))
            })
            .collect()
    }
}

impl ManifestEntry {
    fn same_reference(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.required == other.required
            && match (&self.source, &other.source) {
                (Some(left), Some(right)) => {
                    left.pin.assurance == right.pin.assurance
                        && left.title == right.title
                        && left.reference == right.reference
                }
                (None, None) => true,
                _ => false,
            }
    }

    pub fn missing_required_revision(&self) -> bool {
        self.required
            && self
                .source
                .as_ref()
                .is_none_or(|source| !source.has_explicit_revision())
    }
}

impl ManifestSource {
    pub fn has_explicit_revision(&self) -> bool {
        let Some(revision) = self.reference.revision.as_deref() else {
            return false;
        };
        let provider = self.reference.source.to_ascii_lowercase();
        let git = matches!(provider.trim(), "git" | "github" | "gitlab" | "bitbucket");
        !revision.trim().is_empty()
            && (!git || self.pin.assurance == RevisionAssurance::ContentHash)
    }

    fn validate(&self) -> Result<(), PlanError> {
        if self.pin.assurance == RevisionAssurance::ContentHash
            && !self.reference.revision.as_ref().is_some_and(|revision| {
                matches!(revision.len(), 40 | 64)
                    && revision.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        {
            return Err(invalid(
                "A content hash must be a complete 40- or 64-digit hexadecimal revision. Use a version label for other references.",
            ));
        }
        super::Artefact {
            title: self.title.clone(),
            reference: self.reference.clone(),
            archived: false,
        }
        .validate()
    }
}

impl ReleasedConfiguration {
    fn validate(&self, manifest: &DraftManifest) -> Result<(), PlanError> {
        if self.released_by.trim().is_empty()
            || !crate::planning::valid_date(self.released)
            || self.entries.is_empty()
        {
            return Err(invalid(
                "Record the release date, release actor, and at least one configuration entry.",
            ));
        }
        if self.entries.len() != manifest.entries.len() {
            return Err(invalid(
                "The released snapshot does not match the manifest entries.",
            ));
        }
        for (component, entry) in &self.entries {
            let matching = manifest.entries.get(component).is_some_and(|draft| {
                draft.kind == entry.kind
                    && draft.required == entry.required
                    && draft.pin == entry.source.as_ref().map(|source| source.pin)
            });
            if !matching || component.trim().is_empty() {
                return Err(invalid(
                    "The released snapshot does not match the manifest entries.",
                ));
            }
            if let Some(source) = &entry.source {
                source.validate()?;
            }
            if entry.missing_required_revision() && !self.exceptions.contains_key(component) {
                return Err(invalid(format!(
                    "Record an explicit revision or a named exception for {component}."
                )));
            }
        }
        if self.exceptions.iter().any(|(component, approval)| {
            !self
                .entries
                .get(component)
                .is_some_and(ManifestEntry::missing_required_revision)
                || approval.approved_by.trim().is_empty()
                || approval.description.trim().is_empty()
        }) {
            return Err(invalid(
                "Record a named approver and rationale for each exception on an unresolved required entry.",
            ));
        }
        Ok(())
    }
}

fn missing_configuration() -> PlanError {
    invalid("This configuration no longer exists.")
}
