//! The egui user interface.

use bi_core::model::{Case, Finding, Severity, Verification};
use bi_core::money::format_money;
use bi_core::pipeline::Investigation;
use bi_core::report::{DISCLAIMER, summary, to_json, to_markdown};
use eframe::egui::{self, Color32, RichText};

use crate::samples::SAMPLES;
use crate::settings::{Engine, Settings};
use crate::state::{AppState, EXTENSIONS, Input, Job, ModelStatus};

const SETTINGS_KEY: &str = "settings";

/// What to do at launch, from the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Startup {
    Empty,
    /// Files to add (e.g. opened from a file manager).
    Files(Vec<std::path::PathBuf>),
    /// `--sample N`: run bundled sample N (index into SAMPLES) with the sample reader.
    Sample(usize),
}

impl Startup {
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let args: Vec<String> = args.into_iter().collect();
        match args.as_slice() {
            [] => Ok(Startup::Empty),
            [flag, n] if flag == "--sample" => n
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=SAMPLES.len()).contains(n))
                .map(|n| Startup::Sample(n - 1))
                .ok_or_else(|| format!("--sample takes a number from 1 to {}", SAMPLES.len())),
            [flag, ..] if flag.starts_with("--") => Err(usage()),
            files => Ok(Startup::Files(files.iter().map(Into::into).collect())),
        }
    }
}

pub fn usage() -> String {
    let mut s = String::from(
        "Usage: bill-investigator-desktop [FILES...]\n       bill-investigator-desktop --sample N\n\nSamples:\n",
    );
    for (i, x) in SAMPLES.iter().enumerate() {
        s.push_str(&format!("  {}  {}\n", i + 1, x.title));
    }
    s
}

pub struct BillApp {
    pub state: AppState,
    pub settings: Settings,
    show_settings: bool,
    /// Record whose evidence is shown on its page.
    viewing: Option<String>,
    notice: Option<String>,
}

impl BillApp {
    pub fn new(cc: &eframe::CreationContext<'_>, startup: Startup) -> Self {
        let settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, SETTINGS_KEY))
            .unwrap_or_default();
        let mut app = Self::with_settings(settings);
        app.apply_startup(startup, &cc.egui_ctx);
        app.check_models(&cc.egui_ctx);
        app
    }

    /// Act on command-line arguments.
    pub fn apply_startup(&mut self, startup: Startup, ctx: &egui::Context) {
        match startup {
            Startup::Empty => {}
            Startup::Files(paths) => self.add_files(paths),
            Startup::Sample(i) => {
                // A demo run: read the sample with the built-in reader, without
                // changing the saved engine.
                self.state.load_sample(&SAMPLES[i]);
                let ctx = ctx.clone();
                self.state.start(
                    std::sync::Arc::new(crate::samples::SampleReader),
                    bi_core::pipeline::Options::default(),
                    move || ctx.request_repaint(),
                );
            }
        }
    }

    pub fn with_settings(settings: Settings) -> Self {
        BillApp {
            state: AppState::default(),
            settings,
            show_settings: false,
            viewing: None,
            notice: None,
        }
    }

    fn check_models(&mut self, ctx: &egui::Context) {
        let (lister, url): (fn(&str) -> _, String) = match self.settings.engine {
            Engine::Ollama => (bi_llm::list_models, self.settings.ollama.base_url.clone()),
            Engine::OpenAiCompatible => (
                bi_llm::list_openai_models,
                self.settings.openai.base_url.clone(),
            ),
            Engine::SampleReader => return,
        };
        let ctx = ctx.clone();
        self.state
            .refresh_models(lister, url, move || ctx.request_repaint());
    }

    fn start(&mut self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        self.notice = None;
        let backend = if use_sample_reader(&self.settings, &self.state.models, &self.state.inputs) {
            self.notice = Some(
                "No model server is running, so the sample was read with the built-in sample reader."
                    .into(),
            );
            std::sync::Arc::new(crate::samples::SampleReader) as _
        } else {
            self.settings.backend()
        };
        self.state.start(backend, self.settings.options(), move || {
            ctx.request_repaint()
        });
    }

    fn add_files(&mut self, paths: Vec<std::path::PathBuf>) {
        let refused = self.state.add_files(paths);
        self.notice = (!refused.is_empty()).then(|| {
            format!(
                "Skipped {} (this app reads {})",
                refused.join(", "),
                EXTENSIONS.join(", ")
            )
        });
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Bill Investigator");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("⚙ Settings").clicked() {
                    self.show_settings = true;
                }
                let (dot, text) = status(&self.settings, &self.state.models);
                ui.label(text);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.5, dot);
            });
        });
    }

    fn documents_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("Documents");
        ui.label(
            "Add a bill, and the insurer's EOB if you have one. Everything stays on this computer.",
        );
        ui.add_space(6.0);
        let running = self.state.is_running();
        ui.add_enabled_ui(!running, |ui| {
            ui.horizontal(|ui| {
                if ui.button("➕ Add files…").clicked()
                    && let Some(paths) = rfd::FileDialog::new()
                        .add_filter("Bills and EOBs", EXTENSIONS)
                        .pick_files()
                {
                    self.add_files(paths);
                }
                if ui
                    .button("Open results…")
                    .on_hover_text("Reopen results saved with Export JSON")
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Saved results", &["json"])
                        .pick_file()
                {
                    self.notice = self.state.open_saved(&path).err();
                }
                ui.menu_button("Try a sample", |ui| {
                    for s in &SAMPLES {
                        if ui.button(s.title).on_hover_text(s.description).clicked() {
                            self.state.load_sample(s);
                            ui.close();
                        }
                    }
                });
            });
        });
        ui.label(
            RichText::new("or drop files onto this window")
                .small()
                .weak(),
        );
        ui.add_space(6.0);

        let mut remove = None;
        for (i, input) in self.state.inputs.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label("📄");
                ui.label(input.name());
                if !running && ui.small_button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.state.remove(i);
        }
        if let Some(n) = &self.notice {
            ui.colored_label(Color32::from_rgb(200, 120, 0), n);
        }
        ui.add_space(10.0);
        match &self.state.job {
            Job::Idle => {
                if ui
                    .add_enabled(
                        self.state.can_start(),
                        egui::Button::new("🔍 Investigate").min_size([140.0, 30.0].into()),
                    )
                    .clicked()
                {
                    self.start(ctx);
                }
                if !self.state.inputs.is_empty() && ui.button("Clear").clicked() {
                    self.state.clear();
                }
            }
            Job::Running { stage, .. } => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(stage.as_str());
                });
                if ui.button("Cancel").clicked() {
                    self.state.cancel();
                }
            }
        }
    }

    fn results_panel(&mut self, ui: &mut egui::Ui) {
        match &self.state.result {
            None => {
                ui.vertical_centered(|ui| {
                    ui.add_space(80.0);
                    ui.heading("Find questions worth asking about a medical bill");
                    ui.label(
                        "Add your documents on the left, or try a sample, then press Investigate.",
                    );
                    ui.add_space(8.0);
                    ui.label(RichText::new(DISCLAIMER).small().weak());
                });
            }
            Some(Err(e)) => {
                ui.add_space(20.0);
                ui.colored_label(
                    Color32::from_rgb(200, 50, 50),
                    RichText::new("Couldn't finish").heading(),
                );
                ui.label(e);
            }
            Some(Ok(inv)) => {
                if let Some(id) = results(ui, inv) {
                    self.viewing = Some(id);
                }
            }
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        let mut recheck = false;
        egui::Window::new("Settings")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label("Read documents with:");
                for e in [Engine::Ollama, Engine::OpenAiCompatible, Engine::SampleReader] {
                    if ui.radio_value(&mut self.settings.engine, e, e.label()).changed() {
                        recheck = true;
                    }
                }
                ui.separator();
                let models = match &self.state.models {
                    ModelStatus::Ready(m) => m.clone(),
                    _ => vec![],
                };
                match self.settings.engine {
                    Engine::Ollama => {
                        let c = &mut self.settings.ollama;
                        egui::Grid::new("ollama").num_columns(2).show(ui, |ui| {
                            recheck |= server_rows(ui, "Ollama address", &mut c.base_url, &mut c.model, &models);
                            ui.label("Context window");
                            ui.add(egui::DragValue::new(&mut c.num_ctx).range(2048..=131072).speed(512));
                            ui.end_row();
                            ui.label("Timeout (s)");
                            ui.add(egui::DragValue::new(&mut c.timeout_secs).range(30..=3600));
                            ui.end_row();
                        });
                    }
                    Engine::OpenAiCompatible => {
                        let c = &mut self.settings.openai;
                        egui::Grid::new("openai").num_columns(2).show(ui, |ui| {
                            recheck |= server_rows(ui, "Server address", &mut c.base_url, &mut c.model, &models);
                            ui.label("Timeout (s)");
                            ui.add(egui::DragValue::new(&mut c.timeout_secs).range(30..=3600));
                            ui.end_row();
                        });
                        ui.label(
                            RichText::new("e.g. llama.cpp: http://127.0.0.1:8080/v1 · LM Studio: http://127.0.0.1:1234/v1")
                                .small()
                                .weak(),
                        );
                    }
                    Engine::SampleReader => {
                        ui.label("Reads only the bundled samples. Choose a local model to read your own documents.");
                    }
                }
                if self.settings.uses_model() {
                    ui.checkbox(&mut self.settings.save_replies, "Remember model replies (re-runs are instant)");
                    ui.checkbox(
                        &mut self.settings.visit_level_question,
                        "Also ask the model about high office-visit levels (experimental)",
                    )
                    .on_hover_text("The model's judgment, not a calculation. Findings carry no dollar amount.");
                    let model = self.settings.model().to_string();
                    match (&self.state.models, self.settings.engine) {
                        (ModelStatus::Unavailable(e), engine) => {
                            ui.colored_label(Color32::from_rgb(200, 50, 50), e);
                            if engine == Engine::Ollama {
                                ui.label("Install Ollama from ollama.com, then run for example:");
                                ui.code(format!("ollama pull {model}"));
                            } else {
                                ui.label("Start your local server, then press ↻.");
                            }
                        }
                        (ModelStatus::Ready(m), Engine::Ollama) if !m.contains(&model) => {
                            ui.colored_label(Color32::from_rgb(220, 120, 0), "That model isn't installed. Run:");
                            ui.code(format!("ollama pull {model}"));
                        }
                        _ => {}
                    }
                }
            });
        self.show_settings = open;
        if recheck {
            self.check_models(ctx);
        }
    }
}

/// Address and model rows of a settings grid. Returns whether to re-check the server.
fn server_rows(
    ui: &mut egui::Ui,
    label: &str,
    url: &mut String,
    model: &mut String,
    models: &[String],
) -> bool {
    let mut recheck = false;
    ui.label(label);
    recheck |= ui.text_edit_singleline(url).lost_focus();
    ui.end_row();
    ui.label("Model");
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(label)
            .selected_text(model.clone())
            .show_ui(ui, |ui| {
                for m in models {
                    ui.selectable_value(model, m.clone(), m);
                }
            });
        recheck |= ui
            .button("↻")
            .on_hover_text("Refresh the list of models")
            .clicked();
    });
    ui.end_row();
    ui.label("");
    ui.text_edit_singleline(model)
        .on_hover_text("Or type a model name");
    ui.end_row();
    recheck
}

/// Whether a run should fall back to the built-in sample reader instead of
/// the configured model: only when every input is a bundled sample and the model
/// server could not be reached, so "Try a sample" works without a model.
pub fn use_sample_reader(settings: &Settings, models: &ModelStatus, inputs: &[Input]) -> bool {
    settings.engine != Engine::SampleReader
        && !inputs.is_empty()
        && inputs.iter().all(|i| matches!(i, Input::Sample(_)))
        && matches!(models, ModelStatus::Unavailable(_))
}

/// The status dot colour and text for the top bar.
pub fn status(settings: &Settings, models: &ModelStatus) -> (Color32, String) {
    let model = settings.model();
    match (settings.engine, models) {
        (Engine::SampleReader, _) => (Color32::GOLD, "Demo: sample reader".into()),
        (_, ModelStatus::Ready(m)) if m.iter().any(|x| x == model) => (
            Color32::from_rgb(40, 160, 80),
            format!("Local model: {model}"),
        ),
        // Single-model servers often report a different id; any answer means it's up.
        (Engine::OpenAiCompatible, ModelStatus::Ready(_)) => (
            Color32::from_rgb(40, 160, 80),
            "Local server connected".into(),
        ),
        (_, ModelStatus::Ready(_)) => (
            Color32::from_rgb(220, 120, 0),
            format!("{model} is not installed"),
        ),
        (_, ModelStatus::Unavailable(_)) => (
            Color32::from_rgb(200, 50, 50),
            "Model server not reachable".into(),
        ),
        _ => (Color32::GRAY, "Checking local model…".into()),
    }
}

fn severity_color(s: Severity) -> Color32 {
    match s {
        Severity::High => Color32::from_rgb(200, 60, 50),
        Severity::Medium => Color32::from_rgb(215, 130, 20),
        Severity::Low => Color32::from_rgb(90, 120, 160),
    }
}

/// Draw the results. Returns a record id if "Show on page" was clicked.
fn results(ui: &mut egui::Ui, inv: &Investigation) -> Option<String> {
    let case = &inv.case;
    let mut show = None;
    ui.horizontal(|ui| {
        ui.heading("Results");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Export JSON…").clicked() {
                save(&to_json(inv), "bill-investigation.json", "JSON", "json");
            }
            if let Some(letter) = bi_core::letter::draft_letter(case)
                && ui
                    .button("Draft letter…")
                    .on_hover_text("A letter to the billing office listing each question, with placeholders to fill in")
                    .clicked()
            {
                save(&letter, "billing-review-letter.txt", "Text", "txt");
            }
            if ui.button("Export report…").clicked() {
                save(&to_markdown(inv), "bill-investigation.md", "Markdown", "md");
            }
        });
    });
    ui.label(RichText::new(summary(case)).strong());
    ui.label(
        RichText::new(format!(
            "{} · {} document(s) · {} item(s) read",
            inv.backend,
            case.documents.len(),
            case.records.len()
        ))
        .small()
        .weak(),
    );
    for note in &inv.notes {
        ui.label(RichText::new(note).small().italics());
    }
    ui.add_space(8.0);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for f in &case.findings {
                show = show.take().or(finding_card(ui, case, f));
                ui.add_space(6.0);
            }
            documents_section(ui, case);
            ui.add_space(8.0);
            ui.label(RichText::new(DISCLAIMER).small().weak());
        });
    show
}

/// A window with the page text and the record's quoted text highlighted.
fn page_viewer(ctx: &egui::Context, case: &Case, id: &str) -> bool {
    let mut open = true;
    let Some(r) = case.record(id) else {
        return false;
    };
    let Some(doc) = case.document(r.doc_id()) else {
        return false;
    };
    let Some(page) = doc.page(r.source.page) else {
        return false;
    };
    let range = bi_core::verify::locate(&page.text, &r.source.source_text);
    egui::Window::new(format!("{} — page {}", doc.name, page.number))
        .id(egui::Id::new("page_viewer"))
        .open(&mut open)
        .default_size([720.0, 520.0])
        .show(ctx, |ui| {
            if range.is_none() {
                ui.colored_label(
                    Color32::from_rgb(215, 130, 20),
                    "The quoted text wasn't found on this page.",
                );
            }
            let font = egui::FontId::monospace(12.5);
            let color = ui.visuals().text_color();
            let plain = egui::TextFormat {
                font_id: font.clone(),
                color,
                ..Default::default()
            };
            let marked = egui::TextFormat {
                font_id: font,
                color: Color32::BLACK,
                background: Color32::from_rgb(255, 214, 90),
                ..Default::default()
            };
            let mut job = egui::text::LayoutJob::default();
            match &range {
                Some(r) => {
                    job.append(&page.text[..r.start], 0.0, plain.clone());
                    job.append(&page.text[r.clone()], 0.0, marked);
                    job.append(&page.text[r.end..], 0.0, plain);
                }
                None => job.append(&page.text, 0.0, plain),
            }
            egui::ScrollArea::both().show(ui, |ui| {
                ui.label(job);
            });
        });
    open
}

/// Draw one finding. Returns a record id if its "Show on page" was clicked.
fn finding_card(ui: &mut egui::Ui, case: &Case, f: &Finding) -> Option<String> {
    let mut show = None;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(f.severity.label())
                    .color(Color32::WHITE)
                    .background_color(severity_color(f.severity)),
            );
            ui.label(RichText::new(&f.title).strong());
            if let Some(d) = f.dollar_impact {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format_money(d)).strong());
                });
            }
        });
        ui.label(&f.explanation);
        egui::CollapsingHeader::new("Evidence")
            .id_salt(f.evidence.join(","))
            .show(ui, |ui| {
                for id in &f.evidence {
                    if let Some(r) = case.record(id) {
                        let doc = case
                            .document(r.doc_id())
                            .map_or(r.doc_id(), |d| d.name.as_str());
                        ui.label(
                            RichText::new(format!("{doc}, page {}", r.source.page))
                                .small()
                                .weak(),
                        );
                        ui.label(RichText::new(r.source.source_text.trim()).monospace());
                        if ui.small_button("Show on page").clicked() {
                            show = Some(r.id.clone());
                        }
                    }
                }
            });
    });
    show
}

fn documents_section(ui: &mut egui::Ui, case: &Case) {
    egui::CollapsingHeader::new(format!("What was read ({} items)", case.records.len())).show(
        ui,
        |ui| {
            for d in &case.documents {
                ui.label(RichText::new(format!("{} — {}", d.name, d.kind.label())).strong());
                for r in case.records.iter().filter(|r| r.doc_id() == d.id) {
                    ui.horizontal_wrapped(|ui| {
                        match &r.verification {
                            Verification::Verified => {
                                ui.label(RichText::new("✔").color(Color32::from_rgb(40, 160, 80)))
                                    .on_hover_text("Found on the page");
                            }
                            Verification::Unverified(why) => {
                                ui.label(RichText::new("⚠").color(Color32::from_rgb(215, 130, 20)))
                                    .on_hover_text(format!("Couldn't confirm: {why}"));
                            }
                            Verification::Pending => {}
                        }
                        ui.label(
                            RichText::new(r.source.source_text.trim())
                                .monospace()
                                .small(),
                        );
                    });
                }
            }
        },
    );
}

fn save(contents: &str, file_name: &str, filter: &str, ext: &str) {
    if let Some(path) = rfd::FileDialog::new()
        .set_file_name(file_name)
        .add_filter(filter, &[ext])
        .save_file()
    {
        // A failed write is rare; there is no good place to show it in a modal-free UI yet.
        let _ = std::fs::write(path, contents);
    }
}

impl eframe::App for BillApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.state.poll();
        let dropped: Vec<_> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() && !self.state.is_running() {
            self.add_files(dropped);
        }
        egui::TopBottomPanel::top("top").show(ctx, |ui| self.top_bar(ui));
        egui::SidePanel::left("docs")
            .resizable(true)
            .default_width(300.0)
            .show(ctx, |ui| self.documents_panel(ui, ctx));
        egui::CentralPanel::default().show(ctx, |ui| self.results_panel(ui));
        if let (Some(id), Some(Ok(inv))) = (self.viewing.clone(), &self.state.result)
            && !page_viewer(ctx, &inv.case, &id)
        {
            self.viewing = None;
        }
        if self.show_settings {
            self.settings_window(ctx);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, SETTINGS_KEY, &self.settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use std::time::{Duration, Instant};

    fn harness() -> Harness<'static, BillApp> {
        let settings = Settings {
            engine: Engine::SampleReader,
            ..Default::default()
        };
        Harness::builder()
            .with_size([1100.0, 800.0])
            .build_eframe(move |_cc| BillApp::with_settings(settings))
    }

    fn run_until_idle(h: &mut Harness<'static, BillApp>) {
        let start = Instant::now();
        loop {
            h.run_steps(2);
            if !h.state().state.is_running() {
                h.run_steps(2);
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "job did not finish"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn samples_fall_back_to_the_sample_reader_without_a_model_server() {
        let s = Settings::default();
        let down = ModelStatus::Unavailable("refused".into());
        let up = ModelStatus::Ready(vec!["m".into()]);
        let sample = vec![Input::Sample(&SAMPLES[0])];
        let file = vec![Input::File("bill.pdf".into())];
        assert!(use_sample_reader(&s, &down, &sample));
        assert!(!use_sample_reader(&s, &up, &sample));
        assert!(!use_sample_reader(&s, &down, &file));
        assert!(!use_sample_reader(&s, &down, &[]));
        // Already the sample reader: no fallback (and no notice) needed.
        let demo = Settings {
            engine: Engine::SampleReader,
            ..Default::default()
        };
        assert!(!use_sample_reader(&demo, &down, &sample));
    }

    #[test]
    fn status_text_per_engine() {
        let mut s = Settings::default();
        s.ollama.model = "m".into();
        let ready = |v: &[&str]| ModelStatus::Ready(v.iter().map(|x| x.to_string()).collect());
        assert_eq!(status(&s, &ready(&["m"])).1, "Local model: m");
        assert_eq!(status(&s, &ready(&["x"])).1, "m is not installed");
        assert_eq!(
            status(&s, &ModelStatus::Unavailable("e".into())).1,
            "Model server not reachable"
        );
        s.engine = Engine::OpenAiCompatible;
        assert_eq!(
            status(&s, &ready(&["whatever.gguf"])).1,
            "Local server connected"
        );
        s.engine = Engine::SampleReader;
        assert_eq!(status(&s, &ModelStatus::Unknown).1, "Demo: sample reader");
    }

    #[test]
    fn command_line_arguments() {
        let parse = |a: &[&str]| Startup::from_args(a.iter().map(|s| s.to_string()));
        assert_eq!(parse(&[]), Ok(Startup::Empty));
        assert_eq!(parse(&["--sample", "2"]), Ok(Startup::Sample(1)));
        assert!(parse(&["--sample", "9"]).is_err());
        assert!(parse(&["--help"]).unwrap_err().contains("Usage"));
        assert_eq!(
            parse(&["a.pdf", "b.pdf"]),
            Ok(Startup::Files(vec!["a.pdf".into(), "b.pdf".into()]))
        );
    }

    #[test]
    fn sample_flag_runs_the_sample_at_startup() {
        let mut h = Harness::builder()
            .with_size([1100.0, 800.0])
            .build_eframe(|cc| {
                let mut app = BillApp::with_settings(Settings::default());
                app.apply_startup(Startup::Sample(0), &cc.egui_ctx);
                app
            });
        run_until_idle(&mut h);
        h.get_by_label("Charge for 85025 appears 2 times");
    }

    #[test]
    fn settings_switch_engines() {
        let mut h = harness();
        h.run_steps(2);
        h.get_by_label("⚙ Settings").click();
        h.run_steps(2);
        h.get_by_label_contains("Reads only the bundled samples");
        h.get_by_label(Engine::OpenAiCompatible.label()).click();
        h.run_steps(3);
        h.get_by_label("Server address");
        assert_eq!(h.state().settings.engine, Engine::OpenAiCompatible);
        h.get_by_label(Engine::Ollama.label()).click();
        h.run_steps(3);
        h.get_by_label("Ollama address");
        h.get_by_label("Context window");
    }

    #[test]
    fn empty_state_invites_a_sample() {
        let mut h = harness();
        h.run_steps(2);
        h.get_by_label("Find questions worth asking about a medical bill");
        h.get_by_label("Demo: sample reader");
        assert!(h.query_by_label("🔍 Investigate").is_some());
    }

    #[test]
    fn sample_investigation_shows_findings_with_evidence() {
        let mut h = harness();
        h.run_steps(2);
        h.state_mut().state.load_sample(&SAMPLES[1]);
        h.run_steps(2);
        h.get_by_label("🔍 Investigate").click();
        run_until_idle(&mut h);
        h.get_by_label_contains("2 questions worth asking");
        h.get_by_label("Balance due is higher than the EOB patient responsibility");
        h.get_by_label("Billed line 36415 not found on the EOB");
        h.get_by_label("$90.00");
        h.get_by_label("Draft letter…");
        h.get_all_by_label("Evidence").next().unwrap().click();
        h.run_steps(3);
        h.get_by_label_contains("Total charges $435.00");
        h.get_all_by_label("Show on page").next().unwrap().click();
        h.run_steps(3);
        h.get_by_label_contains("bill-vs-eob-bill.txt — page 1");
        h.get_by_label_contains("LAKESIDE MEDICAL GROUP");
    }

    #[test]
    fn sample_reader_refuses_real_files_with_a_clear_message() {
        let dir = std::env::temp_dir().join("bi-desktop-ui-test");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("my-bill.txt");
        std::fs::write(&p, "Account: 998877\nTotal charges $10.00").unwrap();
        let mut h = harness();
        h.state_mut().state.add_files([p]);
        h.run_steps(2);
        h.get_by_label("🔍 Investigate").click();
        run_until_idle(&mut h);
        h.get_by_label("Couldn't finish");
        h.get_by_label_contains("only reads the bundled samples");
    }
}
