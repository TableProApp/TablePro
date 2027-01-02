//! Reading Excel `.xlsx` worksheets into `CsvSheet` rows for the existing import planner.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use chrono::NaiveDate;
use roxmltree::{Document, Node};
use thiserror::Error;
use zip::ZipArchive;

use super::{CsvSheet, MAX_FIELDS};

/// Maximum compressed `.xlsx` file size accepted for import.
pub const MAX_XLSX_FILE_BYTES: usize = 64 * 1024 * 1024;

/// Maximum uncompressed size allowed for any single XML entry inside the archive.
pub const MAX_ENTRY_UNCOMPRESSED_BYTES: usize = 64 * 1024 * 1024;

/// Maximum total uncompressed bytes read across all XML entries in one import.
pub const MAX_TOTAL_UNCOMPRESSED_BYTES: usize = 256 * 1024 * 1024;

/// Maximum number of shared strings kept in memory from `xl/sharedStrings.xml`.
pub const MAX_SHARED_STRINGS: usize = 500_000;

/// Maximum number of data rows read from a single worksheet.
pub const MAX_SHEET_ROWS: usize = 500_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XlsxSheetInfo {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XlsxImportOptions {
    pub sheet_index: usize,
    pub has_header: bool,
    pub null_marker: String,
}

impl Default for XlsxImportOptions {
    fn default() -> Self {
        Self {
            sheet_index: 0,
            has_header: true,
            null_marker: String::new(),
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum XlsxImportError {
    #[error("the file is not a valid XLSX archive")]
    InvalidArchive,

    #[error("the workbook has no worksheets")]
    NoSheets,

    #[error("worksheet index {index} is out of range ({count} sheets)")]
    SheetOutOfRange { index: usize, count: usize },

    #[error("the workbook XML could not be read")]
    MalformedXml,

    #[error("the worksheet XML entry is missing from the archive")]
    MissingSheet,

    #[error("an XML entry exceeds the {limit}-byte uncompressed limit")]
    EntryTooLarge { limit: usize },

    #[error("the workbook exceeds the {limit}-byte total uncompressed limit")]
    TotalSizeTooLarge { limit: usize },

    #[error("the workbook contains more than {limit} shared strings")]
    TooManySharedStrings { limit: usize },

    #[error("row {row} has more than {limit} columns")]
    TooManyFields { row: usize, limit: usize },

    #[error("the worksheet has more than {limit} rows")]
    TooManyRows { limit: usize },
}

/// Lists all worksheets in `bytes` in workbook order.
pub fn list_xlsx_sheets(bytes: &[u8]) -> Result<Vec<XlsxSheetInfo>, XlsxImportError> {
    let mut archive = open_archive(bytes)?;
    let mut budget = MAX_TOTAL_UNCOMPRESSED_BYTES;
    read_sheets(&mut archive, &mut budget).map(|(sheets, _)| sheets)
}

/// Reads the chosen worksheet in `bytes` as a `CsvSheet`.
///
/// `limit` caps the data rows returned (used for previews).
pub fn read_xlsx_sheet(
    bytes: &[u8],
    options: &XlsxImportOptions,
    limit: Option<usize>,
) -> Result<CsvSheet, XlsxImportError> {
    let mut archive = open_archive(bytes)?;
    let mut budget = MAX_TOTAL_UNCOMPRESSED_BYTES;
    let (sheets, date_1904) = read_sheets(&mut archive, &mut budget)?;
    let sheet_info = sheets
        .get(options.sheet_index)
        .ok_or(XlsxImportError::SheetOutOfRange {
            index: options.sheet_index,
            count: sheets.len(),
        })?;
    let shared_strings = read_shared_strings(&mut archive, &mut budget)?;
    let date_styles = read_date_styles(&mut archive, &mut budget)?;
    let xml = read_entry_text(&mut archive, &sheet_info.path, &mut budget)?
        .ok_or(XlsxImportError::MissingSheet)?;

    parse_sheet_xml(&xml, &shared_strings, &date_styles, date_1904, options, limit)
}

fn open_archive(bytes: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>, XlsxImportError> {
    ZipArchive::new(Cursor::new(bytes)).map_err(|_| XlsxImportError::InvalidArchive)
}

fn read_entry_text(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    budget: &mut usize,
) -> Result<Option<String>, XlsxImportError> {
    let entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(_) => return Err(XlsxImportError::InvalidArchive),
    };
    let single_cap = MAX_ENTRY_UNCOMPRESSED_BYTES;
    let cap = (*budget).min(single_cap);
    let mut buf = Vec::new();
    let take_cap = u64::try_from(cap).unwrap_or(u64::MAX).saturating_add(1);
    entry
        .take(take_cap)
        .read_to_end(&mut buf)
        .map_err(|_| XlsxImportError::InvalidArchive)?;
    if buf.len() > cap {
        return if *budget < single_cap {
            Err(XlsxImportError::TotalSizeTooLarge {
                limit: MAX_TOTAL_UNCOMPRESSED_BYTES,
            })
        } else {
            Err(XlsxImportError::EntryTooLarge { limit: single_cap })
        };
    }
    *budget = budget.saturating_sub(buf.len());
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| XlsxImportError::MalformedXml)
}

fn read_sheets(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    budget: &mut usize,
) -> Result<(Vec<XlsxSheetInfo>, bool), XlsxImportError> {
    let workbook_xml = read_entry_text(archive, "xl/workbook.xml", budget)?
        .ok_or(XlsxImportError::MalformedXml)?;
    let rels_xml = read_entry_text(archive, "xl/_rels/workbook.xml.rels", budget)?
        .ok_or(XlsxImportError::MalformedXml)?;
    let rels = parse_rels(&rels_xml)?;

    let doc = Document::parse(&workbook_xml).map_err(|_| XlsxImportError::MalformedXml)?;
    let date_1904 = doc
        .descendants()
        .find(|node| node.has_tag_name("workbookPr"))
        .and_then(|node| node.attribute("date1904"))
        .is_some_and(is_xml_true);

    let mut sheets = Vec::new();
    for node in doc.descendants().filter(|node| node.has_tag_name("sheet")) {
        let Some(name) = node.attribute("name") else {
            continue;
        };
        let Some(rid) = node
            .attributes()
            .find(|attr| attr.name() == "id" || attr.name().ends_with(":id"))
            .map(|attr| attr.value())
        else {
            continue;
        };
        let Some(target) = rels.get(rid) else {
            continue;
        };
        let Some(path) = resolve_sheet_path(target) else {
            return Err(XlsxImportError::MalformedXml);
        };
        sheets.push(XlsxSheetInfo {
            name: name.to_owned(),
            path,
        });
    }
    if sheets.is_empty() {
        return Err(XlsxImportError::NoSheets);
    }
    Ok((sheets, date_1904))
}

fn parse_rels(xml: &str) -> Result<HashMap<String, String>, XlsxImportError> {
    let doc = Document::parse(xml).map_err(|_| XlsxImportError::MalformedXml)?;
    let mut map = HashMap::new();
    for node in doc.descendants().filter(|node| node.has_tag_name("Relationship")) {
        if let (Some(id), Some(target)) = (node.attribute("Id"), node.attribute("Target")) {
            map.insert(id.to_owned(), target.to_owned());
        }
    }
    Ok(map)
}

fn resolve_sheet_path(target: &str) -> Option<String> {
    let cleaned = target.replace('\\', "/");
    let raw = if let Some(stripped) = cleaned.strip_prefix('/') {
        stripped.to_owned()
    } else {
        let relative = cleaned.trim_start_matches("./");
        if relative.starts_with("xl/") {
            relative.to_owned()
        } else {
            format!("xl/{relative}")
        }
    };
    if raw
        .split('/')
        .any(|segment| segment == ".." || segment.is_empty() || segment == ".")
        || !raw.starts_with("xl/")
    {
        return None;
    }
    Some(raw)
}

fn read_shared_strings(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    budget: &mut usize,
) -> Result<Vec<String>, XlsxImportError> {
    let Some(xml) = read_entry_text(archive, "xl/sharedStrings.xml", budget)? else {
        return Ok(Vec::new());
    };
    let doc = Document::parse(&xml).map_err(|_| XlsxImportError::MalformedXml)?;
    let mut strings = Vec::new();
    for si in doc.descendants().filter(|node| node.has_tag_name("si")) {
        if strings.len() >= MAX_SHARED_STRINGS {
            return Err(XlsxImportError::TooManySharedStrings {
                limit: MAX_SHARED_STRINGS,
            });
        }
        strings.push(collect_text_elements(si));
    }
    Ok(strings)
}

fn read_date_styles(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    budget: &mut usize,
) -> Result<Vec<bool>, XlsxImportError> {
    let Some(xml) = read_entry_text(archive, "xl/styles.xml", budget)? else {
        return Ok(Vec::new());
    };
    let doc = Document::parse(&xml).map_err(|_| XlsxImportError::MalformedXml)?;
    let mut date_num_fmts = HashSet::new();
    for fmt in doc.descendants().filter(|node| node.has_tag_name("numFmt")) {
        if let (Some(id), Some(code)) = (fmt.attribute("numFmtId"), fmt.attribute("formatCode"))
            && let Ok(num_id) = id.parse::<u32>()
            && format_code_is_date(code)
        {
            date_num_fmts.insert(num_id);
        }
    }

    let mut styles = Vec::new();
    if let Some(cell_xfs) = doc.descendants().find(|node| node.has_tag_name("cellXfs")) {
        for xf in cell_xfs.children().filter(|node| node.has_tag_name("xf")) {
            let num_fmt_id = xf
                .attribute("numFmtId")
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(0);
            let is_date = is_builtin_date_fmt(num_fmt_id) || date_num_fmts.contains(&num_fmt_id);
            styles.push(is_date);
        }
    }
    Ok(styles)
}

fn parse_sheet_xml(
    xml: &str,
    shared_strings: &[String],
    date_styles: &[bool],
    date_1904: bool,
    options: &XlsxImportOptions,
    limit: Option<usize>,
) -> Result<CsvSheet, XlsxImportError> {
    let doc = Document::parse(xml).map_err(|_| XlsxImportError::MalformedXml)?;
    let Some(sheet_data) = doc.descendants().find(|node| node.has_tag_name("sheetData")) else {
        return Ok(CsvSheet::default());
    };

    let mut headers: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut truncated = false;
    let mut saw_header = false;
    let mut max_width = 0usize;

    let mut prev_row = 0usize;
    for row_node in sheet_data.children().filter(|node| node.has_tag_name("row")) {
        let display_row = row_node
            .attribute("r")
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|num| *num > 0)
            .unwrap_or(prev_row + 1);
        prev_row = display_row;
        let parsed = parse_row(row_node, display_row, shared_strings, date_styles, date_1904)?;
        max_width = max_width.max(parsed.len());

        if options.has_header && !saw_header {
            headers = parsed;
            saw_header = true;
            continue;
        }
        if let Some(cap) = limit
            && rows.len() >= cap
        {
            truncated = true;
            break;
        }
        if rows.len() >= MAX_SHEET_ROWS {
            return Err(XlsxImportError::TooManyRows { limit: MAX_SHEET_ROWS });
        }
        rows.push(parsed);
    }

    if !options.has_header && headers.is_empty() && max_width > 0 {
        headers = vec![String::new(); max_width];
    }

    Ok(CsvSheet {
        headers,
        rows,
        truncated,
    })
}

fn parse_row(
    row_node: Node<'_, '_>,
    display_row: usize,
    shared_strings: &[String],
    date_styles: &[bool],
    date_1904: bool,
) -> Result<Vec<String>, XlsxImportError> {
    let mut values: Vec<String> = Vec::new();
    let mut next_col = 0usize;

    for cell in row_node.children().filter(|node| node.has_tag_name("c")) {
        let col_idx = match cell.attribute("r").map(str::trim).filter(|r| !r.is_empty()) {
            Some(reference) => parse_column_index(reference).ok_or(XlsxImportError::MalformedXml)?,
            None => next_col,
        };
        if col_idx >= MAX_FIELDS {
            return Err(XlsxImportError::TooManyFields {
                row: display_row,
                limit: MAX_FIELDS,
            });
        }
        next_col = col_idx + 1;
        let value = read_cell_value(cell, shared_strings, date_styles, date_1904)?;
        if values.len() <= col_idx {
            values.resize(col_idx + 1, String::new());
        }
        values[col_idx] = value;
    }

    Ok(values)
}

fn read_cell_value(
    cell: Node<'_, '_>,
    shared_strings: &[String],
    date_styles: &[bool],
    date_1904: bool,
) -> Result<String, XlsxImportError> {
    let cell_type = cell.attribute("t").unwrap_or("n");
    match cell_type {
        "s" => {
            let Some(raw) = child_text(cell, "v") else {
                return Ok(String::new());
            };
            let idx = raw.trim().parse::<usize>().map_err(|_| XlsxImportError::MalformedXml)?;
            let value = shared_strings.get(idx).ok_or(XlsxImportError::MalformedXml)?;
            Ok(value.clone())
        }
        "inlineStr" => Ok(cell
            .children()
            .find(|node| node.has_tag_name("is"))
            .map(collect_text_elements)
            .unwrap_or_default()),
        "str" | "e" => Ok(child_text(cell, "v").unwrap_or_default().to_owned()),
        "b" => Ok(match child_text(cell, "v").map(str::trim) {
            Some("1") => "true".to_owned(),
            Some("0") => "false".to_owned(),
            Some(other) => other.to_owned(),
            None => String::new(),
        }),
        _ => {
            let Some(raw) = child_text(cell, "v").map(str::trim) else {
                return Ok(String::new());
            };
            if raw.is_empty() {
                return Ok(String::new());
            }
            let style_idx = cell
                .attribute("s")
                .and_then(|value| value.parse::<usize>().ok());
            let is_date = style_idx
                .and_then(|idx| date_styles.get(idx))
                .copied()
                .unwrap_or(false);
            if is_date
                && let Ok(serial) = raw.parse::<f64>()
                && let Some(formatted) = format_excel_serial(serial, date_1904)
            {
                return Ok(formatted);
            }
            Ok(raw.to_owned())
        }
    }
}

fn collect_text_elements(parent: Node<'_, '_>) -> String {
    let mut out = String::new();
    let mut stack: Vec<Node<'_, '_>> = parent.children().collect();
    stack.reverse();
    while let Some(node) = stack.pop() {
        // Skip CJK phonetic guide (<rPh>) runs so ruby text is not appended to cell values.
        if node.has_tag_name("rPh") {
            continue;
        }
        if node.has_tag_name("t") {
            if let Some(text) = node.text() {
                out.push_str(text);
            }
            continue;
        }
        for child in node.children().rev() {
            stack.push(child);
        }
    }
    out
}

fn child_text<'a>(node: Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    node.children()
        .find(|child| child.has_tag_name(tag))
        .and_then(|child| child.text())
}

fn parse_column_index(reference: &str) -> Option<usize> {
    let mut col = 0usize;
    let mut saw_letter = false;
    for byte in reference.bytes() {
        if byte.is_ascii_alphabetic() {
            saw_letter = true;
            let digit = usize::from(byte.to_ascii_uppercase() - b'A' + 1);
            col = col.checked_mul(26)?.checked_add(digit)?;
        } else {
            break;
        }
    }
    saw_letter.then(|| col - 1)
}

fn is_xml_true(value: &str) -> bool {
    matches!(value.trim(), "1" | "true" | "TRUE" | "True")
}

fn is_builtin_date_fmt(id: u32) -> bool {
    matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58)
}

fn format_code_is_date(code: &str) -> bool {
    let mut in_quotes = false;
    let mut in_brackets = false;
    let mut skip_next = false;
    for ch in code.chars() {
        if skip_next {
            skip_next = false;
            continue;
        }
        match ch {
            '\\' | '_' | '*' => skip_next = true,
            '"' => in_quotes = !in_quotes,
            '[' if !in_quotes => in_brackets = true,
            ']' if !in_quotes => in_brackets = false,
            _ if !in_quotes && !in_brackets => {
                if matches!(ch.to_ascii_lowercase(), 'y' | 'm' | 'd' | 'h' | 's') {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Converts an Excel serial date/datetime number to ISO-8601 date or datetime text.
pub fn format_excel_serial(serial: f64, date_1904: bool) -> Option<String> {
    if !serial.is_finite() || serial < 0.0 || serial > 2_958_465.0 {
        return None;
    }
    let whole_days = serial.floor();
    let frac = serial - whole_days;
    let day_offset = whole_days as i64;
    let base = if date_1904 {
        NaiveDate::from_ymd_opt(1904, 1, 1)?
    } else {
        // Excel preserves Lotus 1-2-3's 1900-02-29 bug: serial 60 is the nonexistent leap day.
        if day_offset == 60 {
            return None;
        }
        let adjusted = if day_offset > 60 { day_offset - 1 } else { day_offset };
        NaiveDate::from_ymd_opt(1899, 12, 31)?.checked_add_signed(chrono::Duration::days(adjusted))?
    };
    let date = if date_1904 {
        base.checked_add_signed(chrono::Duration::days(day_offset))?
    } else {
        base
    };
    if frac < 1e-9 {
        return Some(date.format("%Y-%m-%d").to_string());
    }
    let secs = (frac * 86_400.0).round() as i64;
    let (extra_days, secs_in_day) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let hours = secs_in_day / 3_600;
    let minutes = (secs_in_day % 3_600) / 60;
    let seconds = secs_in_day % 60;
    if day_offset == 0 && extra_days == 0 {
        return Some(format!("{hours:02}:{minutes:02}:{seconds:02}"));
    }
    let final_date = date.checked_add_signed(chrono::Duration::days(extra_days))?;
    Some(format!(
        "{}T{hours:02}:{minutes:02}:{seconds:02}",
        final_date.format("%Y-%m-%d")
    ))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use rust_xlsxwriter::{ExcelDateTime, Format, Workbook};
    use zip::write::SimpleFileOptions;

    use super::*;

    fn build_sample_workbook() -> Vec<u8> {
        let mut workbook = Workbook::new();
        let sheet = workbook.add_worksheet();
        sheet.set_name("Orders").expect("sheet name");
        sheet.write_string(0, 0, "id").expect("id header");
        sheet.write_string(0, 1, "customer").expect("customer header");
        sheet.write_string(0, 2, "active").expect("active header");
        sheet.write_string(0, 3, "ordered_on").expect("date header");

        sheet.write_number(1, 0, 1.0).expect("id 1");
        sheet.write_string(1, 1, "Ada").expect("Ada");
        sheet.write_boolean(1, 2, true).expect("true");
        let date_fmt = Format::new().set_num_format("yyyy-mm-dd");
        let date = ExcelDateTime::from_ymd(2026, 11, 14).expect("date");
        sheet
            .write_datetime_with_format(1, 3, &date, &date_fmt)
            .expect("date cell");

        sheet.write_number(2, 0, 2.0).expect("id 2");
        sheet.write_string(2, 1, "Grace").expect("Grace");
        sheet.write_boolean(2, 2, false).expect("false");

        let second = workbook.add_worksheet();
        second.set_name("Empty").expect("second sheet");
        workbook.save_to_buffer().expect("save xlsx")
    }

    fn zip_with_files(files: &[(&str, &str)]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let options = SimpleFileOptions::default();
            for (name, content) in files {
                writer.start_file(*name, options).expect("start file");
                writer.write_all(content.as_bytes()).expect("write");
            }
            writer.finish().expect("finish zip");
        }
        cursor.into_inner()
    }

    #[test]
    fn reads_sheets_rows_booleans_and_dates_from_workbook() {
        let bytes = build_sample_workbook();
        let sheets = list_xlsx_sheets(&bytes).expect("sheets");
        assert_eq!(sheets.len(), 2);
        assert_eq!(sheets[0].name, "Orders");
        assert_eq!(sheets[1].name, "Empty");

        let full = read_xlsx_sheet(&bytes, &XlsxImportOptions::default(), None).expect("read");
        assert_eq!(full.headers, ["id", "customer", "active", "ordered_on"]);
        assert_eq!(full.rows.len(), 2);
        assert_eq!(full.rows[0], ["1", "Ada", "true", "2026-11-14"]);
        assert_eq!(full.rows[1], ["2", "Grace", "false"]);
        assert!(!full.truncated);

        let preview = read_xlsx_sheet(&bytes, &XlsxImportOptions::default(), Some(1)).expect("preview");
        assert_eq!(preview.rows.len(), 1);
        assert!(preview.truncated);

        let out_of_range = read_xlsx_sheet(
            &bytes,
            &XlsxImportOptions {
                sheet_index: 5,
                ..Default::default()
            },
            None,
        );
        assert!(matches!(out_of_range, Err(XlsxImportError::SheetOutOfRange { .. })));
    }

    #[test]
    fn handles_date1904_sparse_cells_inline_strings_and_rich_text() {
        let bytes = zip_with_files(&[
            (
                "xl/workbook.xml",
                r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><workbookPr date1904="1"/><sheets><sheet name="S1" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Target="/xl/worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/sharedStrings.xml",
                r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><r><t>Hel</t></r><r><t>lo</t></r></si></sst>"#,
            ),
            (
                "xl/styles.xml",
                r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cellXfs><xf numFmtId="0"/><xf numFmtId="14"/></cellXfs></styleSheet>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="inlineStr"><is><t>World</t></is></c></row><row r="2"><c r="A2" s="1"><v>1</v></c></row></sheetData></worksheet>"#,
            ),
        ]);

        let sheet = read_xlsx_sheet(
            &bytes,
            &XlsxImportOptions {
                has_header: false,
                ..Default::default()
            },
            None,
        )
        .expect("read");
        assert_eq!(sheet.headers, ["", "", ""]);
        assert_eq!(sheet.rows[0], ["Hello", "", "World"]);
        assert_eq!(sheet.rows[1], ["1904-01-02"]);
    }

    #[test]
    fn rejects_invalid_archives_and_path_traversal() {
        assert_eq!(list_xlsx_sheets(b"not a zip"), Err(XlsxImportError::InvalidArchive));

        let traversal = zip_with_files(&[
            (
                "xl/workbook.xml",
                r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Bad" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Target="../secret.xml"/></Relationships>"#,
            ),
        ]);
        assert_eq!(list_xlsx_sheets(&traversal), Err(XlsxImportError::MalformedXml));
    }

    #[test]
    fn parses_excel_column_letters_and_serial_edge_cases() {
        assert_eq!(parse_column_index("A1"), Some(0));
        assert_eq!(parse_column_index("Z12"), Some(25));
        assert_eq!(parse_column_index("AA5"), Some(26));
        assert_eq!(parse_column_index("123"), None);

        assert_eq!(format_excel_serial(1.0, false).as_deref(), Some("1900-01-01"));
        assert_eq!(format_excel_serial(60.0, false), None);
        assert_eq!(format_excel_serial(61.0, false).as_deref(), Some("1900-03-01"));
        assert_eq!(format_excel_serial(45658.5, false).as_deref(), Some("2025-01-01T12:00:00"));
        assert_eq!(format_excel_serial(0.5, false).as_deref(), Some("12:00:00"));
        assert_eq!(format_excel_serial(-1.0, false), None);
        assert!(!format_code_is_date("#,##0.00_m"));
        assert!(format_code_is_date("yyyy-mm-dd"));
    }
}
