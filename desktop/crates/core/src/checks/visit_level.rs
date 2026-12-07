//! An optional, model-judged question about high office-visit levels.
//!
//! For each verified high-level office visit (levels 4 and 5), the model sees
//! the visit and the other services billed that day and says whether a
//! patient might reasonably ask why that level was chosen. The model's reason
//! is filtered for accusatory language. These findings carry no dollar amount.

use std::collections::BTreeMap;

use serde_json::json;

use super::verified_of;
use crate::backend::{ModelBackend, ModelError, ModelRequest, Usage};
use crate::dates::parse_date;
use crate::model::{Case, Finding, Record, RecordKind, Severity};
use crate::reference::{em_level, lookup};

pub const RULE: &str = "visit_level_question";

/// Words that must never reach a finding: the app raises questions, it does not accuse.
const BANNED: &[&str] = &[
    "fraud",
    "upcod",
    "overbill",
    "overcharg",
    "illegal",
    "scam",
    "abuse",
    "inflat",
    "improper",
    "unjustified",
    "excessive",
    "deliberate",
    "intentional",
    "cheat",
    "steal",
];

const NEUTRAL_REASON: &str = "The other services listed for that day look routine.";

/// The model's reason if it is short and neutral, else a neutral stand-in.
pub fn safe_reason(reason: &str) -> String {
    let r = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = r.to_lowercase();
    if r.is_empty() || r.len() > 300 || BANNED.iter().any(|b| lower.contains(b)) {
        return NEUTRAL_REASON.into();
    }
    let mut r = r;
    if !r.ends_with('.') {
        r.push('.');
    }
    r
}

fn describe(r: &Record) -> String {
    let l = r.line().expect("bill line");
    let code = l.code.clone().unwrap_or_default();
    let what = l
        .description
        .clone()
        .or_else(|| lookup(&code).map(|c| c.description.clone()))
        .unwrap_or_default();
    format!("{code} {what}").trim().to_string()
}

fn request(visit: &Record, others: &[&Record]) -> ModelRequest {
    let level = visit
        .line()
        .and_then(|l| l.code.as_deref())
        .and_then(em_level)
        .unwrap_or(0);
    let others = if others.is_empty() {
        "(no other services)".to_string()
    } else {
        others
            .iter()
            .map(|r| format!("- {}", describe(r)))
            .collect::<Vec<_>>()
            .join("\n")
    };
    ModelRequest {
        task: "visit_level".into(),
        system: "You help patients decide which questions to ask about a medical bill. You are \
                 careful and neutral and never accuse anyone. Answer only with JSON that matches the schema."
            .into(),
        prompt: format!(
            "A bill lists an office visit billed at level {level} of 5: {}.\n\
             Other services billed the same day:\n{others}\n\n\
             Using only what is listed, would a patient reasonably ask the provider to explain why \
             this visit level was chosen? Answer worth_asking true only if the listed services look \
             routine for a lower-level visit. Give a one-sentence neutral reason that describes the \
             listed services, without guessing about the provider's intent.",
            describe(visit)
        ),
        schema: json!({
            "type": "object",
            "properties": {"worth_asking": {"type": "boolean"}, "reason": {"type": "string"}},
            "required": ["worth_asking", "reason"]
        }),
    }
}

/// Run the visit-level question for every verified level 4–5 office visit.
pub fn visit_level_findings(
    case: &Case,
    backend: &dyn ModelBackend,
) -> Result<(Vec<Finding>, Usage), ModelError> {
    let lines = verified_of(case, RecordKind::BillLine);
    let mut by_day: BTreeMap<(String, Option<chrono::NaiveDate>), Vec<&Record>> = BTreeMap::new();
    for r in &lines {
        let day = r
            .line()
            .and_then(|l| l.date.as_deref())
            .and_then(parse_date);
        by_day
            .entry((r.doc_id().to_string(), day))
            .or_default()
            .push(r);
    }
    let mut findings = vec![];
    let mut usage = Usage::default();
    for day_lines in by_day.values() {
        for visit in day_lines {
            let code = visit
                .line()
                .and_then(|l| l.code.clone())
                .unwrap_or_default();
            if em_level(&code).is_none_or(|lvl| lvl < 4) {
                continue;
            }
            let others: Vec<&Record> = day_lines
                .iter()
                .filter(|r| r.id != visit.id)
                .copied()
                .collect();
            let reply = backend.complete_json(&request(visit, &others))?;
            usage += reply.usage;
            if reply.json.get("worth_asking").and_then(|v| v.as_bool()) != Some(true) {
                continue;
            }
            let reason = safe_reason(
                reply
                    .json
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default(),
            );
            let date = visit
                .line()
                .and_then(|l| l.date.clone())
                .unwrap_or_default();
            findings.push(Finding {
                rule: RULE.into(),
                title: format!("Visit level {code} may be worth asking about"),
                severity: Severity::Low,
                explanation: format!(
                    "The bill lists {code}, a high-level office visit, on {date}. {reason} It may be \
                     worth asking the provider which parts of the visit supported this level. \
                     (This is a model's judgment, not a calculation.)"
                ),
                dollar_impact: None,
                evidence: vec![visit.id.clone()],
            });
        }
    }
    Ok((findings, usage))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::ModelReply;
    use crate::checks::testkit::*;
    use std::sync::Mutex;

    struct Judge {
        answer: serde_json::Value,
        prompts: Mutex<Vec<String>>,
    }
    impl ModelBackend for Judge {
        fn name(&self) -> String {
            "judge".into()
        }
        fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError> {
            self.prompts.lock().unwrap().push(req.prompt.clone());
            Ok(ModelReply {
                json: self.answer.clone(),
                usage: Usage {
                    calls: 1,
                    ..Default::default()
                },
            })
        }
    }

    fn judge(answer: serde_json::Value) -> Judge {
        Judge {
            answer,
            prompts: Mutex::new(vec![]),
        }
    }

    #[test]
    fn asks_only_about_high_levels_with_same_day_context() {
        let case = bill_case(
            &[
                row("10/13/2026", "99215", 1, "$310.00"),
                row("10/13/2026", "36415", 1, "$15.00"),
                row("10/14/2026", "99213", 1, "$165.00"),
                row("10/14/2026", "85025", 1, "$48.00"),
            ],
            None,
        );
        let j =
            judge(json!({"worth_asking": true, "reason": "Only a blood draw was billed that day"}));
        let (f, usage) = visit_level_findings(&case, &j).unwrap();
        assert_eq!(usage.calls, 1, "99213 is not asked about");
        let prompt = &j.prompts.lock().unwrap()[0];
        assert!(
            prompt.contains("level 5 of 5") && prompt.contains("36415"),
            "{prompt}"
        );
        assert!(!prompt.contains("85025"), "other days are not context");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].dollar_impact, None);
        assert_eq!(f[0].severity, Severity::Low);
        assert!(
            f[0].explanation
                .contains("Only a blood draw was billed that day.")
        );
        assert_eq!(f[0].evidence, vec!["bill:bill_line:0"]);
    }

    #[test]
    fn no_finding_when_model_says_no() {
        let case = bill_case(&[row("10/13/2026", "99214", 1, "$240.00")], None);
        let (f, _) =
            visit_level_findings(&case, &judge(json!({"worth_asking": false, "reason": "x"})))
                .unwrap();
        assert!(f.is_empty());
    }

    #[test]
    fn accusatory_reasons_are_replaced() {
        assert_eq!(safe_reason("This looks like upcoding"), NEUTRAL_REASON);
        assert_eq!(safe_reason("Possible FRAUD here"), NEUTRAL_REASON);
        assert_eq!(safe_reason("  "), NEUTRAL_REASON);
        assert_eq!(safe_reason(&"word ".repeat(100)), NEUTRAL_REASON);
        assert_eq!(
            safe_reason("Only a short visit was listed"),
            "Only a short visit was listed."
        );
    }
}
