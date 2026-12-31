//! Takes jobs from the API and sends the results back.

use std::{sync::mpsc, thread, time::Duration};

use anyhow::{Context, Result};
use skipper_core::{Job, LeasedReport, Outcome};

use crate::{
    fetch::Channel,
    pipeline::{self, Settings},
};

const IDLE: Duration = Duration::from_secs(10);
const HEARTBEAT: Duration = Duration::from_secs(60);

struct Api {
    agent: ureq::Agent,
    base: String,
    auth: String,
}

impl Api {
    fn from_env() -> Result<Self> {
        let base = std::env::var("API_URL").context("API_URL is not set")?;
        let token = std::env::var("WORKER_TOKEN").context("WORKER_TOKEN is not set")?;
        let config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30)));
        Ok(Self {
            agent: config.build().into(),
            base: base.trim_end_matches('/').to_owned(),
            auth: format!("Bearer {token}"),
        })
    }

    fn post(
        &self,
        path: &str,
        body: impl serde::Serialize,
    ) -> Result<ureq::http::Response<ureq::Body>> {
        let url = format!("{}/internal/{path}", self.base);
        let request = self.agent.post(&url).header("Authorization", &self.auth);
        request
            .send_json(body)
            .with_context(|| format!("POST {path}"))
    }

    fn lease(&self) -> Result<Option<(Job, Vec<Channel>)>> {
        let mut response = self.post("lease", ())?;
        if response.status() == 204 {
            return Ok(None);
        }
        Ok(Some((response.body_mut().read_json()?, self.channels()?)))
    }

    fn channels(&self) -> Result<Vec<Channel>> {
        let url = format!("{}/v1/channels", self.base);
        let mut response = self.agent.get(&url).call().context("GET channels")?;
        Ok(response.body_mut().read_json()?)
    }
}

pub fn run(settings: &Settings) -> Result<()> {
    pipeline::check(settings)?;
    clear_scratch(settings)?;
    let api = Api::from_env()?;
    loop {
        match api.lease() {
            Ok(Some((job, channels))) => {
                if !work(settings, &api, &job, &channels) {
                    let wait = settings.rest_left();
                    let minutes = wait.as_secs().div_ceil(60);
                    eprintln!("refused by every source: trying again in {minutes} minutes");
                    thread::sleep(wait);
                }
            }
            Ok(None) => thread::sleep(IDLE),
            Err(e) => {
                eprintln!("asking for work: {e:#}");
                thread::sleep(IDLE);
            }
        }
    }
}

/// Returns false if every source refused the worker itself.
fn work(settings: &Settings, api: &Api, job: &Job, channels: &[Channel]) -> bool {
    match job.look_ms {
        Some(at) => eprintln!("{}: looking again before {}s", job.video_id, at / 1000),
        None => eprintln!("{}: started", job.video_id),
    }
    let (done, stopped) = mpsc::channel::<()>();
    let report = thread::scope(|scope| {
        scope.spawn(move || {
            while stopped.recv_timeout(HEARTBEAT) == Err(mpsc::RecvTimeoutError::Timeout) {
                let path = format!("analyses/{}/heartbeat", job.analysis_id);
                if let Err(e) = api.post(&path, &job.lease_token) {
                    eprintln!("{}: heartbeat: {e:#}", job.video_id);
                }
            }
        });
        let report = pipeline::analyse(settings, &job.video_id, channels, job.look_ms);
        drop(done);
        report
    });

    let allowed = report.outcome != Outcome::Blocked;
    let status = serde_json::to_value(&report.outcome).unwrap_or_default();
    eprintln!(
        "{}: {} {}",
        job.video_id,
        status["status"],
        status["error"].as_str().unwrap_or("")
    );
    let body = LeasedReport {
        lease_token: job.lease_token.clone(),
        report,
    };
    // The lease runs out and the job is retried if none of these get through.
    for attempt in 1..=5 {
        match api.post(&format!("analyses/{}/result", job.analysis_id), &body) {
            Ok(_) => break,
            Err(e) => eprintln!("{}: sending result ({attempt}/5): {e:#}", job.video_id),
        }
        thread::sleep(Duration::from_secs(5 * attempt));
    }
    allowed
}

/// Removes media left behind if the previous run was killed.
fn clear_scratch(settings: &Settings) -> Result<()> {
    for entry in std::fs::read_dir(&settings.scratch).context("opening the scratch directory")? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with("video-") {
            std::fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}
