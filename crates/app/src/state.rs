//! Application state and background work, independent of the UI toolkit.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use bi_core::backend::ModelBackend;
use bi_core::model::Document;
use bi_core::pipeline::{
    Investigation, Options, PipelineError, investigate_documents_with, investigate_files_with,
};

use crate::samples::Sample;

/// Something the user has added to investigate.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    File(PathBuf),
    Sample(&'static Sample),
}

impl Input {
    pub fn name(&self) -> String {
        match self {
            Input::File(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string()),
            Input::Sample(s) => format!("{} (sample)", s.title),
        }
    }
}

pub enum WorkerMsg {
    Stage(String),
    Finished(Result<Investigation, String>),
    Models(Result<Vec<String>, String>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModelStatus {
    Unknown,
    Checking,
    Ready(Vec<String>),
    Unavailable(String),
}

pub enum Job {
    Idle,
    Running {
        stage: String,
        cancel: Arc<AtomicBool>,
    },
}

pub struct AppState {
    pub inputs: Vec<Input>,
    pub job: Job,
    pub result: Option<Result<Investigation, String>>,
    pub models: ModelStatus,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
}

impl Default for AppState {
    fn default() -> Self {
        let (tx, rx) = channel();
        AppState {
            inputs: vec![],
            job: Job::Idle,
            result: None,
            models: ModelStatus::Unknown,
            tx,
            rx,
        }
    }
}

/// File types the app reads.
pub const EXTENSIONS: &[&str] = &["pdf", "txt", "png", "jpg", "jpeg", "tif", "tiff"];

impl AppState {
    pub fn is_running(&self) -> bool {
        matches!(self.job, Job::Running { .. })
    }

    /// Add files, skipping duplicates and unsupported types. Returns names refused.
    pub fn add_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> Vec<String> {
        let mut refused = vec![];
        for p in paths {
            let ok = p
                .extension()
                .map(|e| EXTENSIONS.contains(&e.to_string_lossy().to_ascii_lowercase().as_str()))
                .unwrap_or(false);
            if !ok {
                refused.push(Input::File(p).name());
                continue;
            }
            let input = Input::File(p);
            if !self.inputs.contains(&input) {
                self.inputs.push(input);
            }
        }
        refused
    }

    /// Replace the inputs with a bundled sample.
    pub fn load_sample(&mut self, sample: &'static Sample) {
        self.inputs = vec![Input::Sample(sample)];
        self.result = None;
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.inputs.len() && !self.is_running() {
            self.inputs.remove(index);
        }
    }

    pub fn clear(&mut self) {
        if !self.is_running() {
            self.inputs.clear();
            self.result = None;
        }
    }

    /// Show results saved earlier with "Export JSON…".
    pub fn open_saved(&mut self, path: &std::path::Path) -> Result<(), String> {
        if self.is_running() {
            return Err("an investigation is running".into());
        }
        let bytes =
            std::fs::read(path).map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
        let inv: Investigation = serde_json::from_slice(&bytes)
            .map_err(|_| format!("{} isn't a saved investigation", path.display()))?;
        self.result = Some(Ok(inv));
        Ok(())
    }

    pub fn can_start(&self) -> bool {
        !self.inputs.is_empty() && !self.is_running()
    }

    /// Start investigating the inputs on a background thread. `wake` is called
    /// whenever there is news for the UI.
    pub fn start(
        &mut self,
        backend: Arc<dyn ModelBackend>,
        options: Options,
        wake: impl Fn() + Send + 'static,
    ) {
        if !self.can_start() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.job = Job::Running {
            stage: "Starting…".into(),
            cancel: Arc::clone(&cancel),
        };
        self.result = None;
        let inputs = self.inputs.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let mut on_stage = |s: bi_core::pipeline::Stage| {
                let _ = tx.send(WorkerMsg::Stage(s.to_string()));
                wake();
            };
            let result = run(&inputs, backend.as_ref(), &options, &mut on_stage, &cancel)
                .map_err(|e| e.to_string());
            let _ = tx.send(WorkerMsg::Finished(result));
            wake();
        });
    }

    pub fn cancel(&self) {
        if let Job::Running { cancel, .. } = &self.job {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Ask the Ollama server which models it has, in the background.
    pub fn refresh_models(
        &mut self,
        lister: fn(&str) -> Result<Vec<String>, bi_core::backend::ModelError>,
        base_url: String,
        wake: impl Fn() + Send + 'static,
    ) {
        self.models = ModelStatus::Checking;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let r = lister(&base_url).map_err(|e| e.to_string());
            let _ = tx.send(WorkerMsg::Models(r));
            wake();
        });
    }

    /// Apply messages from background threads. Call once per frame.
    pub fn poll(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::Stage(s) => {
                    if let Job::Running { stage, .. } = &mut self.job {
                        *stage = s;
                    }
                }
                WorkerMsg::Finished(r) => {
                    self.job = Job::Idle;
                    self.result = Some(r);
                }
                WorkerMsg::Models(r) => {
                    self.models = match r {
                        Ok(m) => ModelStatus::Ready(m),
                        Err(e) => ModelStatus::Unavailable(e),
                    };
                }
            }
        }
    }
}

fn run(
    inputs: &[Input],
    backend: &dyn ModelBackend,
    options: &Options,
    on_stage: &mut dyn FnMut(bi_core::pipeline::Stage),
    cancel: &AtomicBool,
) -> Result<Investigation, PipelineError> {
    let samples: Vec<Document> = inputs
        .iter()
        .filter_map(|i| match i {
            Input::Sample(s) => Some(s.documents()),
            Input::File(_) => None,
        })
        .flatten()
        .collect();
    if samples.is_empty() {
        let paths: Vec<PathBuf> = inputs
            .iter()
            .filter_map(|i| match i {
                Input::File(p) => Some(p.clone()),
                Input::Sample(_) => None,
            })
            .collect();
        investigate_files_with(&paths, backend, options, on_stage, cancel)
    } else {
        investigate_documents_with(samples, backend, options, on_stage, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::{SAMPLES, SampleReader};
    use std::time::{Duration, Instant};

    fn wait(state: &mut AppState) {
        let start = Instant::now();
        while state.is_running() {
            state.poll();
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "job did not finish"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn add_files_filters_types_and_duplicates() {
        let mut s = AppState::default();
        let refused = s.add_files(["a.pdf", "b.TXT", "a.pdf", "c.docx"].map(PathBuf::from));
        assert_eq!(refused, vec!["c.docx"]);
        assert_eq!(s.inputs.len(), 2);
        s.remove(0);
        assert_eq!(s.inputs, vec![Input::File("b.TXT".into())]);
        assert!(s.can_start());
        s.clear();
        assert!(!s.can_start());
    }

    #[test]
    fn sample_runs_to_findings_in_background() {
        let mut s = AppState::default();
        s.load_sample(&SAMPLES[0]);
        s.start(Arc::new(SampleReader), Options::default(), || {});
        assert!(s.is_running());
        assert!(!s.can_start(), "no second run while one is going");
        wait(&mut s);
        let inv = s.result.as_ref().unwrap().as_ref().unwrap();
        assert!(!inv.case.findings.is_empty());
    }

    #[test]
    fn saved_results_reopen() {
        let mut s = AppState::default();
        s.load_sample(&SAMPLES[0]);
        s.start(Arc::new(SampleReader), Options::default(), || {});
        wait(&mut s);
        let inv = s.result.clone().unwrap().unwrap();
        let dir = std::env::temp_dir().join(format!("bi-saved-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("saved.json");
        std::fs::write(&path, bi_core::report::to_json(&inv)).unwrap();
        let mut fresh = AppState::default();
        fresh.open_saved(&path).unwrap();
        assert_eq!(fresh.result, Some(Ok(inv)));
        std::fs::write(&path, "{\"not\": \"it\"}").unwrap();
        assert!(
            fresh
                .open_saved(&path)
                .unwrap_err()
                .contains("isn't a saved investigation")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_file_reports_an_error() {
        let mut s = AppState::default();
        s.add_files([PathBuf::from("/definitely/missing/bill.pdf")]);
        s.start(Arc::new(SampleReader), Options::default(), || {});
        wait(&mut s);
        let err = s.result.as_ref().unwrap().as_ref().unwrap_err();
        assert!(err.contains("bill.pdf"), "{err}");
    }

    #[test]
    fn cancel_ends_the_job() {
        let mut s = AppState::default();
        s.load_sample(&SAMPLES[0]);
        s.start(Arc::new(SampleReader), Options::default(), || {});
        s.cancel();
        wait(&mut s);
        // Either it finished before the flag was seen, or it was cancelled.
        match s.result.as_ref().unwrap() {
            Ok(_) => {}
            Err(e) => assert_eq!(e, "cancelled"),
        }
    }
}
