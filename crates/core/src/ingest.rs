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
        "{name} has no text layer (it may be a scan). Reading scanned PDFs needs poppler's pdftoppm and Tesseract OCR (e.g. `apt install poppler-utils tesseract-ocr` or `brew install poppler tesseract`)"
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
        "pdf" => {
            let mut pages = pdf_pages(&std::fs::read(path).map_err(io)?, &name)?;
            ocr_blank_pdf_pages(path, &name, &mut pages)?;
            pages
        }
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
    Ok(pages)
}

fn has_text(page: &str) -> bool {
    page.chars().filter(|c| !c.is_whitespace()).count() >= MIN_PAGE_CHARS
}

/// OCR the pages of a PDF that have no text layer, when pdftoppm and
/// Tesseract are installed. Without them, a PDF with no text at all is
/// refused with install instructions, and a partly scanned PDF keeps its
/// blank pages (which then read as empty).
fn ocr_blank_pdf_pages(path: &Path, name: &str, pages: &mut [String]) -> Result<(), IngestError> {
    let blank: Vec<usize> = (0..pages.len()).filter(|&i| !has_text(&pages[i])).collect();
    if blank.is_empty() {
        return Ok(());
    }
    let all_blank = blank.len() == pages.len();
    for i in blank {
        match ocr_pdf_page(path, name, i as u32 + 1) {
            Ok(text) => pages[i] = text,
            Err(IngestError::OcrUnavailable) if all_blank => {
                return Err(IngestError::NoText { name: name.into() });
            }
            Err(IngestError::OcrUnavailable) => return Ok(()),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn ocr_pdf_page(path: &Path, name: &str, page: u32) -> Result<String, IngestError> {
    let failed = |reason: String| IngestError::OcrFailed {
        name: name.into(),
        reason,
    };
    let dir = tempfile::tempdir().map_err(|e| failed(e.to_string()))?;
    let n = page.to_string();
    let out = Command::new("pdftoppm")
        .args(["-r", "300", "-gray", "-png", "-f", &n, "-l", &n])
        .arg(path)
        .arg(dir.path().join("page"))
        .output()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => IngestError::OcrUnavailable,
            _ => failed(e.to_string()),
        })?;
    if !out.status.success() {
        return Err(failed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    // pdftoppm pads the page number to the width of the page count.
    let image = std::fs::read_dir(dir.path())
        .map_err(|e| failed(e.to_string()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "png"))
        .ok_or_else(|| failed("pdftoppm produced no image".into()))?;
    ocr_image(&image, name)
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

    fn tools_present() -> bool {
        ["pdftoppm", "tesseract", "convert"].iter().all(|t| {
            Command::new(t).arg("-v").output().is_ok()
                || Command::new(t).arg("--version").output().is_ok()
        })
    }

    #[test]
    fn scanned_pdf_is_read_with_ocr_when_tools_are_installed() {
        if !tools_present() {
            eprintln!("skipping: pdftoppm, tesseract or ImageMagick not installed");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let text = write(
            &dir,
            "text.pdf",
            &text_pdf(&["10/13/2026  99213  Office visit  1  $165.00"]),
        );
        // Rasterize, then wrap the image in a PDF: a scan with no text layer.
        let png = dir.path().join("scan");
        let ok = Command::new("pdftoppm")
            .args(["-r", "200", "-png", "-singlefile"])
            .arg(&text)
            .arg(&png)
            .status()
            .unwrap();
        assert!(ok.success());
        let scan = dir.path().join("scan.pdf");
        let made = Command::new("convert")
            .arg(dir.path().join("scan.png"))
            .arg(&scan)
            .status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("skipping: ImageMagick cannot write PDFs here");
            return;
        }
        let pages = pdf_pages(&std::fs::read(&scan).unwrap(), "scan.pdf").unwrap();
        assert!(!has_text(&pages[0]), "fixture has no text layer");
        let d = load_document(&scan, "d").unwrap();
        let t = &d.pages[0].text;
        assert!(
            t.contains("99213") && t.contains("165.00"),
            "OCR text: {t:?}"
        );
        eprintln!("OCR read: {}", t.trim());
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
