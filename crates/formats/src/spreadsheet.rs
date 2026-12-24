//! Data-only spreadsheet I/O for mapped project imports and exports.

use anyhow::{Context, Result, bail, ensure};
use calamine::{Data, DataType, Reader, Xlsx};
use std::{io::Cursor, path::Path};

const MAX_ROWS: usize = jacaplan_core::MAX_TASKS + 1;
const MAX_COLUMNS: usize = 256;

pub struct Table {
    pub headings: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

fn is_xlsx(path: &Path) -> Result<bool> {
    let extension = path.extension().and_then(|value| value.to_str());
    match extension.map(str::to_ascii_lowercase).as_deref() {
        Some("xlsx") => Ok(true),
        Some("csv") => Ok(false),
        _ => bail!("Choose an .xlsx or .csv file"),
    }
}

pub fn worksheets(path: &Path) -> Result<Vec<String>> {
    if is_xlsx(path)? {
        let workbook = Xlsx::new(Cursor::new(super::read_file(path)?))
            .context("Could not open the workbook")?;
        Ok(workbook.sheet_names())
    } else {
        Ok(vec![])
    }
}

pub fn open(path: &Path, sheet: Option<&str>) -> Result<Table> {
    let bytes = super::read_file(path)?;
    let mut rows: Vec<Vec<String>> = Vec::new();
    if is_xlsx(path)? {
        let mut workbook = Xlsx::new(Cursor::new(bytes)).context("Could not open the workbook")?;
        let name = sheet
            .map(str::to_owned)
            .or_else(|| workbook.sheet_names().first().cloned())
            .context("The workbook contains no worksheets")?;
        let range = workbook
            .worksheet_range(&name)
            .with_context(|| format!("Reading worksheet {name}"))?;
        ensure!(
            range.height() <= MAX_ROWS && range.width() <= MAX_COLUMNS,
            "The worksheet exceeds {MAX_ROWS} rows or {MAX_COLUMNS} columns"
        );
        for row in range.rows() {
            rows.push(row.iter().map(excel_text).collect());
        }
    } else {
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_reader(bytes.as_slice());
        for row in reader.records() {
            let row = row.context("Reading a CSV record")?;
            ensure!(
                rows.len() < MAX_ROWS && row.len() <= MAX_COLUMNS,
                "The file exceeds {MAX_ROWS} rows or {MAX_COLUMNS} columns"
            );
            rows.push(row.iter().map(restore_literal).collect());
        }
    }
    let mut rows = rows.into_iter();
    let headings = rows.next().context("The sheet has no header row")?;
    ensure!(
        headings.iter().any(|heading| !heading.trim().is_empty()),
        "The sheet has no column headings"
    );
    Ok(Table {
        headings,
        rows: rows.collect(),
    })
}

fn excel_text(value: &Data) -> String {
    match value {
        Data::Empty => String::new(),
        Data::DateTime(_) => value.as_datetime().map_or_else(
            || value.to_string(),
            |date| {
                if date.time() == chrono::NaiveTime::MIN {
                    date.date().to_string()
                } else {
                    date.format("%Y-%m-%d %H:%M:%S").to_string()
                }
            },
        ),
        _ => value.to_string(),
    }
}

fn could_be_formula(text: &str) -> bool {
    text.trim_start().starts_with(['=', '+', '-', '@']) || text.starts_with(['\r', '\n', '\t'])
}

fn protect_literal(text: &str) -> String {
    if could_be_formula(text) || text.starts_with('\'') {
        format!("'{text}")
    } else {
        text.to_owned()
    }
}

fn restore_literal(text: &str) -> String {
    if let Some(literal) = text.strip_prefix('\'')
        && (could_be_formula(literal) || literal.starts_with('\''))
    {
        return literal.to_owned();
    }
    text.to_owned()
}

pub fn save(path: &Path, headings: &[String], rows: &[Vec<String>]) -> Result<()> {
    ensure!(
        !headings.is_empty() && headings.len() <= MAX_COLUMNS && rows.len() < MAX_ROWS,
        "Spreadsheet exceeds {MAX_ROWS} rows or {MAX_COLUMNS} columns"
    );
    ensure!(
        rows.iter().all(|row| row.len() == headings.len()),
        "Rows have different column counts"
    );
    let bytes = if is_xlsx(path)? {
        let mut workbook = super::workbook::new()?;
        let worksheet = workbook.add_worksheet();
        for (row, cells) in std::iter::once(headings)
            .chain(rows.iter().map(Vec::as_slice))
            .enumerate()
        {
            for (column, text) in cells.iter().enumerate() {
                worksheet.write_string(row as u32, column as u16, text)?;
            }
        }
        super::workbook::encode(&mut workbook)?
    } else {
        let mut writer = csv::Writer::from_writer(Vec::new());
        for cells in std::iter::once(headings).chain(rows.iter().map(Vec::as_slice)) {
            writer.write_record(cells.iter().map(|text| protect_literal(text)))?;
        }
        writer.into_inner()?
    };
    super::write_file(path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_mapped_spreadsheet_cells_as_literals() {
        let folder = tempfile::tempdir().unwrap();
        let headings = vec!["ID".into(), "Name".into(), "Start".into()];
        let rows = vec![
            vec![
                "12".into(),
                "Quote, \"line\"\nwith newline".into(),
                "2026-01-05".into(),
            ],
            vec!["13".into(), "=1+1".into(), "'=quoted".into()],
        ];
        for extension in ["csv", "xlsx"] {
            let path = folder.path().join(format!("exchange.{extension}"));
            save(&path, &headings, &rows).unwrap();
            if extension == "xlsx" {
                assert_eq!(worksheets(&path).unwrap(), ["Sheet1"]);
            }
            let reopened = open(&path, None).unwrap();
            assert_eq!(reopened.headings, headings);
            assert_eq!(reopened.rows, rows);
        }
        let csv = std::fs::read_to_string(folder.path().join("exchange.csv")).unwrap();
        assert!(csv.contains("'=1+1"));
    }
}
