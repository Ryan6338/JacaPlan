use super::{MasterView, open, relative_path};
use anyhow::{Context, Result};
use jacaplan_core::master::{ExternalWindow, StandaloneLink, StandaloneLinks};
use std::path::Path;

pub struct Refresh {
    pub links: StandaloneLinks,
    pub warnings: Vec<String>,
}

/// Resolve incoming links through the governing master without writing either source.
pub fn read(path: &Path, child: &Path) -> Result<Refresh> {
    let path = path.canonicalize()?;
    let child = child.canonicalize()?;
    let (master, _) = open(&path)?;
    let view = MasterView::refresh(&path, &master);
    let child_ref = view.projects.iter().find(|(_, entry)| entry.path == child)
        .map(|(id, _)| id)
        .context("The master does not contain this saved child at its current location. Relink the child in the master and save it.")?;
    let schedule = view.schedule.context("The master schedule could not be calculated. Review its missing sources and resolve any dependency cycles before refreshing.")?;
    let mut warnings: Vec<_> = view.problems.iter().map(ToString::to_string).collect();
    let mut entries = Vec::new();
    for dependency in view.links {
        let link = dependency.link;
        if &link.successor.project != child_ref {
            continue;
        }
        let source = schedule.projects.get(&link.predecessor.project);
        let row = source.and_then(|project| {
            let index = project.plan().index(link.predecessor.task)?;
            let task = project.plan().tasks.get(index)?;
            let timing = project.rows().get(index).filter(|timing| timing.active)?;
            Some((
                project.plan().name.clone(),
                task.name.clone(),
                ExternalWindow::of(timing)?,
            ))
        });
        if let Some((source_name, task_name, window)) = row {
            entries.push(StandaloneLink {
                link,
                source_name,
                task_name,
                window,
            });
        } else {
            warnings.push(format!(
                "Could not verify {}. Its last accepted date is retained.",
                link.predecessor
            ));
        }
    }
    Ok(Refresh {
        links: StandaloneLinks {
            master: relative_path(&child, &path),
            entries,
        },
        warnings,
    })
}
