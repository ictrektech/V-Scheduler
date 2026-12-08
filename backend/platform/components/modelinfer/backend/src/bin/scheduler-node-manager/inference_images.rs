use super::*;
use serde::Deserialize;
use std::sync::atomic::Ordering;

pub(super) type Jobs = tokio::sync::Mutex<HashMap<(String, String), Arc<std::sync::Mutex<Job>>>>;

pub(super) struct Job {
    started: Instant,
    action: Action,
    state: JobState,
}

enum JobState {
    Queued,
    Working(image_delivery::DeliveryProgress),
    Done,
    Failed(&'static str),
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Status,
    Pull,
    Repair,
    Remove,
}

#[derive(Deserialize)]
pub(super) struct Input {
    action: Action,
    images: Vec<String>,
}

fn unavailable() -> ModelinferError {
    ModelinferError::new(
        codes::SSH_COMMAND_FAILED,
        "inference_node_images_unavailable",
    )
}

fn receipt(image: &str, job: &Job) -> Option<Value> {
    let (state, stage, bytes, total, code) = match &job.state {
        JobState::Queued => ("working", "queued", None, None, None),
        JobState::Working(progress) => {
            let (stage, bytes, total) = match progress {
                image_delivery::DeliveryProgress::Pulling => ("pulling", None, None),
                image_delivery::DeliveryProgress::Staging(path) => (
                    "staging",
                    std::fs::metadata(path).ok().map(|m| m.len()),
                    None,
                ),
                image_delivery::DeliveryProgress::Sending { bytes, total } => (
                    "sending",
                    Some(bytes.load(Ordering::Relaxed).min(*total)),
                    Some(*total),
                ),
            };
            ("working", stage, bytes, total, None)
        }
        JobState::Done => return None,
        JobState::Failed(code) => ("failed", "failed", None, None, Some(code)),
    };
    let stage = if job.action == Action::Remove && stage == "pulling" {
        "removing"
    } else {
        stage
    };
    Some(
        json!({"image_ref":image, "state":state, "stage":stage, "bytes":bytes, "total":total, "error":code}),
    )
}

pub(super) async fn handle(
    State(app): App,
    Path(id): Path<String>,
    Json(input): Json<Input>,
) -> Result<Value> {
    let status = input.action == Action::Status;
    if input.images.is_empty()
        || input.images.len() > if status { 64 } else { 1 }
        || input
            .images
            .iter()
            .any(|image| application_backend::image_repository(image).is_none())
    {
        return Err(ModelinferError::new(
            codes::PARAM_INVALID,
            "invalid_inference_image",
        ));
    }
    let (id, target, arch) = if id == "primary" {
        (id, SshTarget::local("localhost"), std::env::consts::ARCH.to_owned())
    } else {
        let node = nodes::get_node(&app.db, &id).await?;
        let target = nodes::ssh_target_of(&node);
        let id = if target.is_local() { "primary".to_owned() } else { id };
        (id, target, node.arch)
    };
    if target.is_local() && !modelinfer::ssh::local_host_access_enabled() {
        return Err(ModelinferError::new(codes::SSH_COMMAND_FAILED, "inference_primary_host_access_disabled"));
    }
    if status {
        let mut items = Vec::with_capacity(input.images.len());
        let mut inspect = Vec::new();
        {
            let jobs = app.inference_images.lock().await;
            for image in &input.images {
                if let Some(value) = jobs
                    .get(&(id.clone(), image.clone()))
                    .and_then(|job| receipt(image, &job.lock().expect("image job")))
                {
                    items.push(value);
                } else {
                    inspect.push(image);
                }
            }
        }
        if !inspect.is_empty() {
            let mut cmd = "docker info >/dev/null 2>&1 || exit 1\nuname -m || exit 1\n".to_owned();
            for image in &inspect {
                cmd.push_str(&format!(
                    "if platform=$(docker image inspect --format '{{{{.Os}}}}/{{{{.Architecture}}}}' '{image}' 2>&1); then \
                       printf '%s\\n' \"$platform\"; else case \"$platform\" in \
                       *'No such image'*|*'No such object'*) echo missing;; *) echo damaged;; esac; fi\n"
                ));
            }
            let response = app
                .ssh
                .run_with_timeout(&target, &cmd, Duration::from_secs(25))
                .await
                .map_err(|_| unavailable())?;
            if !response.success() {
                return Err(unavailable());
            }
            let mut lines = response.stdout.lines();
            let arch = match lines.next().map(str::trim) {
                Some("aarch64" | "arm64") => "linux/arm64",
                Some("x86_64" | "amd64") => "linux/amd64",
                _ => return Err(unavailable()),
            };
            let statuses: Vec<_> = lines.collect();
            if statuses.len() != inspect.len() {
                return Err(unavailable());
            }
            items.extend(inspect.into_iter().zip(statuses).map(|(image, observed)| {
                let state = if observed == arch {
                    "ready"
                } else if observed == "missing" {
                    "missing"
                } else {
                    "damaged"
                };
                json!({"image_ref":image, "state":state})
            }));
        }
        return Ok(Json(json!({"items":items})));
    }

    let image = input.images.into_iter().next().expect("validated image");
    let key = (id.clone(), image.clone());
    let job = Arc::new(std::sync::Mutex::new(Job {
        started: Instant::now(),
        action: input.action,
        state: JobState::Queued,
    }));
    {
        let mut jobs = app.inference_images.lock().await;
        jobs.retain(|_, job| {
            let job = job.lock().expect("image job");
            matches!(job.state, JobState::Queued | JobState::Working(_))
                || job.started.elapsed() < Duration::from_secs(7200)
        });
        if let Some(existing) = jobs.get(&key) {
            let existing = existing.lock().expect("image job");
            if matches!(existing.state, JobState::Queued | JobState::Working(_)) {
                if existing.action == input.action {
                    return Ok(Json(json!({"items":[receipt(&image, &existing)]})));
                }
                return Err(ModelinferError::new(
                    codes::SSH_COMMAND_FAILED,
                    "inference_node_images_busy",
                ));
            }
        }
        if jobs
            .values()
            .filter(|job| {
                matches!(
                    job.lock().expect("image job").state,
                    JobState::Queued | JobState::Working(_)
                )
            })
            .count()
            >= 32
        {
            return Err(ModelinferError::new(
                codes::SSH_COMMAND_FAILED,
                "inference_node_images_busy",
            ));
        }
        jobs.insert(key, job.clone());
    }
    let reply = receipt(&image, &job.lock().expect("image job"));
    tokio::spawn(async move {
        let result = async {
            let _slot = app
                .image_slots
                .acquire()
                .await
                .map_err(|_| "NODE_IMAGE_OPERATION_FAILED")?;
            let report =
                |progress| job.lock().expect("image job").state = JobState::Working(progress);
            report(image_delivery::DeliveryProgress::Pulling);
            if matches!(input.action, Action::Remove | Action::Repair) {
                remove(&app.ssh, &target, &image).await?;
            }
            if input.action != Action::Remove {
                let repository =
                    application_backend::image_repository(&image).expect("validated image");
                image_delivery::prepare_resumable(
                    &app.ssh, &target, &image, repository, &arch, &id, report,
                )
                .await
                .map_err(|_| "NODE_IMAGE_PULL_FAILED")?;
            }
            Ok(())
        }
        .await;
        job.lock().expect("image job").state = match result {
            Ok(()) => JobState::Done,
            Err(code) => JobState::Failed(code),
        };
    });
    Ok(Json(json!({"items":[reply]})))
}

async fn remove(
    ssh: &RealSshExec,
    target: &SshTarget,
    image: &str,
) -> std::result::Result<(), &'static str> {
    let script = format!(
        r#"docker info >/dev/null 2>&1 || exit 1
         if id=$(docker image inspect --format '{{{{.Id}}}}' '{image}' 2>&1); then
           used=$(docker ps -aq --filter "ancestor=$id") || exit 1
           if test -n "$used"; then echo image_in_use; exit 1; fi
         else
           case "$id" in *'No such image'*|*'No such object'*) exit 0;; esac
         fi
         docker image rm '{image}' >/dev/null"#
    );
    let answer = ssh
        .run_with_timeout(target, &script, Duration::from_secs(45))
        .await
        .map_err(|_| "NODE_IMAGE_REMOVE_FAILED")?;
    if answer.success() {
        Ok(())
    } else if answer.stdout.trim() == "image_in_use" {
        Err("NODE_IMAGE_IN_USE")
    } else {
        Err("NODE_IMAGE_REMOVE_FAILED")
    }
}
