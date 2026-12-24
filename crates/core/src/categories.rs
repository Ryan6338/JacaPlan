use crate::{Plan, PlanError, TaskId};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt,
    str::FromStr,
};

pub const MAX_CATEGORIES: usize = 200;
pub const MIN_FONT_SIZE: u8 = 8;
pub const MAX_FONT_SIZE: u8 = 24;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct CategoryId(pub u32);

impl fmt::Display for CategoryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// An sRGB colour, saved as `#rrggbb`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Rgb(pub [u8; 3]);

impl Rgb {
    /// Black or white, whichever gives the higher WCAG contrast on this color.
    pub fn contrast_ink(self) -> Self {
        let linear = self.0.map(|channel| {
            let srgb = f32::from(channel) / 255.0;
            if srgb <= 0.04045 {
                srgb / 12.92
            } else {
                ((srgb + 0.055) / 1.055).powf(2.4)
            }
        });
        let luminance = linear[0] * 0.2126 + linear[1] * 0.7152 + linear[2] * 0.0722;
        if luminance >= 0.179 {
            Self([0; 3])
        } else {
            Self([255; 3])
        }
    }

    pub fn blend(self, other: Self, weight: f32) -> Self {
        let weight = weight.clamp(0.0, 1.0);
        let [r, g, b] = self.0;
        let [x, y, z] = other.0;
        let channel = |start: u8, end: u8| {
            (f32::from(start) * (1.0 - weight) + f32::from(end) * weight).round() as u8
        };
        Self([channel(r, x), channel(g, y), channel(b, z)])
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [red, green, blue] = self.0;
        write!(f, "#{red:02x}{green:02x}{blue:02x}")
    }
}

impl FromStr for Rgb {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let hex = text.trim().trim_start_matches('#');
        let channel = |index: usize| {
            hex.get(index..index + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
        };
        match (hex.len(), channel(0), channel(2), channel(4)) {
            (6, Some(red), Some(green), Some(blue)) => Ok(Self([red, green, blue])),
            _ => Err(format!("{text} is not a #rrggbb colour")),
        }
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// Text formatting that a category applies to the rows of its tasks.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FontStyle {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub underline: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub strikethrough: bool,
    /// Point size. `None` keeps the table's size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u8>,
    /// Text colour. `None` keeps the theme's colour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgb>,
}

impl FontStyle {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Combine with a lower-priority style. Emphasis adds up; size and colour
    /// come from the first style that sets them.
    pub fn then(self, lower: Self) -> Self {
        Self {
            bold: self.bold || lower.bold,
            italic: self.italic || lower.italic,
            underline: self.underline || lower.underline,
            strikethrough: self.strikethrough || lower.strikethrough,
            size: self.size.or(lower.size),
            color: self.color.or(lower.color),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Category {
    pub id: CategoryId,
    pub name: String,
    #[serde(default, skip_serializing_if = "FontStyle::is_default")]
    pub font: FontStyle,
    /// Bar style for tasks in this category.
    #[serde(default, skip_serializing_if = "crate::BarStyle::is_default")]
    pub bar: crate::BarStyle,
}

impl Category {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: CategoryId(0),
            name: name.into(),
            font: FontStyle::default(),
            bar: crate::BarStyle::default(),
        }
    }
}

/// A project's own list of labels, such as "Nice to have" or "Future
/// feature". A task can have none, one or several.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Categories {
    /// In priority order: earlier categories win when styles conflict.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub list: Vec<Category>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tasks: BTreeMap<TaskId, BTreeSet<CategoryId>>,
    #[serde(skip_serializing_if = "is_zero")]
    pub next_id: u32,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

impl Categories {
    pub fn is_default(&self) -> bool {
        self.list.is_empty() && self.tasks.is_empty()
    }

    pub fn get(&self, id: CategoryId) -> Option<&Category> {
        self.list.iter().find(|category| category.id == id)
    }

    pub fn by_name(&self, name: &str) -> Option<&Category> {
        let name = name.trim();
        self.list
            .iter()
            .find(|category| category.name.eq_ignore_ascii_case(name))
    }

    /// The task's categories in list (priority) order.
    pub fn of(&self, task: TaskId) -> impl Iterator<Item = &Category> {
        let assigned = self.tasks.get(&task);
        self.list.iter().filter(move |category| {
            assigned.is_some_and(|assigned| assigned.contains(&category.id))
        })
    }

    pub fn has(&self, task: TaskId, category: CategoryId) -> bool {
        self.tasks
            .get(&task)
            .is_some_and(|assigned| assigned.contains(&category))
    }

    /// Category names for a task, separated by commas.
    pub fn names(&self, task: TaskId) -> String {
        self.of(task)
            .map(|category| category.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The text style for a task's row.
    pub fn font(&self, task: TaskId) -> FontStyle {
        self.of(task).fold(FontStyle::default(), |style, category| {
            style.then(category.font)
        })
    }

    /// Tasks in the category, in no particular order.
    pub fn members(&self, category: CategoryId) -> impl Iterator<Item = TaskId> + '_ {
        self.tasks
            .iter()
            .filter(move |(_, assigned)| assigned.contains(&category))
            .map(|(&task, _)| task)
    }

    /// Read comma-separated category names, ignoring case.
    pub fn parse_names(&self, text: &str) -> Result<BTreeSet<CategoryId>, String> {
        text.split([',', ';'])
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(|name| {
                self.by_name(name)
                    .map(|category| category.id)
                    .ok_or_else(|| {
                        format!("There is no category named {name}. Add it in Categories first.")
                    })
            })
            .collect()
    }

    pub(crate) fn remove_tasks(&mut self, removed: &BTreeSet<TaskId>) {
        self.tasks.retain(|task, _| !removed.contains(task));
    }

    /// Replace the list, giving new categories (ID 0) fresh IDs and dropping
    /// assignments to deleted categories.
    pub(crate) fn save_list(&mut self, mut list: Vec<Category>) -> Result<(), PlanError> {
        let existing: HashSet<_> = self.list.iter().map(|category| category.id).collect();
        let mut next = self
            .next_id
            .max(
                self.list
                    .iter()
                    .map(|category| category.id.0)
                    .max()
                    .unwrap_or(0)
                    + 1,
            )
            .max(1);
        for category in &mut list {
            category.name = category.name.trim().to_owned();
            if category.id.0 == 0 {
                category.id = CategoryId(next);
                next = next
                    .checked_add(1)
                    .ok_or_else(|| PlanError::Invalid("Category IDs exhausted.".into()))?;
            } else if !existing.contains(&category.id) {
                return Err(PlanError::Invalid(format!(
                    "Category #{} no longer exists.",
                    category.id
                )));
            }
        }
        let kept: HashSet<_> = list.iter().map(|category| category.id).collect();
        for assigned in self.tasks.values_mut() {
            assigned.retain(|id| kept.contains(id));
        }
        self.tasks.retain(|_, assigned| !assigned.is_empty());
        self.list = list;
        self.next_id = next;
        Ok(())
    }

    /// Set exactly which categories each task has.
    pub(crate) fn assign(
        &mut self,
        tasks: &[TaskId],
        categories: &BTreeSet<CategoryId>,
    ) -> Result<(), PlanError> {
        self.check_ids(categories.iter())?;
        for &task in tasks {
            if categories.is_empty() {
                self.tasks.remove(&task);
            } else {
                self.tasks.insert(task, categories.clone());
            }
        }
        Ok(())
    }

    /// Add or remove one category on each task, keeping the others.
    pub(crate) fn toggle(
        &mut self,
        tasks: &[TaskId],
        category: CategoryId,
        on: bool,
    ) -> Result<(), PlanError> {
        self.check_ids([&category].into_iter())?;
        for &task in tasks {
            let assigned = self.tasks.entry(task).or_default();
            if on {
                assigned.insert(category);
            } else {
                assigned.remove(&category);
            }
            if assigned.is_empty() {
                self.tasks.remove(&task);
            }
        }
        Ok(())
    }

    fn check_ids<'a>(
        &self,
        mut ids: impl Iterator<Item = &'a CategoryId>,
    ) -> Result<(), PlanError> {
        match ids.find(|id| self.get(**id).is_none()) {
            Some(id) => Err(PlanError::Invalid(format!(
                "Category #{id} no longer exists."
            ))),
            None => Ok(()),
        }
    }
}

pub(crate) fn validate(plan: &Plan, indices: &HashMap<TaskId, usize>) -> Result<(), PlanError> {
    let categories = &plan.categories;
    if categories.list.len() > MAX_CATEGORIES {
        return Err(PlanError::Invalid(format!(
            "A plan can have at most {MAX_CATEGORIES} categories."
        )));
    }
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    for category in &categories.list {
        let name = category.name.trim();
        if name.is_empty() {
            return Err(PlanError::Invalid("Enter a name for each category.".into()));
        }
        if name.contains([',', ';']) {
            return Err(PlanError::Invalid(format!(
                "Category names cannot contain commas or semicolons ({name})."
            )));
        }
        if !names.insert(name.to_lowercase()) {
            return Err(PlanError::Invalid(format!(
                "There is more than one category named {name}."
            )));
        }
        if category.id.0 == 0 || !ids.insert(category.id) {
            return Err(PlanError::Invalid(format!(
                "Category {name} has an invalid ID."
            )));
        }
        if category
            .font
            .size
            .is_some_and(|size| !(MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&size))
        {
            return Err(PlanError::Invalid(format!(
                "Use a font size from {MIN_FONT_SIZE} to {MAX_FONT_SIZE} points for {name}."
            )));
        }
    }
    for (task, assigned) in &categories.tasks {
        if !indices.contains_key(task) {
            return Err(PlanError::Invalid(format!(
                "Categories reference missing task #{task}."
            )));
        }
        if let Some(id) = assigned.iter().find(|id| !ids.contains(id)) {
            return Err(PlanError::Invalid(format!(
                "Task #{task} references missing category #{id}."
            )));
        }
    }
    Ok(())
}
