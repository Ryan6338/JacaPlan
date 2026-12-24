use super::{lock_save, read_file, write_file};
use anyhow::{Context, Result, ensure};
use jacaplan_core::{
    CustomFieldId, Plan, ResourceId, ResourceKind, TaskId,
    report::{
        self, Report, ReportAppearance, ReportChartCategoryKey, ReportChartPointKey, ReportContent,
        ReportField, ReportPointKey, ReportSeriesKey, ReportTableCellTarget, ReportTableRowKey,
        ReportTimeScope,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

const LAYOUT_VERSION: u32 = 1;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportLayout {
    pub report: Report,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    fields: BTreeMap<CustomFieldId, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tasks: BTreeMap<TaskId, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    resources: BTreeMap<ResourceId, ResourceReference>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct ResourceReference {
    name: String,
    kind: ResourceKind,
}

#[derive(Deserialize, Serialize)]
struct LayoutFile {
    version: u32,
    layouts: Vec<ReportLayout>,
}

impl ReportLayout {
    pub fn from_plan(report: &Report, plan: &Plan) -> Self {
        let mut fields = BTreeSet::new();
        let mut tasks = BTreeMap::new();
        let mut resources = BTreeMap::new();
        for block in report.pages.iter().flat_map(|page| &page.blocks) {
            let keys = block
                .appearance
                .combo_series
                .iter()
                .map(|series| series.series)
                .chain(
                    block
                        .appearance
                        .series_styles
                        .iter()
                        .map(|style| style.series),
                )
                .chain(
                    block
                        .appearance
                        .data_label_overrides
                        .iter()
                        .map(|entry| &entry.key)
                        .chain(block.appearance.point_styles.iter().map(|entry| &entry.key))
                        .flat_map(|key| {
                            std::iter::once(key.series).chain(point_reference(&key.point))
                        }),
                )
                .chain(block.appearance.chart_filter.hidden_series.iter().copied())
                .chain(
                    block
                        .appearance
                        .chart_filter
                        .hidden_categories
                        .iter()
                        .filter_map(|key| match key {
                            ReportChartCategoryKey::Point(point) => point_reference(point),
                            ReportChartCategoryKey::Summary { .. } => None,
                        }),
                )
                .chain(block.appearance.table.cell_styles.iter().flat_map(|entry| {
                    use ReportTableCellTarget::*;
                    let (row, column) = match &entry.target {
                        Cell { row, field } => (Some(row), Some(*field)),
                        Row(row) => (Some(row), None),
                        Column(field) => (None, Some(*field)),
                    };
                    let row = match row {
                        Some(ReportTableRowKey::Task(id)) => Some(ReportSeriesKey::Task(*id)),
                        Some(ReportTableRowKey::Resource(id)) => {
                            Some(ReportSeriesKey::Resource(*id))
                        }
                        Some(ReportTableRowKey::Group { field, .. }) => {
                            Some(ReportSeriesKey::Field(*field))
                        }
                        _ => None,
                    };
                    row.into_iter().chain(column.map(ReportSeriesKey::Field))
                }));
            for key in keys {
                match key {
                    ReportSeriesKey::Field(ReportField::Custom(id)) => {
                        fields.insert(id);
                    }
                    ReportSeriesKey::Task(id) => {
                        if let Some(index) = plan.index(id) {
                            tasks.insert(id, plan.tasks[index].name.clone());
                        }
                    }
                    ReportSeriesKey::Resource(id) => {
                        if let Some(reference) = resource_reference(plan, id) {
                            resources.insert(id, reference);
                        }
                    }
                    _ => {}
                }
            }
            let (columns, query, category) = match &block.content {
                ReportContent::Table { fields, query, .. } => (fields, query, None),
                ReportContent::DataChart {
                    fields,
                    category,
                    query,
                    ..
                } => (fields, query, Some(*category)),
                ReportContent::TimeChart { chart } => {
                    let task_ids = match &chart.scope {
                        ReportTimeScope::Task(id) => std::slice::from_ref(id),
                        ReportTimeScope::CompareTasks(ids) => ids.as_slice(),
                        _ => &[],
                    };
                    for &id in task_ids {
                        if let Some(index) = plan.index(id) {
                            tasks.insert(id, plan.tasks[index].name.clone());
                        }
                    }
                    let resource_ids = match &chart.scope {
                        ReportTimeScope::Resource(id) => std::slice::from_ref(id),
                        ReportTimeScope::CompareResources(ids) => ids.as_slice(),
                        _ => &[],
                    };
                    for &id in resource_ids {
                        if let Some(reference) = resource_reference(plan, id) {
                            resources.insert(id, reference);
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            let used = columns
                .iter()
                .copied()
                .chain(query.sort.map(|order| order.field))
                .chain(query.group)
                .chain(query.filter.rules.iter().map(|rule| rule.field))
                .chain(category);
            fields.extend(used.filter_map(|field| match field {
                ReportField::Custom(id) => Some(id),
                _ => None,
            }));
        }
        Self {
            report: report.clone(),
            tasks,
            resources,
            fields: fields
                .into_iter()
                .filter_map(|id| {
                    plan.custom_fields
                        .get(&id)
                        .map(|field| (id, field.definition.name.clone()))
                })
                .collect(),
        }
    }

    /// Match custom fields, tasks, and resources by name and applicable type in the destination.
    /// Unmatched references are omitted and counted for the caller.
    pub fn instantiate(&self, plan: &Plan) -> (Report, usize) {
        let mapping: BTreeMap<_, _> = self
            .fields
            .iter()
            .filter_map(|(&id, name)| {
                let source = id.spec()?;
                let mut matches = plan
                    .custom_fields_for(source.scope)
                    .filter(|(candidate, field)| {
                        candidate
                            .spec()
                            .is_some_and(|spec| spec.kind == source.kind)
                            && field.definition.name.to_lowercase() == name.to_lowercase()
                    })
                    .map(|(candidate, _)| candidate);
                let matched = matches.next()?;
                matches.next().is_none().then_some((id, matched))
            })
            .collect();
        let mut unresolved = BTreeSet::new();
        let mut unresolved_tasks = BTreeSet::new();
        let mut unresolved_resources = BTreeSet::new();
        let mut resolve = |field| {
            if let ReportField::Custom(id) = field {
                if let Some(&mapped) = mapping.get(&id) {
                    Some(ReportField::Custom(mapped))
                } else {
                    unresolved.insert(id);
                    None
                }
            } else {
                Some(field)
            }
        };
        let mut task = |id| {
            let selected = self.tasks.get(&id).and_then(|name| {
                unique(
                    plan.tasks
                        .iter()
                        .filter(|task| task.name == *name)
                        .map(|task| task.id),
                )
            });
            if selected.is_none() {
                unresolved_tasks.insert(id);
            }
            selected
        };
        let mut resource = |id| {
            let selected = self.resources.get(&id).and_then(|reference| {
                unique(
                    plan.resources
                        .pool
                        .values()
                        .filter(|resource| {
                            resource.kind == reference.kind && resource.name == reference.name
                        })
                        .map(|resource| resource.id),
                )
            });
            if selected.is_none() {
                unresolved_resources.insert(id);
            }
            selected
        };
        let mut report = self.report.clone();
        for block in report.pages.iter_mut().flat_map(|page| &mut page.blocks) {
            let filter = &mut block.appearance.chart_filter;
            filter.hidden_series = std::mem::take(&mut filter.hidden_series)
                .into_iter()
                .filter_map(|key| match key {
                    ReportSeriesKey::Field(field) => resolve(field).map(ReportSeriesKey::Field),
                    ReportSeriesKey::Task(id) => task(id).map(ReportSeriesKey::Task),
                    ReportSeriesKey::Resource(id) => resource(id).map(ReportSeriesKey::Resource),
                    key => Some(key),
                })
                .collect();
            filter.hidden_categories = std::mem::take(&mut filter.hidden_categories)
                .into_iter()
                .filter_map(|key| match key {
                    ReportChartCategoryKey::Point(point) => {
                        rebind_point(point, &mut resolve, &mut task, &mut resource)
                            .map(ReportChartCategoryKey::Point)
                    }
                    key => Some(key),
                })
                .collect();
            match &mut block.content {
                ReportContent::Table { fields, query, .. } => {
                    *fields = resolved_fields(fields, &mut resolve, ReportField::Name);
                    let table = &mut block.appearance.table;
                    for width in std::mem::take(&mut table.column_widths) {
                        if let Some(field) = resolve(width.field)
                            && fields.contains(&field)
                        {
                            table.set_column_width(field, width.percent);
                        }
                    }
                    for entry in std::mem::take(&mut table.cell_styles) {
                        if let Some(target) = rebind_table_target(
                            entry.target,
                            &mut resolve,
                            &mut task,
                            &mut resource,
                        ) {
                            table.set_cell_style(target, entry.style);
                        }
                    }
                    query.sort = query.sort.and_then(|mut sort| {
                        sort.field = resolve(sort.field)?;
                        Some(sort)
                    });
                    query.group = query.group.and_then(&mut resolve);
                    query.filter.rules.retain_mut(|rule| {
                        resolve(rule.field).is_some_and(|field| {
                            rule.field = field;
                            true
                        })
                    });
                }
                ReportContent::DataChart {
                    category,
                    fields,
                    query,
                    ..
                } => {
                    *category = resolve(*category).unwrap_or(ReportField::Name);
                    *fields = resolved_fields(fields, &mut resolve, ReportField::Work);
                    rebind_series(&mut block.appearance, |key| match key {
                        ReportSeriesKey::Field(field) => resolve(field).map(ReportSeriesKey::Field),
                        _ => None,
                    });
                    rebind_point_styles(&mut block.appearance, |mut key| {
                        let ReportSeriesKey::Field(field) = key.series else {
                            return None;
                        };
                        key.series = ReportSeriesKey::Field(resolve(field)?);
                        key.point =
                            rebind_point(key.point, &mut resolve, &mut task, &mut resource)?;
                        Some(key)
                    });
                    query.sort = query.sort.and_then(|mut sort| {
                        sort.field = resolve(sort.field)?;
                        Some(sort)
                    });
                    query.group = query.group.and_then(&mut resolve);
                    query.filter.rules.retain_mut(|rule| {
                        resolve(rule.field).is_some_and(|field| {
                            rule.field = field;
                            true
                        })
                    });
                }
                ReportContent::TimeChart { chart } => {
                    chart.scope = match &chart.scope {
                        ReportTimeScope::Task(id) => task(*id).map_or_else(
                            || ReportTimeScope::CompareTasks(Vec::new()),
                            ReportTimeScope::Task,
                        ),
                        ReportTimeScope::CompareTasks(ids) => ReportTimeScope::CompareTasks(
                            ids.iter().copied().filter_map(&mut task).collect(),
                        ),
                        ReportTimeScope::Resource(id) => resource(*id).map_or_else(
                            || ReportTimeScope::CompareResources(Vec::new()),
                            ReportTimeScope::Resource,
                        ),
                        ReportTimeScope::CompareResources(ids) => {
                            ReportTimeScope::CompareResources(
                                ids.iter().copied().filter_map(&mut resource).collect(),
                            )
                        }
                        _ => chart.scope.clone(),
                    };
                    let mut time_series = |key| match key {
                        ReportSeriesKey::Task(id) => task(id).map(ReportSeriesKey::Task),
                        ReportSeriesKey::Resource(id) => {
                            resource(id).map(ReportSeriesKey::Resource)
                        }
                        ReportSeriesKey::Measure(_) => Some(key),
                        _ => None,
                    };
                    rebind_series(&mut block.appearance, &mut time_series);
                    rebind_point_styles(&mut block.appearance, |mut key| {
                        key.series = time_series(key.series)?;
                        Some(key)
                    });
                }
                ReportContent::Chart { .. } => {
                    rebind_point_styles(&mut block.appearance, |mut key| {
                        key.point =
                            rebind_point(key.point, &mut resolve, &mut task, &mut resource)?;
                        Some(key)
                    })
                }
                _ => {}
            }
        }
        report.name = unique_name(plan.reports.iter().map(|report| &report.name), &report.name);
        (
            report,
            unresolved.len() + unresolved_tasks.len() + unresolved_resources.len(),
        )
    }
}

fn point_reference(point: &ReportPointKey) -> Option<ReportSeriesKey> {
    match point {
        ReportPointKey::Task(id) => Some(ReportSeriesKey::Task(*id)),
        ReportPointKey::Resource(id) => Some(ReportSeriesKey::Resource(*id)),
        ReportPointKey::Group { field, .. } => Some(ReportSeriesKey::Field(*field)),
        _ => None,
    }
}

fn rebind_point(
    point: ReportPointKey,
    field: &mut impl FnMut(ReportField) -> Option<ReportField>,
    task: &mut impl FnMut(TaskId) -> Option<TaskId>,
    resource: &mut impl FnMut(ResourceId) -> Option<ResourceId>,
) -> Option<ReportPointKey> {
    match point {
        ReportPointKey::Task(id) => task(id).map(ReportPointKey::Task),
        ReportPointKey::Resource(id) => resource(id).map(ReportPointKey::Resource),
        ReportPointKey::Group {
            field: group,
            label,
        } => field(group).map(|field| ReportPointKey::Group { field, label }),
        point => Some(point),
    }
}

fn rebind_table_target(
    target: ReportTableCellTarget,
    mut field: impl FnMut(ReportField) -> Option<ReportField>,
    mut task: impl FnMut(TaskId) -> Option<TaskId>,
    mut resource: impl FnMut(ResourceId) -> Option<ResourceId>,
) -> Option<ReportTableCellTarget> {
    use ReportTableRowKey as Row;
    let mut resolve_row = |row| match row {
        Row::Heading => Some(Row::Heading),
        Row::Task(id) => task(id).map(Row::Task),
        Row::Resource(id) => resource(id).map(Row::Resource),
        Row::Group {
            field: group,
            label,
        } => field(group).map(|field| Row::Group { field, label }),
    };
    match target {
        ReportTableCellTarget::Column(column) => field(column).map(ReportTableCellTarget::Column),
        ReportTableCellTarget::Row(row) => resolve_row(row).map(ReportTableCellTarget::Row),
        ReportTableCellTarget::Cell { row, field: column } => {
            let row = resolve_row(row)?;
            Some(ReportTableCellTarget::Cell {
                row,
                field: field(column)?,
            })
        }
    }
}

fn rebind_point_styles(
    appearance: &mut ReportAppearance,
    mut resolve: impl FnMut(ReportChartPointKey) -> Option<ReportChartPointKey>,
) {
    for entry in std::mem::take(&mut appearance.data_label_overrides) {
        if let Some(key) = resolve(entry.key.clone())
            && appearance.data_label_override(&key).is_none()
        {
            appearance.edit_data_label(key.clone(), |label| {
                *label = jacaplan_core::report::ReportDataLabelOverride { key, ..entry }
            });
        }
    }
    for entry in std::mem::take(&mut appearance.point_styles) {
        if let Some(key) = resolve(entry.key)
            && appearance.point_format(&key) == Default::default()
        {
            appearance.set_point_format(key, entry.format);
        }
    }
}

fn resource_reference(plan: &Plan, id: ResourceId) -> Option<ResourceReference> {
    plan.resources
        .pool
        .get(&id)
        .map(|resource| ResourceReference {
            name: resource.name.clone(),
            kind: resource.kind,
        })
}

fn rebind_series(
    appearance: &mut ReportAppearance,
    mut resolve: impl FnMut(ReportSeriesKey) -> Option<ReportSeriesKey>,
) {
    for mut setting in std::mem::take(&mut appearance.combo_series) {
        if let Some(key) = resolve(setting.series)
            && !appearance
                .combo_series
                .iter()
                .any(|entry| entry.series == key)
        {
            setting.series = key;
            appearance.combo_series.push(setting);
        }
    }
    for mut style in std::mem::take(&mut appearance.series_styles) {
        if let Some(key) = resolve(style.series)
            && !appearance
                .series_styles
                .iter()
                .any(|entry| entry.series == key)
        {
            style.series = key;
            appearance.series_styles.push(style);
        }
    }
}

fn unique<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn resolved_fields(
    fields: &[ReportField],
    mut resolve: impl FnMut(ReportField) -> Option<ReportField>,
    fallback: ReportField,
) -> Vec<ReportField> {
    let mut resolved = Vec::new();
    for field in fields.iter().copied().filter_map(&mut resolve) {
        if !resolved.contains(&field) {
            resolved.push(field);
        }
    }
    if resolved.is_empty() {
        resolved.push(fallback);
    }
    resolved
}

fn unique_name<'a>(names: impl IntoIterator<Item = &'a String>, name: &str) -> String {
    let names: BTreeSet<_> = names.into_iter().map(|name| name.to_lowercase()).collect();
    if !names.contains(&name.to_lowercase()) {
        return name.into();
    }
    (2..)
        .map(|number| format!("{name} {number}"))
        .find(|candidate| !names.contains(&candidate.to_lowercase()))
        .unwrap()
}

pub fn open_layout(path: &Path) -> Result<ReportLayout> {
    let mut layouts = parse_layouts(&read_file(path)?)?;
    ensure!(
        layouts.len() == 1,
        "A report layout file must contain one report"
    );
    Ok(layouts.remove(0))
}

pub fn save_layout(path: &Path, layout: &ReportLayout) -> Result<()> {
    write_layouts(path, std::slice::from_ref(layout))
}

pub fn open_library(path: &Path) -> Result<Vec<ReportLayout>> {
    match read_file(path) {
        Ok(bytes) => parse_layouts(&bytes),
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            Ok(Vec::new())
        }
        Err(error) => Err(error),
    }
}

pub fn copy_to_library(path: &Path, mut layout: ReportLayout) -> Result<Vec<ReportLayout>> {
    update_library(path, |layouts| {
        layout.report.name = unique_name(
            layouts.iter().map(|layout| &layout.report.name),
            &layout.report.name,
        );
        layouts.push(layout);
        Ok(())
    })
}

pub fn remove_from_library(path: &Path, selected: &ReportLayout) -> Result<Vec<ReportLayout>> {
    update_library(path, |layouts| {
        let index = layouts
            .iter()
            .position(|layout| layout == selected)
            .context("This layout has changed or been removed. Reopen the report library.")?;
        layouts.remove(index);
        Ok(())
    })
}

fn update_library(
    path: &Path,
    edit: impl FnOnce(&mut Vec<ReportLayout>) -> Result<()>,
) -> Result<Vec<ReportLayout>> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let resolved = crate::atomic::save_destination(path)?;
    let path = resolved.as_path();
    let _lock = lock_save(path)?;
    let mut layouts = open_library(path)?;
    edit(&mut layouts)?;
    write_layouts(path, &layouts)?;
    Ok(layouts)
}

fn parse_layouts(bytes: &[u8]) -> Result<Vec<ReportLayout>> {
    let file: LayoutFile =
        serde_json::from_slice(bytes).context("Invalid JacaPlan report layout data")?;
    ensure!(
        file.version == LAYOUT_VERSION,
        "Unsupported report layout version {}",
        file.version
    );
    validate_layouts(&file.layouts)?;
    Ok(file.layouts)
}

fn write_layouts(path: &Path, layouts: &[ReportLayout]) -> Result<()> {
    validate_layouts(layouts)?;
    #[derive(Serialize)]
    struct LayoutOutput<'a> {
        version: u32,
        layouts: &'a [ReportLayout],
    }
    let bytes = serde_json::to_vec_pretty(&LayoutOutput {
        version: LAYOUT_VERSION,
        layouts,
    })?;
    write_file(path, &bytes)
}

fn validate_layouts(layouts: &[ReportLayout]) -> Result<()> {
    report::validate(layouts.iter().map(|layout| &layout.report))?;
    Ok(())
}
