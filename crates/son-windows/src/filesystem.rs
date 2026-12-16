//! Hardened filesystem sandbox, archive manager, and pure-Rust OpenXML generator.
//!
//! Enforces canonicalized path jail validation (`SafeFilesystem::validate_path`),
//! blocking drive roots, Windows/Unix system directories, relative traversal,
//! and sensitive credential markers; prevents Zip-Slip during ZIP extraction;
//! and writes minimal `.docx`, `.xlsx`, and `.pptx` OpenXML packages natively.

use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use thiserror::Error;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::ZipArchive;

/// Errors returned by path security validation, filesystem I/O, or ZIP operations.
#[derive(Debug, Error)]
pub enum FsError {
    #[error("Security Error: {0}")]
    SecurityBlocked(String),

    #[error("Path does not exist: '{0}'")]
    NotFound(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
}

/// Directory entry metadata returned by `SafeFilesystem::list_directory`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size_bytes: u64,
}

/// Supported OpenXML Office document formats generated natively by `SafeFilesystem`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeDocFormat {
    Docx,
    Xlsx,
    Pptx,
}

/// Canonicalizes paths safely, enforcing OS root/system directory guards, credential
/// isolation, symlink/junction checks, Zip-Slip defenses, and OpenXML document creation.
#[derive(Debug, Default)]
pub struct SafeFilesystem;

impl SafeFilesystem {
    const MAX_READ_BYTES: usize = 2 * 1024 * 1024;
    const MAX_ZIP_ENTRIES: usize = 4096;
    const MAX_ZIP_UNCOMPRESSED_BYTES: u64 = 256 * 1024 * 1024;

    const FORBIDDEN_PREFIXES: &[&str] = &[
        "c:\\windows",
        "c:\\program files",
        "c:\\program files (x86)",
        "c:\\programdata",
        "/etc",
        "/usr",
        "/var",
        "/bin",
        "/sbin",
    ];

    const SENSITIVE_MARKERS: &[&str] = &[".env", "id_rsa", ".ssh", ".aws", "credentials"];

    /// Canonicalize a target path (even if leaf doesn't exist yet) and validate access rules.
    pub fn validate_path(raw_path: &str, allow_delete_check: bool) -> Result<PathBuf, FsError> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Err(FsError::SecurityBlocked("Empty path provided.".to_string()));
        }
        if trimmed.contains('\0') {
            return Err(FsError::SecurityBlocked(
                "Null byte detected in path.".to_string(),
            ));
        }

        // Reject Windows UNC network shares (`\\server\share`), device paths (`\\.\C:`),
        // and `//server/share` BEFORE calling `.exists()` or `canonicalize()` so SMB cannot
        // leak Net-NTLMv2 hashes or probe raw disk devices. Allow only normalized `\\?\<drive>:\`.
        if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
            let safe_extended = trimmed.strip_prefix(r"\\?\").is_some_and(|rest| {
                let bytes = rest.as_bytes();
                bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && (bytes[2] == b'\\' || bytes[2] == b'/')
            });
            if !safe_extended {
                return Err(FsError::SecurityBlocked(format!(
                    "UNC network share or Windows device namespace path rejected: '{trimmed}'"
                )));
            }
        }

        // Reject NTFS Alternate Data Streams (`file.txt:stream`) after optional `C:` drive prefix.
        let ads_check = trimmed
            .strip_prefix(r"\\?\")
            .unwrap_or(trimmed);
        let tail_after_drive = if ads_check.as_bytes().get(1) == Some(&b':')
            && ads_check.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        {
            &ads_check[2..]
        } else {
            ads_check
        };
        if tail_after_drive.contains(':') {
            return Err(FsError::SecurityBlocked(format!(
                "NTFS alternate data stream path rejected: '{trimmed}'"
            )));
        }

        // Reject reserved DOS device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`).
        for part in ads_check.split(['\\', '/']) {
            if part.is_empty() {
                continue;
            }
            let stem = part.split('.').next().unwrap_or(part).to_ascii_uppercase();
            if matches!(
                stem.as_str(),
                "CON"
                    | "PRN"
                    | "AUX"
                    | "NUL"
                    | "COM1"
                    | "COM2"
                    | "COM3"
                    | "COM4"
                    | "COM5"
                    | "COM6"
                    | "COM7"
                    | "COM8"
                    | "COM9"
                    | "LPT1"
                    | "LPT2"
                    | "LPT3"
                    | "LPT4"
                    | "LPT5"
                    | "LPT6"
                    | "LPT7"
                    | "LPT8"
                    | "LPT9"
            ) {
                return Err(FsError::SecurityBlocked(format!(
                    "Reserved Windows device filename rejected: '{part}'"
                )));
            }
        }

        let input_path = Path::new(trimmed);
        // Reject raw parent-directory escapes before resolution when relative
        if !input_path.is_absolute()
            && input_path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(FsError::SecurityBlocked(format!(
                "Relative path traversal rejected: '{trimmed}'"
            )));
        }

        let resolved = resolve_existing_or_parent(input_path)?;
        let lossy = resolved.to_string_lossy().to_ascii_lowercase();
        // Strip Windows `\\?\` extended-path prefix emitted by `fs::canonicalize` before prefix checks.
        let clean = lossy.strip_prefix(r"\\?\").unwrap_or(&lossy).to_string();

        // Block drive roots (e.g., C:\ or D:\)
        let without_slash = clean.trim_end_matches(['\\', '/']);
        if without_slash.len() <= 2 && without_slash.ends_with(':') || clean == "/" {
            return Err(FsError::SecurityBlocked(format!(
                "Access to drive root '{clean}' is forbidden."
            )));
        }

        // Block critical OS / system directories
        for prefix in Self::FORBIDDEN_PREFIXES {
            if clean == *prefix
                || clean.starts_with(&format!("{prefix}\\"))
                || clean.starts_with(&format!("{prefix}/"))
            {
                return Err(FsError::SecurityBlocked(format!(
                    "Access to protected system directory '{clean}' is forbidden."
                )));
            }
        }

        // Protect C:\Users root when deleting
        if allow_delete_check && (clean == "c:\\users" || clean == "c:\\users\\default") {
            return Err(FsError::SecurityBlocked(format!(
                "Deletion of protected user root '{clean}' is forbidden."
            )));
        }

        // Block credential files/directories (`.env`, SSH keys, AWS creds) across all operations.
        for marker in Self::SENSITIVE_MARKERS {
            if clean.contains(marker) {
                return Err(FsError::SecurityBlocked(format!(
                    "Access to sensitive credential path matching '{marker}' is forbidden."
                )));
            }
        }

        Ok(resolved)
    }

    /// List directory entries sorted directories-first, capped at `max_entries`.
    pub fn list_directory(path: &str, max_entries: usize) -> Result<Vec<FileEntry>, FsError> {
        let resolved = Self::validate_path(path, false)?;
        if !resolved.is_dir() {
            return Err(FsError::NotFound(resolved.display().to_string()));
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(&resolved)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            out.push(FileEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                path: entry.path().display().to_string(),
                is_dir: meta.is_dir(),
                size_bytes: if meta.is_file() { meta.len() } else { 0 },
            });
            if out.len() >= max_entries {
                break;
            }
        }
        out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    /// Read a UTF-8/lossy text file safely, truncating files larger than 2 MiB.
    pub fn read_text_file(path: &str) -> Result<String, FsError> {
        let resolved = Self::validate_path(path, false)?;
        if !resolved.is_file() {
            return Err(FsError::NotFound(resolved.display().to_string()));
        }
        let meta = fs::metadata(&resolved)?;
        if meta.len() as usize > Self::MAX_READ_BYTES {
            let mut file = File::open(&resolved)?;
            let mut buf = vec![0u8; Self::MAX_READ_BYTES];
            let n = file.read(&mut buf)?;
            buf.truncate(n);
            return Ok(format!(
                "{}\n...[TRUNCATED AT 2 MiB]",
                String::from_utf8_lossy(&buf)
            ));
        }
        let bytes = fs::read(&resolved)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Validate destination path, create missing parent directories, and write UTF-8 text.
    pub fn write_text_file(path: &str, content: &str) -> Result<PathBuf, FsError> {
        let resolved = Self::validate_path(path, false)?;
        if let Some(parent) = resolved.parent() {
            if !parent.exists() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(&resolved, content.as_bytes())?;
        Ok(resolved)
    }

    /// Validate target path and create the directory (including missing parents).
    pub fn create_directory(path: &str) -> Result<PathBuf, FsError> {
        let resolved = Self::validate_path(path, false)?;
        fs::create_dir_all(&resolved)?;
        Ok(resolved)
    }

    /// Safely delete a validated file or directory (with extra root-protection checks).
    pub fn delete_path(path: &str) -> Result<(), FsError> {
        let resolved = Self::validate_path(path, true)?;
        if !resolved.exists() {
            return Err(FsError::NotFound(resolved.display().to_string()));
        }
        if resolved.is_dir() {
            fs::remove_dir_all(&resolved)?;
        } else {
            fs::remove_file(&resolved)?;
        }
        Ok(())
    }

    /// Validate both source and destination paths and copy a file or directory recursively.
    pub fn copy_path(src: &str, dst: &str) -> Result<PathBuf, FsError> {
        let src_p = Self::validate_path(src, false)?;
        let dst_p = Self::validate_path(dst, false)?;
        if !src_p.exists() {
            return Err(FsError::NotFound(src_p.display().to_string()));
        }
        if src_p.is_file() {
            if let Some(parent) = dst_p.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&src_p, &dst_p)?;
        } else {
            copy_dir_recursive(&src_p, &dst_p)?;
        }
        Ok(dst_p)
    }

    /// Validate both endpoints and move/rename a file or directory (cross-volume fallback via copy+delete).
    pub fn move_path(src: &str, dst: &str) -> Result<PathBuf, FsError> {
        let src_p = Self::validate_path(src, true)?;
        let dst_p = Self::validate_path(dst, false)?;
        if !src_p.exists() {
            return Err(FsError::NotFound(src_p.display().to_string()));
        }
        if let Some(parent) = dst_p.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::rename(&src_p, &dst_p).is_err() {
            Self::copy_path(src, dst)?;
            Self::delete_path(src)?;
        }
        Ok(dst_p)
    }

    /// Search a validated directory tree (max depth 6, no symlink following) for filenames matching `pattern`.
    pub fn search_files(
        directory: &str,
        pattern: &str,
        max_results: usize,
    ) -> Result<Vec<String>, FsError> {
        let root = Self::validate_path(directory, false)?;
        if !root.is_dir() {
            return Err(FsError::NotFound(root.display().to_string()));
        }
        let needle = pattern.trim().to_ascii_lowercase();
        let mut results = Vec::new();
        for entry in WalkDir::new(&root)
            .max_depth(6)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
        {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.contains(&needle) {
                results.push(entry.path().display().to_string());
                if results.len() >= max_results {
                    break;
                }
            }
        }
        Ok(results)
    }

    /// Compress a validated directory tree (without following symlinks) into a ZIP archive.
    pub fn compress_folder(folder_path: &str, zip_path: &str) -> Result<PathBuf, FsError> {
        let src = Self::validate_path(folder_path, false)?;
        let dst = Self::validate_path(zip_path, false)?;
        if !src.is_dir() {
            return Err(FsError::NotFound(src.display().to_string()));
        }
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = File::create(&dst)?;
        let mut zip = zip::ZipWriter::new(file);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

        for entry in WalkDir::new(&src)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
        {
            let p = entry.path();
            if let Ok(rel) = p.strip_prefix(&src) {
                if rel.as_os_str().is_empty() {
                    continue;
                }
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                if p.is_file() {
                    zip.start_file(rel_str, options)?;
                    let mut f = File::open(p)?;
                    std::io::copy(&mut f, &mut zip)?;
                } else if p.is_dir() {
                    zip.add_directory(rel_str, options)?;
                }
            }
        }
        zip.finish()?;
        Ok(dst)
    }

    /// Extract ZIP archive with strict Zip-Slip path containment enforcement.
    pub fn extract_zip(zip_path: &str, extract_to: &str) -> Result<Vec<String>, FsError> {
        let z_path = Self::validate_path(zip_path, false)?;
        let dest_root = Self::validate_path(extract_to, false)?;
        fs::create_dir_all(&dest_root)?;
        let canonical_dest = fs::canonicalize(&dest_root)?;

        let file = File::open(&z_path)?;
        let mut archive = ZipArchive::new(file)?;
        if archive.len() > Self::MAX_ZIP_ENTRIES {
            return Err(FsError::SecurityBlocked(format!(
                "Archive entry count {} exceeds limit ({}).",
                archive.len(),
                Self::MAX_ZIP_ENTRIES
            )));
        }
        let mut extracted = Vec::new();
        let mut cumulative_bytes: u64 = 0;

        for i in 0..archive.len() {
            let mut item = archive.by_index(i)?;
            let entry_name = item
                .name()
                .map(|s| s.into_owned())
                .unwrap_or_else(|_| format!("index_{i}"));
            if item.is_symlink() {
                return Err(FsError::SecurityBlocked(format!(
                    "Symlink entry blocked inside archive: '{entry_name}'"
                )));
            }
            // Double-check Zip-Slip containment via `enclosed_name()` and canonical prefix match.
            let enclosed = item.enclosed_name().ok_or_else(|| {
                FsError::SecurityBlocked(format!(
                    "Zip-Slip traversal blocked for archive entry '{entry_name}'"
                ))
            })?;
            let out_path = canonical_dest.join(enclosed);
            if !out_path.starts_with(&canonical_dest) {
                return Err(FsError::SecurityBlocked(format!(
                    "Archive entry escapes target directory: '{entry_name}'"
                )));
            }
            if item.is_dir() {
                fs::create_dir_all(&out_path)?;
            } else {
                let remaining = Self::MAX_ZIP_UNCOMPRESSED_BYTES.saturating_sub(cumulative_bytes);
                if remaining == 0 {
                    return Err(FsError::SecurityBlocked(
                        "ZIP archive exceeded maximum decompressed byte budget.".to_string(),
                    ));
                }
                if let Some(parent) = out_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out_file = File::create(&out_path)?;
                let written = std::io::copy(&mut (&mut item).take(remaining + 1), &mut out_file)?;
                if written > remaining {
                    drop(out_file);
                    let _ = fs::remove_file(&out_path);
                    return Err(FsError::SecurityBlocked(format!(
                        "ZIP bomb / oversized decompression blocked on entry '{entry_name}'."
                    )));
                }
                cumulative_bytes = cumulative_bytes.saturating_add(written);
                extracted.push(out_path.display().to_string());
            }
        }
        Ok(extracted)
    }

    /// Pure-Rust OpenXML document writer (`.docx`, `.xlsx`, `.pptx`) requiring zero Python libraries.
    pub fn create_office_document(
        path: &str,
        title: &str,
        content: &str,
        format: OfficeDocFormat,
    ) -> Result<PathBuf, FsError> {
        let dst = Self::validate_path(path, false)?;
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = File::create(&dst)?;
        let mut zip = zip::ZipWriter::new(file);
        let opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

        let safe_title = xml_escape(title);
        match format {
            OfficeDocFormat::Docx => write_minimal_docx(&mut zip, opts, &safe_title, content)?,
            OfficeDocFormat::Xlsx => write_minimal_xlsx(&mut zip, opts, &safe_title, content)?,
            OfficeDocFormat::Pptx => write_minimal_pptx(&mut zip, opts, &safe_title, content)?,
        }
        zip.finish()?;
        Ok(dst)
    }
}

// Canonicalize either the path itself or its deepest existing ancestor so symlink/junction
// redirects in parent directories are resolved before jail prefix checks run.
fn resolve_existing_or_parent(input: &Path) -> Result<PathBuf, FsError> {
    if input.exists() {
        return Ok(fs::canonicalize(input)?);
    }
    // Walk ancestors until an existing directory can be canonicalized
    let mut missing_suffix = Vec::new();
    let mut cursor = input;
    while !cursor.exists() {
        if let Some(name) = cursor.file_name() {
            missing_suffix.push(name.to_os_string());
        } else {
            return Ok(input.to_path_buf());
        }
        cursor = match cursor.parent() {
            Some(p) => p,
            None => return Ok(input.to_path_buf()),
        };
    }
    let mut base = fs::canonicalize(cursor)?;
    for part in missing_suffix.into_iter().rev() {
        base.push(part);
    }
    Ok(base)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), FsError> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn write_minimal_docx<W: Write + std::io::Seek>(
    zip: &mut zip::ZipWriter<W>,
    opts: SimpleFileOptions,
    safe_title: &str,
    content: &str,
) -> Result<(), FsError> {
    zip.start_file("[Content_Types].xml", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#,
    )?;
    zip.start_file("_rels/.rels", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
    )?;
    zip.start_file("word/document.xml", opts)?;
    let mut body = format!(
        "<w:p><w:r><w:rPr><w:b/><w:sz w:val=\"32\"/></w:rPr><w:t>{safe_title}</w:t></w:r></w:p>"
    );
    for line in content.lines() {
        let esc = xml_escape(line);
        body.push_str(&format!(
            "<w:p><w:r><w:t xml:space=\"preserve\">{esc}</w:t></w:r></w:p>"
        ));
    }
    let doc_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>{body}<w:sectPr/></w:body>
</w:document>"#
    );
    zip.write_all(doc_xml.as_bytes())?;
    Ok(())
}

fn write_minimal_xlsx<W: Write + std::io::Seek>(
    zip: &mut zip::ZipWriter<W>,
    opts: SimpleFileOptions,
    safe_title: &str,
    content: &str,
) -> Result<(), FsError> {
    zip.start_file("[Content_Types].xml", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#,
    )?;
    zip.start_file("_rels/.rels", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#,
    )?;
    zip.start_file("xl/_rels/workbook.xml.rels", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#,
    )?;
    zip.start_file("xl/workbook.xml", opts)?;
    zip.write_all(
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="{safe_title}" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#
        )
        .as_bytes(),
    )?;
    zip.start_file("xl/worksheets/sheet1.xml", opts)?;
    let mut rows = String::new();
    for (idx, line) in content.lines().enumerate() {
        let row_num = idx + 1;
        let mut cells = String::new();
        for (col_idx, cell) in line.split(',').enumerate() {
            let col_letter = ((b'A') + (col_idx.min(25) as u8)) as char;
            let val = xml_escape(cell.trim());
            cells.push_str(&format!(
                "<c r=\"{col_letter}{row_num}\" t=\"inlineStr\"><is><t>{val}</t></is></c>"
            ));
        }
        rows.push_str(&format!("<row r=\"{row_num}\">{cells}</row>"));
    }
    let sheet_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#
    );
    zip.write_all(sheet_xml.as_bytes())?;
    Ok(())
}

fn write_minimal_pptx<W: Write + std::io::Seek>(
    zip: &mut zip::ZipWriter<W>,
    opts: SimpleFileOptions,
    safe_title: &str,
    content: &str,
) -> Result<(), FsError> {
    zip.start_file("[Content_Types].xml", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
</Types>"#,
    )?;
    zip.start_file("_rels/.rels", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"#,
    )?;
    zip.start_file("ppt/_rels/presentation.xml.rels", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#,
    )?;
    zip.start_file("ppt/presentation.xml", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
</p:presentation>"#,
    )?;
    zip.start_file("ppt/slides/slide1.xml", opts)?;
    let safe_body = xml_escape(content);
    let slide = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{safe_title}</a:t></a:r></a:p><a:p><a:r><a:t>{safe_body}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld>
</p:sld>"#
    );
    zip.write_all(slide.as_bytes())?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn blocks_system_dirs_drive_roots_and_credentials() {
        assert!(SafeFilesystem::validate_path(r"C:\", false).is_err());
        assert!(SafeFilesystem::validate_path(r"C:\Windows\System32\cmd.exe", false).is_err());
        assert!(SafeFilesystem::validate_path(r"C:\AI\SON\.env", false).is_err());
        assert!(SafeFilesystem::validate_path(r"..\secret.txt", false).is_err());
        assert!(SafeFilesystem::validate_path(r"\\attacker.example\share\leak.txt", false).is_err());
        assert!(SafeFilesystem::validate_path(r"//attacker.example/share/leak.txt", false).is_err());
        assert!(SafeFilesystem::validate_path(r"\\.\PhysicalDrive0", false).is_err());
        assert!(SafeFilesystem::validate_path(r"C:\Temp\note.txt:hidden_stream", false).is_err());
        assert!(SafeFilesystem::validate_path(r"C:\Temp\CON.txt", false).is_err());
    }

    #[test]
    fn compresses_extracts_and_blocks_zip_slip() {
        let dir = TempDir::new().expect("temp dir");
        let src = dir.path().join("src");
        fs::create_dir_all(&src).expect("mkdir");
        fs::write(src.join("hello.txt"), "world").expect("write");

        let zip_file = dir.path().join("archive.zip");
        SafeFilesystem::compress_folder(
            &src.display().to_string(),
            &zip_file.display().to_string(),
        )
        .expect("zip ok");
        let out_dir = dir.path().join("out");
        let items = SafeFilesystem::extract_zip(
            &zip_file.display().to_string(),
            &out_dir.display().to_string(),
        )
        .expect("unzip ok");
        assert_eq!(items.len(), 1);
        assert_eq!(
            fs::read_to_string(out_dir.join("hello.txt")).expect("read"),
            "world"
        );

        // Build malicious zip with ../escape.txt
        let bad_zip = dir.path().join("bad.zip");
        {
            let f = File::create(&bad_zip).expect("create");
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("../escape.txt", SimpleFileOptions::default())
                .expect("entry");
            zw.write_all(b"evil").expect("write");
            zw.finish().expect("finish");
        }
        let err = SafeFilesystem::extract_zip(
            &bad_zip.display().to_string(),
            &out_dir.display().to_string(),
        )
        .expect_err("must block zip-slip");
        assert!(matches!(err, FsError::SecurityBlocked(_)));
    }

    #[test]
    fn generates_valid_docx_xlsx_pptx_archives() {
        let dir = TempDir::new().expect("temp dir");
        for (name, fmt) in [
            ("doc.docx", OfficeDocFormat::Docx),
            ("sheet.xlsx", OfficeDocFormat::Xlsx),
            ("deck.pptx", OfficeDocFormat::Pptx),
        ] {
            let p = dir.path().join(name);
            SafeFilesystem::create_office_document(
                &p.display().to_string(),
                "Test Title",
                "A,B\n1,2",
                fmt,
            )
            .expect("office doc");
            assert!(p.exists());
            assert!(fs::metadata(&p).expect("meta").len() > 100);
        }
    }
}
