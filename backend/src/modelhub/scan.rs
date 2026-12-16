use super::{Hub, storage::*};
use anyhow::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub fn sync(hub: &Hub) -> Result<Value> {
    reconcile_missing(hub)?;
    reconcile(hub)?;
    let mut counts = [0usize; 3];
    for (index, source) in ["hf", "ms"].iter().enumerate() {
        let base = hub.store.root.join("export").join(source);
        scan_exports(hub, source, &base, &base, &mut counts[index])?;
    }
    // Legacy SDK cache layouts are adopted in place, with no copy or startup migration.
    let hf = hub.store.root.join("huggingface/hub");
    if let Ok(entries) = fs::read_dir(hf) {
        for entry in entries.flatten() {
            if let Some(name) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.strip_prefix("models--"))
            {
                let repo = name.replace("--", "/");
                if repository("hf", &repo).is_ok()
                    && register(hub, "hf", &format!("hf://{repo}"), &entry.path())?
                {
                    counts[0] += 1;
                }
            }
        }
    }
    let ms = hub.store.root.join("modelscope/hub");
    if let Ok(orgs) = fs::read_dir(ms) {
        for org in orgs.flatten().filter(|x| x.path().is_dir()) {
            if let Ok(repos) = fs::read_dir(org.path()) {
                for repo in repos.flatten().filter(|x| x.path().is_dir()) {
                    let id = format!(
                        "ms://{}/{}",
                        org.file_name().to_string_lossy(),
                        repo.file_name().to_string_lossy()
                    );
                    if register(hub, "ms", &id, &repo.path())? {
                        counts[1] += 1;
                    }
                }
            }
        }
    }
    let manifests = hub.store.root.join("ollama/models/manifests");
    if manifests.is_dir() {
        scan_manifests(hub, &manifests, &manifests, &mut counts[2])?;
    }
    Ok(
        json!({"synced":counts.iter().sum::<usize>(),"hf_added":counts[0],"ms_added":counts[1],"ollama_added":counts[2],"message":"Shared storage scan completed"}),
    )
}

// Disk discovery cannot see a repository that has disappeared. Validate the
// registry independently, without holding its write lock during filesystem I/O.
fn reconcile_missing(hub: &Hub) -> Result<()> {
    let models = hub.store.entries("models")?;
    let mut missing = Vec::new();
    for (id, model) in models.as_object().unwrap() {
        if model["status"] != "ready" || model["shared_read_only"] == true
            || !matches!(model["source"].as_str(), Some("hf" | "ms"))
        {
            continue;
        }
        let Some(path) = model["path"].as_str().map(Path::new) else { continue };
        if !path.starts_with(&hub.store.root) { continue; }
        // Published exports require current. Falling back to another snapshot
        // could silently serve different weights. Legacy SDK caches use refs.
        let published = path.starts_with(hub.store.root.join("export"));
        if !path.is_dir() || (published && !path.join("current").is_dir())
            || !hub.store.access(model).is_ok_and(|p| p.is_dir())
        {
            missing.push((id, model));
        }
    }
    if missing.is_empty() { return Ok(()); }
    hub.store.registry("models", |data| {
        for (id, previous) in missing {
            if &data[id] != previous { continue; }
            let model = &mut data[id];
            model["status"] = json!("failed");
            model["size"] = json!(0);
            model["_scan_empty"] = json!(true);
            if let Some(fields) = model.as_object_mut() {
                fields.remove("access_path");
            }
        }
        Ok(())
    })
}

fn register(hub: &Hub, source: &str, id: &str, path: &Path) -> Result<bool> {
    let existing = hub.store.model(id).ok();
    if let Some(model) = &existing {
        if model["model_id"] != id || model["path"].as_str().map(Path::new) != Some(path)
            || !(model["status"] == "ready" || model["status"] == "pulling" || model["_scan_empty"] == true)
            || model["status"] == "deleting"
        {
            return Ok(false);
        }
        if model["_scan_empty"] == true && path.starts_with(hub.store.root.join("export"))
            && !path.join("current").is_dir()
        {
            return Ok(false);
        }
        if model["status"] == "pulling" && hub.store.tasks()?.iter().any(|t| {
            t["model_id"] == id
                && !terminal(t)
                && (chrono::Utc::now().timestamp() as f64 - t["_mtime"].as_f64().unwrap_or(0.))
                    < 120.
        }) {
            return Ok(false);
        }
    }
    if !path.is_dir() {
        return Ok(false);
    }
    let managed = path.canonicalize()?;
    if !managed.starts_with(hub.store.root.canonicalize()?) {
        return Ok(false);
    }
    let mut model = json!({"model_id":id,"source":source,"name":id.split("://").nth(1).unwrap_or(id),"path":path,"created_at":now(),"size":0,"files":null,"version":null,"sha256":null,"status":"ready"});
    let Ok(access) = hub.store.access(&model) else { return Ok(false) };
    if access == managed && path.join("snapshots").is_dir() {
        return Ok(false);
    }
    let incomplete = has_marker(&access)?;
    if incomplete && existing.is_some() {
        return Ok(false);
    }
    let bytes = hub.store.active_size(&model)?;
    if incomplete {
        model["status"] = json!("pulling");
    } else if bytes == 0 {
        if existing.is_none() { return Ok(false); }
        model["status"] = json!("failed");
    } else if path.join("snapshots").is_dir() && !path.join("current").exists() {
        if let Some(revision) = access.file_name().and_then(|x| x.to_str()) {
            publish(path, revision)?;
        }
    }
    model["size"] = json!(bytes);
    if existing.as_ref().is_some_and(|m| m["status"] == model["status"] && m["size"] == model["size"]) {
        return Ok(false);
    }
    hub.store.registry("models", |data| {
        if let Some(previous) = existing {
            // Scanning happens outside the registry lock. A concurrent mutation wins.
            let mut observed = data[id].clone();
            if !observed.is_object() { return Ok(false); }
            observed["model_id"] = json!(id);
            if observed != previous { return Ok(false); }
            let record = &mut data[id];
            record["status"] = model["status"].take();
            record["size"] = model["size"].take();
            if bytes == 0 {
                record["_scan_empty"] = json!(true);
            } else if let Some(fields) = record.as_object_mut() {
                fields.remove("_scan_empty");
            }
            Ok(false)
        } else if data[id].is_null() {
            data[id] = model;
            Ok(true)
        } else {
            Ok(false)
        }
    })
}

fn has_marker(path: &Path) -> Result<bool> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".incomplete") || name.ends_with(".tmp") {
            return Ok(true);
        }
        if entry.path().is_dir() && has_marker(&entry.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}
fn scan_manifests(hub: &Hub, base: &Path, dir: &Path, count: &mut usize) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_symlink() {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            scan_manifests(hub, base, &path, count)?;
        } else {
            let relative = path
                .strip_prefix(base)?
                .components()
                .map(|p| p.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            if relative.len() < 3 {
                continue;
            }
            let bytes = fs::read(&path)?;
            let Ok(manifest) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            let namespace = &relative[1..relative.len() - 1];
            let name = namespace.join("/");
            let name = name.strip_prefix("library/").unwrap_or(&name);
            let tag = relative.last().unwrap();
            let id = format!("ollama://{name}:{tag}");
            if hub.store.model(&id).is_ok() {
                continue;
            }
            let size = manifest["layers"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| v["size"].as_u64().unwrap_or(0))
                .sum::<u64>();
            hub.store.put_model(json!({"model_id":id,"name":format!("{name}:{tag}"),"source":"ollama","path":hub.store.root.join("ollama/models"),"status":"ready","size":size,"version":format!("sha256:{:x}",Sha256::digest(&bytes)),"created_at":now(),"files":null,"sha256":null}))?;
            *count += 1;
        }
    }
    Ok(())
}

fn reconcile(hub: &Hub) -> Result<()> {
    let active = match hub.active.try_lock() {
        Ok(active) => active
            .values()
            .map(|(id, _)| id.clone())
            .collect::<std::collections::HashSet<_>>(),
        Err(_) => return Ok(()),
    };
    for mut task in hub.store.tasks()? {
        if !matches!(task["phase"].as_str(), Some("PENDING" | "DOWNLOADING"))
            || active.contains(task["model_id"].as_str().unwrap_or(""))
        {
            continue;
        }
        let id = task["model_id"].as_str().unwrap_or("");
        if let Ok(mut model) = hub.store.model(id) {
            if model["status"] == "ready" {
                task["phase"] = json!("READY");
                task["progress"] = json!(1.);
                task["speed"] = Value::Null;
                task["eta"] = Value::Null;
                hub.store.put_task(&task)?;
                continue;
            }
            if chrono::Utc::now().timestamp() as f64 - task["_mtime"].as_f64().unwrap_or(0.)
                > (super::download::number("MODEL_TASK_STALE_MINUTES", 10) * 60).max(60) as f64
            {
                task["phase"] = json!("FAILED");
                task["error_msg"] = json!("Download stopped refreshing; retry to continue.");
                hub.store.put_task(&task)?;
                if model["status"] == "pulling" {
                    model["status"] = json!("failed");
                    hub.store.put_model(model)?;
                }
            }
        }
    }
    Ok(())
}

fn scan_exports(
    hub: &Hub,
    source: &str,
    base: &Path,
    directory: &Path,
    count: &mut usize,
) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path();
        if path.join("snapshots").is_dir() || path.join("current").exists() || path.join("current").is_symlink() {
            let relative = path.strip_prefix(base)?.to_string_lossy();
            if register(hub, source, &format!("{source}://{relative}"), &path)? {
                *count += 1;
            }
        } else {
            scan_exports(hub, source, base, &path, count)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn sync_invalidates_and_recovers_missing_weights() {
        struct Root(std::path::PathBuf);
        impl Drop for Root {
            fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
        }
        let dir = Root(std::env::temp_dir().join(format!("scan-{}", uuid::Uuid::new_v4())));
        let hub = Hub {
            store: Store::new(dir.0.clone()).unwrap(),
            client: reqwest::Client::new(),
            active: Default::default(),
            model_locks: Default::default(),
        };
        for id in ["ms://nv-community", "hf://org/repo"] {
            let source = id.split_once("://").unwrap().0;
            let root = hub.store.model_root(source, id).unwrap();
            let current = root.join("current");
            fs::create_dir_all(&current).unwrap();
            fs::write(current.join("model"), b"abc").unwrap();
            sync(&hub).unwrap();
            let mut record = hub.store.model(id).unwrap();
            record["custom"] = json!("keep");
            hub.store.put_model(record.clone()).unwrap();
            fs::remove_dir_all(&root).unwrap();
            for _ in 0..2 {
                assert_eq!(sync(&hub).unwrap()["synced"], 0);
                let missing = hub.store.model(id).unwrap();
                assert_eq!(missing["status"], "failed");
                assert_eq!(missing["size"], 0);
            }
            fs::create_dir_all(root.join("snapshots/old")).unwrap();
            fs::write(root.join("snapshots/old/model"), b"old").unwrap();
            sync(&hub).unwrap();
            assert_eq!(hub.store.model(id).unwrap()["status"], "failed");
            assert!(!current.exists());
            for target in ["snapshots/missing", "current", "/etc"] {
                symlink(target, &current).unwrap();
                hub.store.put_model(record.clone()).unwrap();
                sync(&hub).unwrap();
                assert_eq!(hub.store.model(id).unwrap()["status"], "failed");
                fs::remove_file(&current).unwrap();
            }
            symlink("snapshots/new", &current).unwrap();
            fs::create_dir_all(root.join("snapshots/new")).unwrap();
            fs::write(current.join("model"), b"restored").unwrap();
            fs::write(current.join(".incomplete"), b"").unwrap();
            sync(&hub).unwrap();
            assert_eq!(hub.store.model(id).unwrap()["status"], "failed");
            fs::remove_file(current.join(".incomplete")).unwrap();
            assert_eq!(sync(&hub).unwrap()["synced"], 0);
            let restored = hub.store.model(id).unwrap();
            assert_eq!(restored["status"], "ready");
            assert_eq!(restored["size"], 8);
            assert_eq!(restored["custom"], "keep");
            assert!(restored.get("_scan_empty").is_none());
            fs::remove_file(&current).unwrap();
            sync(&hub).unwrap();
            assert_eq!(hub.store.model(id).unwrap()["status"], "failed");
            for status in ["deleting", "failed", "pulling"] {
                record["status"] = json!(status);
                hub.store.put_model(record.clone()).unwrap();
                fs::remove_dir_all(&root).ok();
                sync(&hub).unwrap();
                assert_eq!(hub.store.model(id).unwrap(), record);
            }
        }
    }

    #[test]
    fn manual_inventory_tracks_only_the_current_files() {
        struct Root(std::path::PathBuf);
        impl Drop for Root {
            fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
        }
        let dir = Root(std::env::temp_dir().join(format!("scan-{}", uuid::Uuid::new_v4())));
        let hub = Hub {
            store: Store::new(dir.0.clone()).unwrap(),
            client: reqwest::Client::new(),
            active: Default::default(),
            model_locks: Default::default(),
        };
        let id = "ms://org/manual";
        let root = hub.store.model_root("ms", id).unwrap();
        let current = root.join("current");
        fs::create_dir_all(&current).unwrap();
        sync(&hub).unwrap();
        assert!(hub.store.model(id).is_err());
        fs::write(current.join("weights"), b"abc").unwrap();
        assert_eq!(sync(&hub).unwrap()["ms_added"], 1);
        let mut old = hub.store.model(id).unwrap();
        old["size"] = json!(0);
        old["custom"] = json!(42);
        hub.store.put_model(old).unwrap();
        fs::write(current.join("config"), b"12").unwrap();
        assert_eq!(sync(&hub).unwrap()["synced"], 0);
        assert_eq!(hub.store.model(id).unwrap()["size"], 5);
        fs::remove_file(current.join("weights")).unwrap();
        fs::write(current.join("config"), b"changed").unwrap();
        sync(&hub).unwrap();
        assert_eq!(hub.store.model(id).unwrap()["size"], 7);
        fs::remove_file(current.join("config")).unwrap();
        sync(&hub).unwrap();
        assert_ne!(hub.store.model(id).unwrap()["status"], "ready");
        fs::write(current.join("weights"), b"manual").unwrap();
        let new = root.join("snapshots/new");
        fs::create_dir_all(&new).unwrap();
        fs::write(root.join("blob"), b"new").unwrap();
        symlink("../../blob", new.join("model")).unwrap();
        symlink("/etc/passwd", new.join("escape")).unwrap();
        symlink(".", new.join("loop")).unwrap();
        publish(&root, "new").unwrap();
        sync(&hub).unwrap();
        let model = hub.store.model(id).unwrap();
        assert_eq!(model["custom"], 42);
        assert_eq!(model["status"], "ready");
        assert_eq!(model["size"], 3);
        assert_eq!(hub.store.local_files(&model).unwrap().len(), 1);
        assert!(fs::read_dir(&root).unwrap().flatten().any(|e|
            fs::read(e.path().join("weights")).ok().as_deref() == Some(b"manual")));
        let stage = dir.0.join("staging");
        copy_files(&new, &stage, &root.canonicalize().unwrap()).unwrap();
        assert_eq!(fs::read(stage.join("model")).unwrap(), b"new");
    }
}
