use super::{Element, child, children, element, value};
use anyhow::{Context, Result, ensure};
use jacaplan_core::{WbsLevel, WbsScheme, WbsSequence};

pub(super) fn read(root: Element<'_, '_>) -> Result<WbsScheme> {
    let Some(masks) = child(root, "WBSMasks") else {
        return Ok(WbsScheme::default());
    };
    let mut scheme = WbsScheme {
        prefix: value(masks, "Prefix").unwrap_or_default().into(),
        ..WbsScheme::default()
    };
    for node in children(masks, "Masks").flat_map(|section| children(section, "WBSMask")) {
        let level: usize = value(node, "Level")
            .context("WBS mask level is missing")?
            .parse()
            .context("Invalid WBS mask level")?;
        ensure!(
            (1..=jacaplan_core::MAX_DEPTH + 1).contains(&level),
            "WBS mask level is out of range"
        );
        let sequence = match value(node, "Type") {
            Some("0") => WbsSequence::Numbers,
            Some("1") => WbsSequence::Uppercase,
            Some("2") => WbsSequence::Lowercase,
            Some("3") => WbsSequence::Characters,
            _ => anyhow::bail!("Unsupported WBS mask type at level {level}"),
        };
        let length = value(node, "Length")
            .filter(|text| !text.is_empty())
            .map_or(Ok(0), str::parse)
            .context("Invalid WBS mask length")?;
        if scheme.levels.len() < level {
            scheme.levels.resize(level, WbsLevel::default());
        }
        let separator = value(node, "Separator").unwrap_or(".").to_owned();
        scheme.levels[level - 1] = WbsLevel {
            sequence,
            length,
            separator,
        };
    }
    scheme.validate()?;
    Ok(scheme)
}

pub(super) fn write(xml: &mut String, scheme: &WbsScheme) {
    if scheme.is_default() {
        return;
    }
    xml.push_str("  <WBSMasks>\n");
    element(xml, 4, "VerifyUniqueCodes", 1);
    element(xml, 4, "GenerateCodes", 0);
    if !scheme.prefix.is_empty() {
        element(xml, 4, "Prefix", &scheme.prefix);
    }
    for (index, level) in scheme.levels.iter().enumerate() {
        xml.push_str("    <Masks>\n      <WBSMask>\n");
        element(xml, 8, "Level", index + 1);
        let kind = match level.sequence {
            WbsSequence::Numbers => 0,
            WbsSequence::Uppercase => 1,
            WbsSequence::Lowercase => 2,
            WbsSequence::Characters => 3,
        };
        element(xml, 8, "Type", kind);
        if level.length > 0 {
            element(xml, 8, "Length", level.length);
        }
        element(xml, 8, "Separator", &level.separator);
        xml.push_str("      </WBSMask>\n    </Masks>\n");
    }
    xml.push_str("  </WBSMasks>\n");
}
