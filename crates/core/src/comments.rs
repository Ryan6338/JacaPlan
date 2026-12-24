use crate::{Plan, PlanError, TaskId};
use base64::Engine as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{collections::HashMap, sync::Arc};

/// Largest picture a comment can hold, after reading the file.
pub const MAX_COMMENT_IMAGE_BYTES: usize = 4 * 1024 * 1024;
/// Most pictures one comment can hold.
pub const MAX_COMMENT_IMAGES: usize = 8;
/// Longest comment text, in characters.
pub const MAX_COMMENT_CHARS: usize = 20_000;

/// A free-form note pinned to a task: text and pictures.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskComment {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<CommentImage>,
}

impl TaskComment {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.images.is_empty()
    }

    /// The first lines of text, for tooltips and previews.
    pub fn summary(&self, max_chars: usize) -> String {
        let text = self.text.trim();
        let mut summary: String = text.chars().take(max_chars).collect();
        if text.chars().count() > max_chars {
            summary.push('…');
        }
        if !self.images.is_empty() {
            if !summary.is_empty() {
                summary.push('\n');
            }
            summary.push_str(&match self.images.len() {
                1 => "1 picture".to_owned(),
                count => format!("{count} pictures"),
            });
        }
        summary
    }

    pub(crate) fn validate(&self, task: TaskId) -> Result<(), PlanError> {
        if self.text.chars().count() > MAX_COMMENT_CHARS {
            return Err(PlanError::Invalid(format!(
                "The comment on task #{task} is longer than {MAX_COMMENT_CHARS} characters."
            )));
        }
        if self.images.len() > MAX_COMMENT_IMAGES {
            return Err(PlanError::Invalid(format!(
                "A comment can hold at most {MAX_COMMENT_IMAGES} pictures."
            )));
        }
        for image in &self.images {
            image.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    Png,
    Jpeg,
}

impl ImageFormat {
    /// Recognise a PNG or JPEG file from its first bytes.
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else {
            None
        }
    }

    pub fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }
}

/// A PNG or JPEG picture stored inside the plan file.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CommentImage {
    pub name: String,
    pub format: ImageFormat,
    /// Shared so undo history and other plan copies do not duplicate picture bytes.
    #[serde(serialize_with = "to_base64", deserialize_with = "from_base64")]
    pub data: Arc<[u8]>,
}

impl CommentImage {
    /// Check the bytes and build a picture, keeping only the file name.
    pub fn new(name: impl Into<String>, data: Vec<u8>) -> Result<Self, PlanError> {
        let name = name.into();
        let format = ImageFormat::sniff(&data)
            .ok_or_else(|| PlanError::Invalid(format!("{name} is not a PNG or JPEG picture.")))?;
        let image = Self {
            name,
            format,
            data: data.into(),
        };
        image.validate()?;
        Ok(image)
    }

    fn validate(&self) -> Result<(), PlanError> {
        if self.data.len() > MAX_COMMENT_IMAGE_BYTES {
            return Err(PlanError::Invalid(format!(
                "{} is larger than {} MiB.",
                self.name,
                MAX_COMMENT_IMAGE_BYTES / (1024 * 1024)
            )));
        }
        if ImageFormat::sniff(&self.data) != Some(self.format) {
            return Err(PlanError::Invalid(format!(
                "{} is not a valid {} picture.",
                self.name,
                match self.format {
                    ImageFormat::Png => "PNG",
                    ImageFormat::Jpeg => "JPEG",
                }
            )));
        }
        Ok(())
    }
}

fn to_base64<S: Serializer>(data: &Arc<[u8]>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(data))
}

fn from_base64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Arc<[u8]>, D::Error> {
    let text = String::deserialize(deserializer)?;
    base64::engine::general_purpose::STANDARD
        .decode(text.as_bytes())
        .map(Arc::from)
        .map_err(serde::de::Error::custom)
}

pub(crate) fn validate(plan: &Plan, indices: &HashMap<TaskId, usize>) -> Result<(), PlanError> {
    for (&task, comment) in &plan.comments {
        if !indices.contains_key(&task) {
            return Err(PlanError::Invalid(format!(
                "A comment references missing task #{task}."
            )));
        }
        comment.validate(task)?;
    }
    Ok(())
}
