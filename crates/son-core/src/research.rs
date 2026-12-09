//! Post-generation Artifact Structural Verification & Monitoring Snapshot (`son-core::research`).
//!
//! Ensures generated PDFs, Office OpenXML documents (`.docx`, `.xlsx`, `.pptx`), JSON/CSV,
//! PNG screenshots, and Markdown files actually exist on disk, are non-empty, and pass
//! format-specific structural magic/header validation before SON reports success.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

/// Detailed verification report for one generated file artifact.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArtifactVerificationReport {
    pub path: String,
    pub exists: bool,
    pub non_empty: bool,
    pub byte_size: u64,
    pub format: String,
    pub structurally_valid: bool,
    pub detail: String,
}

/// Verify an artifact file on disk cleanly without trusting unverified claims.
pub fn verify_generated_artifact(path: &Path) -> ArtifactVerificationReport {
    let path_str = path.to_string_lossy().to_string();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let Ok(meta) = fs::metadata(path) else {
        return ArtifactVerificationReport {
            path: path_str,
            exists: false,
            non_empty: false,
            byte_size: 0,
            format: ext,
            structurally_valid: false,
            detail: "File does not exist on disk.".to_string(),
        };
    };
    if !meta.is_file() || meta.len() == 0 {
        return ArtifactVerificationReport {
            path: path_str,
            exists: meta.is_file(),
            non_empty: false,
            byte_size: meta.len(),
            format: ext,
            structurally_valid: false,
            detail: "Artifact file is empty (0 bytes) or not a regular file.".to_string(),
        };
    }

    let mut bytes = Vec::new();
    let max_read = 1_048_576u64;
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) => {
            return ArtifactVerificationReport {
                path: path_str,
                exists: true,
                non_empty: true,
                byte_size: meta.len(),
                format: ext,
                structurally_valid: false,
                detail: format!("Failed opening artifact file: {e}"),
            };
        }
    };
    {
        use std::io::Read;
        if let Err(e) = file.take(max_read).read_to_end(&mut bytes) {
            return ArtifactVerificationReport {
                path: path_str,
                exists: true,
                non_empty: true,
                byte_size: meta.len(),
                format: ext,
                structurally_valid: false,
                detail: format!("Failed reading artifact bytes: {e}"),
            };
        }
    }

    let (valid, detail) = match ext.as_str() {
        "pdf" => {
            let has_eof = if meta.len() > max_read {
                use std::io::{Read, Seek, SeekFrom};
                let mut tail = Vec::new();
                if let Ok(mut f) = fs::File::open(path) {
                    let start = meta.len().saturating_sub(2048);
                    if f.seek(SeekFrom::Start(start)).is_ok() {
                        let _ = f.take(2048).read_to_end(&mut tail);
                    }
                }
                tail.windows(5).any(|w| w == b"%%EOF")
            } else {
                bytes.windows(5).any(|w| w == b"%%EOF")
            };
            if bytes.starts_with(b"%PDF-") && has_eof {
                (true, "Valid PDF header and %%EOF marker verified.".to_string())
            } else {
                (false, "Missing %PDF- header or %%EOF trailer.".to_string())
            }
        }
        "docx" | "xlsx" | "pptx" | "zip" => {
            if bytes.starts_with(b"PK\x03\x04") {
                (true, format!("Valid OpenXML/ZIP archive signature verified for .{ext}."))
            } else {
                (false, format!("Invalid ZIP/OpenXML header for .{ext}."))
            }
        }
        "png" => {
            if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
                (true, "Valid PNG signature verified.".to_string())
            } else {
                (false, "Invalid PNG header signature.".to_string())
            }
        }
        "jpg" | "jpeg" => {
            if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
                (true, "Valid JPEG signature verified.".to_string())
            } else {
                (false, "Invalid JPEG header signature.".to_string())
            }
        }
        "json" => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(_) => (true, "Valid UTF-8 JSON parsed cleanly.".to_string()),
            Err(e) => (false, format!("Malformed JSON artifact: {e}")),
        },
        _ => match std::str::from_utf8(&bytes) {
            Ok(txt) if !txt.trim().is_empty() => {
                (true, format!("Valid non-empty text/binary artifact ({} bytes).", bytes.len()))
            }
            Ok(_) => (false, "Artifact text contains only whitespace.".to_string()),
            Err(_) => (true, format!("Non-empty binary artifact ({} bytes).", bytes.len())),
        },
    };

    ArtifactVerificationReport {
        path: path_str,
        exists: true,
        non_empty: true,
        byte_size: meta.len(),
        format: ext,
        structurally_valid: valid,
        detail,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn verifies_valid_and_corrupt_artifacts() {
        let dir = tempdir().unwrap();

        let good_pdf = dir.path().join("ok.pdf");
        fs::write(&good_pdf, b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF\n").unwrap();
        let rep_pdf = verify_generated_artifact(&good_pdf);
        assert!(rep_pdf.structurally_valid);

        let bad_docx = dir.path().join("fake.docx");
        fs::write(&bad_docx, b"not a zip archive").unwrap();
        let rep_docx = verify_generated_artifact(&bad_docx);
        assert!(!rep_docx.structurally_valid);

        let empty_md = dir.path().join("empty.md");
        fs::write(&empty_md, b"").unwrap();
        assert!(!verify_generated_artifact(&empty_md).structurally_valid);
    }
}
