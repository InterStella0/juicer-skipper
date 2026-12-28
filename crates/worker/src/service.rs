//! Takes jobs from the API, and reports new uploads to it.

use std::{sync::mpsc, thread, time::Duration};

use anyhow::{Context, Result};
use skipper_core::{Job, LeasedReport, Upload};

use crate::{
    fetch,
    pipeline::{self, Settings},
};

const IDLE: Duration = Duration::from_secs(10);
const HEARTBEAT: Duration = Duration::from_secs(60);
const FEED_CHECK: Duration = Duration::from_secs(15 * 60);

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

    fn lease(&self) -> Result<Option<Job>> {
        let mut response = self.post("lease", ())?;
        if response.status() == 204 {
            return Ok(None);
        }
        Ok(Some(response.body_mut().read_json()?))
    }

    fn channels(&self) -> Result<Vec<String>> {
        Ok(self.post("channels", ())?.body_mut().read_json()?)
    }
}

pub fn run(settings: &Settings) -> Result<()> {
    pipeline::check(settings)?;
    clear_scratch(settings)?;
    let api = Api::from_env()?;
    thread::scope(|scope| {
        scope.spawn(|| {
            loop {
                if let Err(e) = report_uploads(&api) {
                    eprintln!("checking feeds: {e:#}");
                }
                thread::sleep(FEED_CHECK);
            }
        });
        loop {
            match api.lease() {
                Ok(Some(job)) => work(settings, &api, &job),
                Ok(None) => thread::sleep(IDLE),
                Err(e) => {
                    eprintln!("asking for work: {e:#}");
                    thread::sleep(IDLE);
                }
            }
        }
    })
}

fn work(settings: &Settings, api: &Api, job: &Job) {
    eprintln!("{}: started", job.video_id);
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
        let report = pipeline::analyse(settings, &job.video_id, &job.channels);
        drop(done);
        report
    });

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
            Ok(_) => return,
            Err(e) => eprintln!("{}: sending result ({attempt}/5): {e:#}", job.video_id),
        }
        thread::sleep(Duration::from_secs(5 * attempt));
    }
}

fn report_uploads(api: &Api) -> Result<()> {
    let mut found: Vec<Upload> = Vec::new();
    for channel in api.channels()? {
        match fetch::uploads(&channel) {
            Ok(uploads) => found.extend(uploads),
            Err(e) => eprintln!("feed {channel}: {e:#}"),
        }
    }
    api.post("uploads", &found)?;
    Ok(())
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
