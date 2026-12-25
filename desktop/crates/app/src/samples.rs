//! Bundled synthetic samples, and a reader that understands only their fixed
//! layout so the app can be tried without a model installed.
//!
//! All names, accounts and amounts in the samples are made up.

use bi_core::ingest::text_pages;
use bi_core::model::{DocKind, Document, Page};

#[derive(Debug, PartialEq)]
pub struct Sample {
    pub title: &'static str,
    pub description: &'static str,
    pub files: &'static [(&'static str, &'static str)],
}

pub static SAMPLES: [Sample; 5] = [
    Sample {
        title: "Duplicate lab charge",
        description: "A clinic statement that lists the same blood test twice.",
        files: &[(
            "duplicate-lab-bill.txt",
            include_str!("../../../samples/duplicate-lab-bill.txt"),
        )],
    },
    Sample {
        title: "Bill and EOB disagree",
        description: "A bill asking for more than the insurer's EOB says you owe, with a service the EOB never mentions.",
        files: &[
            (
                "bill-vs-eob-bill.txt",
                include_str!("../../../samples/bill-vs-eob-bill.txt"),
            ),
            (
                "bill-vs-eob-eob.txt",
                include_str!("../../../samples/bill-vs-eob-eob.txt"),
            ),
        ],
    },
    Sample {
        title: "Too many units, wrong total",
        description: "An urgent-care bill with an unusual number of injection units and a total that doesn't add up.",
        files: &[(
            "units-and-totals-bill.txt",
            include_str!("../../../samples/units-and-totals-bill.txt"),
        )],
    },
    Sample {
        title: "Clean statement",
        description: "A bill where everything adds up. Expect no questions.",
        files: &[(
            "clean-bill.txt",
            include_str!("../../../samples/clean-bill.txt"),
        )],
    },
    Sample {
        title: "Lab panel and its parts",
        description: "A lab bill that charges for a panel and again for two tests that are in it.",
        files: &[(
            "panel-and-parts-bill.txt",
            include_str!("../../../samples/panel-and-parts-bill.txt"),
        )],
    },
];

impl Sample {
    pub fn documents(&self) -> Vec<Document> {
        self.files
            .iter()
            .enumerate()
            .map(|(i, (name, text))| Document {
                unread_pages: vec![],
                id: format!("doc{}", i + 1),
                name: (*name).into(),
                kind: DocKind::Unrecognized,
                pages: text_pages(text)
                    .into_iter()
                    .enumerate()
                    .map(|(n, text)| Page {
                        number: n as u32 + 1,
                        text,
                    })
                    .collect(),
            })
            .collect()
    }
}

pub use bi_core::sample_reader::SampleReader;

#[cfg(test)]
mod tests {
    use super::*;
    use bi_core::pipeline::investigate_documents;
    use std::sync::atomic::AtomicBool;

    fn rules(sample: &Sample) -> Vec<String> {
        let inv = investigate_documents(
            sample.documents(),
            &SampleReader,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .expect("sample runs");
        assert_eq!(
            inv.case.unverified_count(),
            0,
            "every sample record verifies: {:#?}",
            inv.case.records
        );
        assert!(!inv.case.records.is_empty());
        let mut r: Vec<String> = inv.case.findings.iter().map(|f| f.rule.clone()).collect();
        r.sort();
        r
    }

    #[test]
    fn duplicate_sample() {
        assert_eq!(rules(&SAMPLES[0]), vec!["duplicate_charge"]);
    }

    #[test]
    fn bill_vs_eob_sample() {
        assert_eq!(
            rules(&SAMPLES[1]),
            vec!["bill_eob_amount_mismatch", "billed_not_on_eob"]
        );
    }

    #[test]
    fn units_and_totals_sample() {
        assert_eq!(
            rules(&SAMPLES[2]),
            vec!["totals_dont_add_up", "units_outlier"]
        );
    }

    #[test]
    fn clean_sample_has_no_findings() {
        assert!(rules(&SAMPLES[3]).is_empty());
    }

    #[test]
    fn panel_sample() {
        assert_eq!(rules(&SAMPLES[4]), vec!["panel_part_billed"]);
    }

    #[test]
    fn refuses_documents_that_are_not_samples() {
        let doc = Document {
            unread_pages: vec![],
            id: "doc1".into(),
            name: "real.txt".into(),
            kind: DocKind::Unrecognized,
            pages: vec![Page {
                number: 1,
                text: "Account: 12345\nTotal charges $10.00".into(),
            }],
        };
        let err = investigate_documents(
            vec![doc],
            &SampleReader,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("only reads the bundled samples"),
            "{err}"
        );
    }
}
