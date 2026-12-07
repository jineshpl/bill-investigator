//! Turn files into documents of page text.
//!
//! Supported: plain text (pages split on form feeds), PDFs with a text layer,
//! and images through the Tesseract command-line tool when it is installed.

use std::path::Path;
use std::process::Command;

use thiserror::Error;

use crate::model::{DocKind, Document, Page};

/// Files larger than this are refused.
pub const MAX_FILE_BYTES: u64 = 40 * 1024 * 1024;
/// Documents with more pages than this are refused.
pub const MAX_PAGES: usize = 60;
/// A PDF page with fewer non-space characters than this has no usable text layer.
const MIN_PAGE_CHARS: usize = 20;

#[derive(Debug, Error)]
pub enum IngestError {
    #[error("could not read {name}: {source}")]
    Io {
        name: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{name} is larger than {} MB", MAX_FILE_BYTES / 1024 / 1024)]
    TooLarge { name: String },
    #[error("{name} has {pages} pages; the limit is {MAX_PAGES}")]
    TooManyPages { name: String, pages: usize },
    #[error("{name} is not a file type this app reads (use .txt, .pdf, .png or .jpg)")]
    Unsupported { name: String },
    #[error("{name} could not be opened as a PDF: {reason}")]
    BadPdf { name: String, reason: String },
    #[error(
        "{name} has no text layer (it may be a scan). Save the pages as images to read them with OCR"
    )]
    NoText { name: String },
    #[error("{name} is empty")]
    Empty { name: String },
    #[error(
        "reading images needs Tesseract OCR, which was not found. Install it (e.g. `apt install tesseract-ocr` or `brew install tesseract`)"
    )]
    OcrUnavailable,
    #[error("OCR failed on {name}: {reason}")]
    OcrFailed { name: String, reason: String },
}

/// Read a file into a [`Document`] with id `id`. The kind is set later by the classifier.
pub fn load_document(path: &Path, id: &str) -> Result<Document, IngestError> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let io = |source| IngestError::Io {
        name: name.clone(),
        source,
    };
    let size = std::fs::metadata(path).map_err(io)?.len();
    if size > MAX_FILE_BYTES {
        return Err(IngestError::TooLarge { name });
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let texts = match ext.as_str() {
        "txt" | "text" => text_pages(&std::fs::read_to_string(path).map_err(io)?),
        "pdf" => pdf_pages(&std::fs::read(path).map_err(io)?, &name)?,
        "png" | "jpg" | "jpeg" | "tif" | "tiff" => vec![ocr_image(path, &name)?],
        _ => return Err(IngestError::Unsupported { name }),
    };
    document_from_pages(id, name, texts)
}

/// Build a document from in-memory text (one string per page).
pub fn document_from_pages(
    id: &str,
    name: String,
    texts: Vec<String>,
) -> Result<Document, IngestError> {
    if texts.len() > MAX_PAGES {
        return Err(IngestError::TooManyPages {
            name,
            pages: texts.len(),
        });
    }
    if texts.iter().all(|t| t.trim().is_empty()) {
        return Err(IngestError::Empty { name });
    }
    Ok(Document {
        unread_pages: vec![],
        id: id.into(),
        name,
        kind: DocKind::Unrecognized,
        pages: texts
            .into_iter()
            .enumerate()
            .map(|(i, text)| Page {
                number: i as u32 + 1,
                text,
            })
            .collect(),
    })
}

/// Split plain text into pages on form-feed characters.
pub fn text_pages(text: &str) -> Vec<String> {
    text.split('\x0c')
        .map(|p| p.replace("\r\n", "\n"))
        .collect()
}

fn pdf_pages(bytes: &[u8], name: &str) -> Result<Vec<String>, IngestError> {
    let pages =
        pdf_extract::extract_text_from_mem_by_pages(bytes).map_err(|e| IngestError::BadPdf {
            name: name.into(),
            reason: e.to_string(),
        })?;
    if pages.is_empty() {
        return Err(IngestError::Empty { name: name.into() });
    }
    let has_text = |p: &String| p.chars().filter(|c| !c.is_whitespace()).count() >= MIN_PAGE_CHARS;
    if !pages.iter().any(has_text) {
        return Err(IngestError::NoText { name: name.into() });
    }
    Ok(pages)
}

fn ocr_image(path: &Path, name: &str) -> Result<String, IngestError> {
    let out = Command::new("tesseract")
        .arg(path)
        .arg("stdout")
        .args(["--psm", "6"])
        .output()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => IngestError::OcrUnavailable,
            _ => IngestError::OcrFailed {
                name: name.into(),
                reason: e.to_string(),
            },
        })?;
    if !out.status.success() {
        return Err(IngestError::OcrFailed {
            name: name.into(),
            reason: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdfgen::text_pdf;
    use std::io::Write;

    fn write(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = dir.path().join(name);
        std::fs::File::create(&p).unwrap().write_all(bytes).unwrap();
        p
    }

    #[test]
    fn text_file_pages_split_on_form_feed() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(&dir, "bill.TXT", b"page one\r\nline\x0cpage two");
        let d = load_document(&p, "d1").unwrap();
        assert_eq!(d.id, "d1");
        assert_eq!(d.name, "bill.TXT");
        assert_eq!(d.kind, DocKind::Unrecognized);
        assert_eq!(d.pages.len(), 2);
        assert_eq!(d.pages[0].text, "page one\nline");
        assert_eq!(d.pages[1].number, 2);
    }

    #[test]
    fn pdf_text_layer_is_read_per_page() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = text_pdf(&[
            "CITY CLINIC STATEMENT\n10/13/2026  99213  Office visit  1  $165.00",
            "Total charges $165.00  Balance due $165.00",
        ]);
        let p = write(&dir, "bill.pdf", &pdf);
        let d = load_document(&p, "d").unwrap();
        assert_eq!(d.pages.len(), 2);
        let norm = crate::verify::normalize(&d.pages[0].text);
        assert!(norm.contains("99213"), "{norm:?}");
        assert!(norm.contains("$165.00"), "{norm:?}");
        assert!(crate::verify::normalize(&d.pages[1].text).contains("Balance due $165.00"));
    }

    #[test]
    fn pdf_without_text_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(&dir, "scan.pdf", &text_pdf(&["", ""]));
        assert!(matches!(
            load_document(&p, "d"),
            Err(IngestError::NoText { .. }) | Err(IngestError::Empty { .. })
        ));
    }

    #[test]
    fn junk_pdf_unsupported_and_empty_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let junk = write(&dir, "junk.pdf", b"not a pdf at all");
        assert!(matches!(
            load_document(&junk, "d"),
            Err(IngestError::BadPdf { .. })
        ));
        let doc = write(&dir, "notes.docx", b"PK");
        assert!(matches!(
            load_document(&doc, "d"),
            Err(IngestError::Unsupported { .. })
        ));
        let empty = write(&dir, "empty.txt", b"  \n ");
        assert!(matches!(
            load_document(&empty, "d"),
            Err(IngestError::Empty { .. })
        ));
        let missing = dir.path().join("missing.txt");
        assert!(matches!(
            load_document(&missing, "d"),
            Err(IngestError::Io { .. })
        ));
    }

    #[test]
    fn too_many_pages_are_refused() {
        let pages = vec!["x".to_string(); MAX_PAGES + 1];
        assert!(matches!(
            document_from_pages("d", "big".into(), pages),
            Err(IngestError::TooManyPages { .. })
        ));
    }

    #[test]
    fn errors_read_as_plain_sentences() {
        let e = IngestError::Unsupported {
            name: "a.docx".into(),
        };
        assert_eq!(
            e.to_string(),
            "a.docx is not a file type this app reads (use .txt, .pdf, .png or .jpg)"
        );
    }
}
