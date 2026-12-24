use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::{PlanError, planning::valid_date};

use super::{Artefact, Endpoint, EngineeringGraph, ExternalReference, RelationshipKind, invalid};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct RequirementId(pub u32);

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct RequirementRevisionId(pub u32);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Requirement {
    pub key: String,
    pub current: RequirementRevisionId,
    pub retirement: Option<Retirement>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RequirementRevision {
    pub requirement: RequirementId,
    pub previous: Option<RequirementRevisionId>,
    pub definition: RequirementDefinition,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RequirementDefinition {
    pub revision: String,
    pub statement: String,
    pub owner: String,
    pub rationale: String,
    pub source: Option<RequirementReference>,
    pub status: RequirementStatus,
    pub verification: Option<VerificationMethod>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RequirementReference {
    pub provider: String,
    pub object: String,
    pub link: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementStatus {
    #[default]
    Proposed,
    Active,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationMethod {
    Test,
    Inspection,
    Analysis,
    Demonstration,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Retirement {
    pub recorded: NaiveDate,
    pub recorded_by: String,
    pub reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Coverage {
    pub id: RequirementRevisionId,
    pub requirement: RequirementId,
    pub current: bool,
    pub retired: bool,
    pub unresolved_source: bool,
    pub missing_owner: bool,
    pub design: Vec<Endpoint>,
    pub work: Vec<Endpoint>,
    pub targets: Vec<Endpoint>,
    pub method: Option<VerificationMethod>,
    pub verification_tasks: Vec<Endpoint>,
}

impl EngineeringGraph {
    pub fn can_change_requirement_link(&self, relationship: super::Relationship) -> bool {
        match relationship.from {
            Endpoint::Requirement(id) => self.require_editable_revision(id).is_ok(),
            _ => true,
        }
    }

    pub fn requirements(&self) -> &BTreeMap<RequirementId, Requirement> {
        &self.requirements
    }

    pub fn requirement_revisions(&self) -> &BTreeMap<RequirementRevisionId, RequirementRevision> {
        &self.requirement_revisions
    }

    pub fn requirement_coverage(&self, target: Option<Endpoint>) -> Vec<Coverage> {
        let mut requirements: BTreeMap<_, _> = self
            .requirement_revisions
            .iter()
            .filter_map(|(&id, revision)| {
                let requirement = self.requirements.get(&revision.requirement)?;
                let definition = &revision.definition;
                Some((
                    id,
                    Coverage {
                        id,
                        requirement: revision.requirement,
                        current: requirement.current == id,
                        retired: requirement.retirement.is_some(),
                        unresolved_source: definition
                            .source
                            .as_ref()
                            .is_some_and(|source| source.link.is_none()),
                        missing_owner: definition.owner.trim().is_empty(),
                        design: Vec::new(),
                        work: Vec::new(),
                        targets: Vec::new(),
                        method: definition.verification,
                        verification_tasks: Vec::new(),
                    },
                ))
            })
            .collect();
        for relation in &self.relationships {
            let Endpoint::Requirement(id) = relation.from else {
                continue;
            };
            let Some(coverage) = requirements.get_mut(&id) else {
                continue;
            };
            let endpoints = match relation.kind {
                RelationshipKind::AllocatedTo => &mut coverage.design,
                RelationshipKind::ImplementedBy => &mut coverage.work,
                RelationshipKind::Targets => &mut coverage.targets,
                RelationshipKind::VerificationPlannedBy => &mut coverage.verification_tasks,
                _ => continue,
            };
            endpoints.push(relation.to);
        }
        requirements
            .into_values()
            .filter(|coverage| target.is_none_or(|target| coverage.targets.contains(&target)))
            .collect()
    }

    pub(super) fn new_requirement(
        &mut self,
        key: String,
        definition: RequirementDefinition,
    ) -> Result<(), PlanError> {
        let requirement = RequirementId(self.allocate_identity()?);
        let revision = RequirementRevisionId(self.allocate_identity()?);
        self.requirements.insert(
            requirement,
            Requirement {
                key: key.trim().into(),
                current: revision,
                retirement: None,
            },
        );
        self.requirement_revisions.insert(
            revision,
            RequirementRevision {
                requirement,
                previous: None,
                definition,
            },
        );
        Ok(())
    }

    pub(super) fn revise_requirement(
        &mut self,
        previous: RequirementRevisionId,
        definition: RequirementDefinition,
    ) -> Result<(), PlanError> {
        self.require_editable_revision(previous)?;
        let requirement = self
            .requirement_revisions
            .get(&previous)
            .ok_or_else(missing_revision)?
            .requirement;
        let id = RequirementRevisionId(self.allocate_identity()?);
        self.requirement_revisions.insert(
            id,
            RequirementRevision {
                requirement,
                previous: Some(previous),
                definition,
            },
        );
        self.requirements
            .get_mut(&requirement)
            .ok_or_else(missing_revision)?
            .current = id;
        let prior = Endpoint::Requirement(previous);
        let carried: Vec<_> = self
            .relationships
            .iter()
            .filter(|relation| relation.from == prior)
            .map(|relation| super::Relationship {
                from: Endpoint::Requirement(id),
                ..*relation
            })
            .collect();
        self.relationships.extend(carried);
        Ok(())
    }

    pub(super) fn update_requirement(
        &mut self,
        id: RequirementRevisionId,
        definition: RequirementDefinition,
    ) -> Result<(), PlanError> {
        self.require_editable_revision(id)?;
        let revision = self
            .requirement_revisions
            .get_mut(&id)
            .ok_or_else(missing_revision)?;
        if definition.revision.trim() != revision.definition.revision.trim() {
            return Err(invalid(
                "Create a new requirement revision to change its revision identifier.",
            ));
        }
        revision.definition = definition;
        Ok(())
    }

    pub(super) fn retire_requirement(
        &mut self,
        id: RequirementRevisionId,
        retirement: Retirement,
    ) -> Result<(), PlanError> {
        self.require_editable_revision(id)?;
        let requirement = self
            .requirement_revisions
            .get(&id)
            .ok_or_else(missing_revision)?
            .requirement;
        self.requirements
            .get_mut(&requirement)
            .ok_or_else(missing_revision)?
            .retirement = Some(retirement);
        Ok(())
    }

    pub(super) fn require_editable_revision(
        &self,
        id: RequirementRevisionId,
    ) -> Result<(), PlanError> {
        let requirement = self
            .requirement_revisions
            .get(&id)
            .and_then(|revision| self.requirements.get(&revision.requirement))
            .ok_or_else(missing_revision)?;
        if requirement.retirement.is_some() || requirement.current != id {
            return Err(invalid(
                "Historic and retired requirement revisions keep their recorded links and details.",
            ));
        }
        Ok(())
    }

    pub(super) fn validates_requirements(&self) -> Result<(), PlanError> {
        let mut keys = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for (&id, requirement) in &self.requirements {
            if requirement.key.trim().is_empty()
                || !keys.insert(requirement.key.trim().to_ascii_lowercase())
            {
                return Err(invalid("Enter a unique local requirement identifier."));
            }
            if let Some(retirement) = &requirement.retirement
                && (!valid_date(retirement.recorded)
                    || retirement.recorded_by.trim().is_empty()
                    || retirement.reason.trim().is_empty())
            {
                return Err(invalid("Enter the date, actor, and reason for retirement."));
            }
            let mut versions = BTreeSet::new();
            let mut cursor = Some(requirement.current);
            while let Some(version) = cursor {
                let revision = self
                    .requirement_revisions
                    .get(&version)
                    .ok_or_else(missing_revision)?;
                if revision.requirement != id
                    || !seen.insert(version)
                    || revision
                        .previous
                        .is_some_and(|previous| previous >= version)
                {
                    return Err(invalid("The requirement revision history is inconsistent."));
                }
                let definition = &revision.definition;
                if definition.statement.trim().is_empty()
                    || definition.revision.trim().is_empty()
                    || !versions.insert(definition.revision.trim().to_ascii_lowercase())
                {
                    return Err(invalid(
                        "Enter a statement and a unique revision for the requirement.",
                    ));
                }
                if let Some(reference) = &definition.source {
                    if reference.provider.trim().is_empty() || reference.object.trim().is_empty() {
                        return Err(invalid(
                            "Enter the external source and identifier, or keep this as a manual requirement.",
                        ));
                    }
                    if let Some(url) = &reference.link {
                        Artefact {
                            title: definition.statement.clone(),
                            reference: ExternalReference {
                                source: reference.provider.clone(),
                                object: reference.object.clone(),
                                url: url.clone(),
                                revision: Some(definition.revision.clone()),
                                observation: None,
                            },
                            archived: false,
                        }
                        .validate()?;
                    }
                }
                cursor = revision.previous;
            }
        }
        if seen.len() != self.requirement_revisions.len() {
            return Err(invalid("A requirement revision has no matching history."));
        }
        Ok(())
    }

    pub fn preserves_requirement_history(&self, previous: &Self) -> bool {
        previous.requirements.iter().all(|(id, old)| {
            self.requirements.get(id).is_some_and(|current| {
                current.key == old.key && (old.retirement.is_none() || old == current)
            })
        }) && previous.requirement_revisions.iter().all(|(&id, old)| {
            let Some(current) = self.requirement_revisions.get(&id) else {
                return false;
            };
            if current.requirement != old.requirement
                || current.previous != old.previous
                || current.definition.revision.trim() != old.definition.revision.trim()
            {
                return false;
            }
            if self.require_editable_revision(id).is_ok() {
                return true;
            }
            let endpoint = Endpoint::Requirement(id);
            current == old
                && self
                    .relationships
                    .iter()
                    .filter(|relation| relation.from == endpoint)
                    .eq(previous
                        .relationships
                        .iter()
                        .filter(|relation| relation.from == endpoint))
        })
    }
}

fn missing_revision() -> PlanError {
    invalid("The requirement revision no longer exists.")
}
