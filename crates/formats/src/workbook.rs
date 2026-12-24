use anyhow::{Context, Result, ensure};
use rust_xlsxwriter::{Format, Workbook};
use std::io::{Cursor, Read, Write};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const FONT: &str = "Liberation Sans";
const THEME: &str = include_str!("workbook_theme.xml");
const THEME_PATH: &str = "xl/theme/theme1.xml";
const PROPERTIES_PATH: &str = "docProps/app.xml";
const PROPERTIES_NS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties";

pub(super) fn format() -> Format {
    Format::new().set_font_name(FONT)
}

pub(super) fn new() -> Result<Workbook> {
    let mut workbook = Workbook::new();
    workbook.set_default_format(&format(), 20, 64)?;
    Ok(workbook)
}

/// Keep the worksheet XML and compressed data as written. The writer has no
/// application property setter and its built-in theme supplies its own fonts.
pub(super) fn encode(workbook: &mut Workbook) -> Result<Vec<u8>> {
    let bytes = workbook.save_to_buffer()?;
    let mut original = ZipArchive::new(Cursor::new(bytes))?;
    let mut revised = ZipWriter::new(Cursor::new(Vec::new()));
    let mut has_theme = false;
    let mut has_properties = false;
    for index in 0..original.len() {
        let entry = original.by_index_raw(index)?;
        match entry.name()?.as_ref() {
            THEME_PATH => {
                revised.start_file(THEME_PATH, SimpleFileOptions::default())?;
                revised.write_all(THEME.as_bytes())?;
                has_theme = true;
            }
            PROPERTIES_PATH => {
                drop(entry);
                let mut xml = String::new();
                original.by_index(index)?.read_to_string(&mut xml)?;
                let xml = application_properties(xml)?;
                revised.start_file(PROPERTIES_PATH, SimpleFileOptions::default())?;
                revised.write_all(xml.as_bytes())?;
                has_properties = true;
            }
            _ => revised.raw_copy_file(entry)?,
        }
    }
    ensure!(
        has_theme && has_properties,
        "Workbook theme or application properties are missing"
    );
    Ok(revised.finish()?.into_inner())
}

fn application_properties(mut xml: String) -> Result<String> {
    let document = roxmltree::Document::parse(&xml)?;
    let properties = document.root_element();
    let application = properties
        .children()
        .find(|node| node.has_tag_name((PROPERTIES_NS, "Application")))
        .context("Workbook application property is missing")?
        .range();
    let version = properties
        .children()
        .find(|node| node.has_tag_name((PROPERTIES_NS, "AppVersion")))
        .map(|node| node.range());
    let mut edits = vec![(application, "<Application>JacaPlan</Application>")];
    if let Some(version) = version {
        edits.push((version, ""));
    }
    edits.sort_unstable_by_key(|edit| std::cmp::Reverse(edit.0.start));
    for (range, replacement) in edits {
        xml.replace_range(range, replacement);
    }
    Ok(xml)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_workbook_parts_and_writes_neutral_presentation_metadata() {
        let mut workbook = new().unwrap();
        let sheet = workbook.add_worksheet().set_name("Usage").unwrap();
        sheet
            .write_number_with_format(0, 0, 16.5, &format().set_num_format("0.00"))
            .unwrap();
        let mut before = ZipArchive::new(Cursor::new(workbook.save_to_buffer().unwrap())).unwrap();
        let mut after = ZipArchive::new(Cursor::new(encode(&mut workbook).unwrap())).unwrap();
        assert_eq!(
            before
                .file_names()
                .map(|name| name.unwrap())
                .collect::<Vec<_>>(),
            after
                .file_names()
                .map(|name| name.unwrap())
                .collect::<Vec<_>>(),
        );
        for index in 0..before.len() {
            let entry = before.by_index_raw(index).unwrap();
            let name = entry.name().unwrap();
            if !matches!(name.as_ref(), THEME_PATH | PROPERTIES_PATH) {
                let revised = after.by_name(&name).unwrap();
                assert_eq!(entry.crc32(), revised.crc32(), "{name}");
            }
        }

        let xml = |archive: &mut ZipArchive<Cursor<Vec<u8>>>, name: &str| {
            let mut xml = String::new();
            archive
                .by_name(name)
                .unwrap()
                .read_to_string(&mut xml)
                .unwrap();
            xml
        };
        let properties = xml(&mut after, PROPERTIES_PATH);
        assert!(properties.contains("<Application>JacaPlan</Application>"));
        assert!(!properties.contains("<AppVersion>"));
        assert!(properties.contains("<vt:lpstr>Usage</vt:lpstr>"));
        let theme = xml(&mut after, THEME_PATH);
        let document = roxmltree::Document::parse(&theme).unwrap();
        assert_eq!(document.root_element().attribute("name"), Some("JacaPlan"));
        assert_eq!(
            document
                .descendants()
                .filter(|node| node.attribute("typeface") == Some(FONT))
                .count(),
            2,
        );
        assert!(xml(&mut after, "xl/styles.xml").contains(FONT));
    }
}
