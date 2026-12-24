use crate::{Plan, PlanError, TaskId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WbsSequence {
    #[default]
    Numbers,
    Uppercase,
    Lowercase,
    Characters,
}

impl WbsSequence {
    pub const ALL: [Self; 4] = [
        Self::Numbers,
        Self::Uppercase,
        Self::Lowercase,
        Self::Characters,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Numbers => "Numbers",
            Self::Uppercase => "Uppercase letters",
            Self::Lowercase => "Lowercase letters",
            Self::Characters => "Letters and numbers",
        }
    }

    fn accepts(self, token: &str) -> bool {
        token.bytes().all(|c| match self {
            Self::Numbers => c.is_ascii_digit(),
            Self::Uppercase => c.is_ascii_uppercase(),
            Self::Lowercase => c.is_ascii_lowercase(),
            Self::Characters => c.is_ascii_alphanumeric(),
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct WbsLevel {
    pub sequence: WbsSequence,
    /// Zero allows a segment of any length.
    pub length: u8,
    pub separator: String,
}

impl Default for WbsLevel {
    fn default() -> Self {
        Self {
            sequence: WbsSequence::Numbers,
            length: 0,
            separator: ".".into(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct WbsScheme {
    pub prefix: String,
    pub levels: Vec<WbsLevel>,
}

impl WbsScheme {
    pub fn is_default(&self) -> bool {
        self.prefix.is_empty() && self.levels.is_empty()
    }

    pub fn validate(&self) -> Result<(), PlanError> {
        if self.prefix.chars().count() > 50 || self.prefix.chars().any(char::is_control) {
            return Err(invalid(
                "Enter a WBS prefix of at most 50 visible characters",
            ));
        }
        if self.levels.len() > crate::MAX_DEPTH + 1
            || self.levels.iter().any(|level| {
                level.length > 24
                    || level.separator.chars().count() != 1
                    || !level.separator.chars().all(|c| c.is_ascii_punctuation())
            })
        {
            return Err(invalid(
                "Each WBS level needs a punctuation separator and a length from 0 through 24",
            ));
        }
        Ok(())
    }

    pub fn validate_code(&self, full: &str) -> Result<(), PlanError> {
        validate_text(full)?;
        if self.is_default() {
            return Ok(());
        }
        let mut remaining = full
            .strip_prefix(&self.prefix)
            .ok_or_else(|| invalid("The WBS code must begin with the project prefix"))?;
        let fallback = WbsLevel::default();
        for index in 0..=crate::MAX_DEPTH {
            let level = self.levels.get(index).unwrap_or(&fallback);
            let (token, tail) = remaining
                .split_once(&level.separator)
                .map_or((remaining, None), |(token, tail)| (token, Some(tail)));
            if token.is_empty()
                || !level.sequence.accepts(token)
                || level.length != 0 && token.len() > usize::from(level.length)
            {
                return Err(invalid(format!(
                    "WBS segment {} does not match the numbering rules",
                    index + 1
                )));
            }
            match tail {
                Some(tail) => remaining = tail,
                None => return Ok(()),
            }
        }
        Err(invalid("The WBS code has too many levels"))
    }

    pub fn numbering(
        &self,
        plan: &Plan,
        root: Option<TaskId>,
    ) -> Result<BTreeMap<TaskId, String>, PlanError> {
        self.validate()?;
        let (first, end) = if let Some(root) = root {
            let first = plan.index(root).ok_or(PlanError::MissingTask(root))?;
            let depth = plan.tasks[first].depth;
            let end = first
                + 1
                + plan.tasks[first + 1..]
                    .iter()
                    .take_while(|task| task.depth > depth)
                    .count();
            (first, end)
        } else {
            (0, plan.tasks.len())
        };
        let mut result = BTreeMap::new();
        let fallback = WbsLevel::default();
        for (index, outline) in plan
            .outline_numbers()
            .into_iter()
            .enumerate()
            .skip(first)
            .take(end - first)
        {
            let mut code = self.prefix.clone();
            let mut levels = outline.split('.').enumerate().peekable();
            while let Some((depth, position)) = levels.next() {
                let level = self.levels.get(depth).unwrap_or(&fallback);
                let number = position
                    .parse::<usize>()
                    .map_err(|_| invalid("The outline number is invalid"))?;
                code.push_str(&format_segment(number, level)?);
                if levels.peek().is_some() {
                    code.push_str(&level.separator);
                }
            }
            validate_text(&code)?;
            result.insert(plan.tasks[index].id, code);
        }
        let mut seen = BTreeSet::new();
        for task in &plan.tasks {
            if let Some(code) = result
                .get(&task.id)
                .map(String::as_str)
                .or_else(|| plan.wbs_code(task.id))
                && !seen.insert(code.to_ascii_lowercase())
            {
                return Err(invalid(format!(
                    "Renumbering would duplicate WBS code {code}"
                )));
            }
        }
        Ok(result)
    }
}

fn format_segment(number: usize, level: &WbsLevel) -> Result<String, PlanError> {
    let width = usize::from(level.length);
    let value = match level.sequence {
        WbsSequence::Numbers | WbsSequence::Characters => format!("{number:0width$}"),
        WbsSequence::Uppercase | WbsSequence::Lowercase => {
            let start = if level.sequence == WbsSequence::Uppercase {
                b'A'
            } else {
                b'a'
            };
            let mut rest = number;
            let mut letters = Vec::new();
            if width == 0 {
                while rest > 0 {
                    rest -= 1;
                    letters.push((start + (rest % 26) as u8) as char);
                    rest /= 26;
                }
            } else {
                rest = rest.saturating_sub(1);
                for _ in 0..width {
                    letters.push((start + (rest % 26) as u8) as char);
                    rest /= 26;
                }
                if rest != 0 {
                    return Err(invalid(
                        "A WBS letter sequence exceeds the configured width",
                    ));
                }
            }
            letters.into_iter().rev().collect()
        }
    };
    if width > 0 && value.len() != width {
        return Err(invalid("A WBS number exceeds the configured width"));
    }
    Ok(value)
}

pub(crate) fn validate_text(code: &str) -> Result<(), PlanError> {
    if code.is_empty()
        || code.trim() != code
        || code.chars().count() > 255
        || code.chars().any(char::is_control)
    {
        return Err(invalid("Enter a WBS code of 1 to 255 visible characters"));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> PlanError {
    PlanError::Invalid(message.into())
}

impl Plan {
    pub fn wbs_code(&self, id: TaskId) -> Option<&str> {
        self.task_rules
            .get(&id)
            .and_then(|rule| rule.wbs_code.as_deref())
    }
}
