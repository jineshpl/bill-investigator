//! Model backends for Bill Investigator: a local Ollama server, and a
//! record/replay cache so tests and demos run without a model.

pub mod cache;
pub mod ollama;
pub mod openai;

#[cfg(test)]
mod testserver;

pub use cache::{CacheMode, CachingBackend};
pub use ollama::{OllamaBackend, OllamaConfig, list_models};
pub use openai::{OpenAiBackend, OpenAiConfig, list_openai_models};

#[cfg(test)]
mod e2e {
    //! The whole pipeline over HTTP: a PDF bill, the Ollama backend talking to
    //! an in-process server that answers like a model, and the resulting findings.

    use std::sync::atomic::AtomicBool;

    use bi_core::pdfgen::text_pdf;
    use bi_core::pipeline::investigate_files;
    use serde_json::json;

    use crate::testserver::TestServer;
    use crate::{OllamaBackend, OllamaConfig};

    fn reply(content: serde_json::Value) -> (u16, String) {
        (200, json!({"message": {"content": content.to_string()}, "prompt_eval_count": 50, "eval_count": 20}).to_string())
    }

    #[test]
    fn pdf_bill_through_ollama_backend_to_findings() {
        let page = "NORTH CLINIC (fictional) PATIENT STATEMENT\n\
                    10/13/2026  85025  Complete blood count  1  $48.00\n\
                    10/13/2026  85025  Complete blood count  1  $48.00\n\
                    Total charges $96.00  Balance due $96.00";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bill.pdf");
        std::fs::write(&path, text_pdf(&[page])).unwrap();

        // The model quotes the row as it sees it in the extracted page text.
        let doc = bi_core::ingest::load_document(&path, "x").unwrap();
        let text = &doc.pages[0].text;
        let row = text
            .lines()
            .find(|l| l.contains("85025"))
            .unwrap()
            .trim()
            .to_string();
        let totals = text
            .lines()
            .find(|l| l.contains("Total charges"))
            .unwrap()
            .trim()
            .to_string();
        let line = json!({"source_text": row, "date": "10/13/2026", "code": "85025", "modifiers": [],
                          "units": 1, "charge": "$48.00"});
        let server = TestServer::start(vec![
            reply(json!({"kind": "bill"})),
            reply(json!({"lines": [line.clone(), line], "is_itemized": true,
                         "header": {"source_text": totals, "total_charges": "$96.00", "balance_due": "$96.00"}})),
        ]);
        let backend = OllamaBackend::new(OllamaConfig {
            base_url: server.url(),
            model: "m".into(),
            ..Default::default()
        });
        let inv =
            investigate_files(&[path], &backend, &mut |_| {}, &AtomicBool::new(false)).unwrap();

        assert_eq!(inv.case.unverified_count(), 0, "{:#?}", inv.case.records);
        let rules: Vec<&str> = inv.case.findings.iter().map(|f| f.rule.as_str()).collect();
        assert_eq!(rules, vec!["duplicate_charge"]);
        assert_eq!(inv.usage.calls, 2);
        assert_eq!(inv.backend, "Ollama · m");
        let sent: serde_json::Value = serde_json::from_str(&server.requests()[1].body).unwrap();
        assert!(
            sent["messages"][1]["content"]
                .as_str()
                .unwrap()
                .contains("85025"),
            "page text is in the prompt"
        );
    }
}
