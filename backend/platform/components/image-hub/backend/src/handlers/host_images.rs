use super::pull::TaskStarted;
use crate::{
    error::{ImageHubError, ResultBody, codes},
    skopeo::{HOST_SOCKET, ImageRef, parse_image_ref},
    state::AppState,
};
use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, time::Duration};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DockerImage {
    id: String,
    repo_tags: Option<Vec<String>>,
    size: u64,
}

#[derive(Serialize)]
pub struct Inventory {
    enabled: bool,
    items: Vec<Item>,
}

#[derive(Serialize)]
struct Item {
    reference: String,
    id: String,
    size: u64,
    registry_id: Option<String>,
    state: &'static str,
}

#[derive(Deserialize)]
pub struct Selection {
    reference: String,
    id: String,
    registry_id: Option<String>,
}

fn enabled() -> bool {
    std::env::var("SCHEDULER_MODELINFER_HOST_ACCESS").as_deref() == Ok("true")
        && std::env::var("SCHEDULER_MODELINFER_PID_MODE").as_deref() == Ok("host")
}

fn invalid() -> ImageHubError {
    ImageHubError::new(
        codes::PARAM_INVALID,
        "Host access disabled or image changed. Refresh host images.",
    )
}

fn tagged(images: Vec<DockerImage>) -> Vec<Item> {
    let mut items = Vec::new();
    for image in images {
        if !image
            .id
            .strip_prefix("sha256:")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            continue;
        }
        for reference in image.repo_tags.unwrap_or_default() {
            if reference.contains('<') || parse_image_ref(&reference).is_err() {
                continue;
            }
            items.push(Item {
                reference,
                id: image.id.clone(),
                size: image.size,
                registry_id: None,
                state: "new",
            });
        }
    }
    items.sort_by(|a, b| a.reference.cmp(&b.reference));
    items
}

async fn inventory() -> Result<Vec<Item>, ImageHubError> {
    if !enabled() {
        return Err(invalid());
    }
    let failed = |_: reqwest::Error| {
        ImageHubError::new(codes::IO_FAILED, "Cannot list primary Docker images")
    };
    let images = reqwest::Client::builder()
        .no_proxy()
        .unix_socket(HOST_SOCKET)
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(failed)?
        .get("http://localhost/v1.44/images/json")
        .send()
        .await
        .map_err(failed)?
        .error_for_status()
        .map_err(failed)?
        .json()
        .await
        .map_err(failed)?;
    Ok(tagged(images))
}

impl Item {
    fn compare(&mut self, digest: Option<String>) {
        self.state = match &digest {
            None => "protected",
            Some(cfg) if cfg == &self.id => "current",
            Some(_) => "updated",
        };
        self.registry_id = digest;
    }

    async fn check(&mut self, state: &AppState, image: &ImageRef) -> Result<(), ImageHubError> {
        match state
            .registry
            .describe_manifest(&image.upstream_repository(), &image.tag)
            .await
        {
            Ok(info) => self.compare(info.config_digest),
            Err(e) if e.code == codes::MANIFEST_NOT_FOUND => (),
            Err(e) => return Err(e),
        }
        Ok(())
    }

    fn accepts(&self, input: &Selection) -> bool {
        matches!(self.state, "new" | "updated")
            && self.reference == input.reference
            && self.id == input.id
            && self.registry_id == input.registry_id
    }
}

pub async fn list(
    State(state): State<AppState>,
) -> Result<Json<ResultBody<Inventory>>, ImageHubError> {
    let enabled = enabled();
    let mut items = if enabled {
        inventory().await?
    } else {
        Vec::new()
    };
    if !items.is_empty() {
        let repos: HashSet<_> = state
            .registry
            .list_repositories()
            .await?
            .into_iter()
            .collect();
        for item in &mut items {
            let image = parse_image_ref(&item.reference)?;
            if repos.contains(&image.upstream_repository()) {
                item.check(&state, &image).await?;
            }
        }
    }
    Ok(Json(ResultBody::ok(
        Inventory { enabled, items },
        state.version,
    )))
}

pub async fn import(
    State(state): State<AppState>,
    Json(input): Json<Selection>,
) -> Result<Json<ResultBody<TaskStarted>>, ImageHubError> {
    let mut item = inventory()
        .await?
        .into_iter()
        .find(|i| i.reference == input.reference && i.id == input.id)
        .ok_or_else(invalid)?;
    let image = parse_image_ref(&item.reference)?;
    item.check(&state, &image).await?;
    if !item.accepts(&input) {
        return Err(invalid());
    }
    let task_id = state.jobs.start_host_import(image, item.id);
    Ok(Json(ResultBody::ok(TaskStarted { task_id }, state.version)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_tagged_images_and_explicit_updates() {
        let id = format!("sha256:{}", "a".repeat(64));
        let mut rows = tagged(vec![
            DockerImage {
                id: id.clone(),
                repo_tags: Some(vec!["alpine:latest".into(), "<none>:<none>".into()]),
                size: 5,
            },
            DockerImage {
                id: id.clone(),
                repo_tags: None,
                size: 8,
            },
        ]);
        assert_eq!(rows.len(), 1);
        let item = &mut rows[0];
        let mut input = Selection {
            reference: item.reference.clone(),
            id: id.clone(),
            registry_id: None,
        };
        assert!(item.accepts(&input));
        item.compare(Some(id));
        assert_eq!(item.state, "current");
        item.compare(Some("old".into()));
        assert!(!item.accepts(&input));
        input.registry_id = Some("old".into());
        assert!(item.accepts(&input));
        input.id = "stale".into();
        assert!(!item.accepts(&input));
        item.compare(None);
        assert_eq!(item.state, "protected");
    }
}
