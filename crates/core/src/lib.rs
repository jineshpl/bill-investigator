//! Core of Bill Investigator: domain model, grounding verifier, checks and pipeline.

pub mod backend;
pub mod checks;
pub mod dates;
pub mod extract;
pub mod ingest;
pub mod letter;
pub mod model;
pub mod money;
#[cfg(any(test, feature = "pdfgen"))]
pub mod pdfgen;
pub mod pipeline;
pub mod reference;
pub mod report;
pub mod sample_reader;
pub mod verify;
