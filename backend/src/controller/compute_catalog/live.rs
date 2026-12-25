use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::fs::PermissionsExt,
    sync::OnceLock,
    time::Duration,
};

const FEISHU: &str = "https://open.feishu.cn/open-apis";
const SPREADSHEET: &str = "Htotsn3oahO1zxt73YMcaB1zn8e";
const CONFIG: &str = "/config/feishu-inference-images.json";
const IMAGE_CONFIG: &str = "/opt/v-scheduler/feishu-inference-images.json";
const UNAVAILABLE: Error = Error(
    StatusCode::BAD_GATEWAY,
    "INFERENCE_IMAGE_CATALOG_UNAVAILABLE",
);

#[derive(Deserialize, Serialize)]
struct Credentials {
    app_id: String,
    app_secret: String,
}

pub(crate) fn prepare_image_catalog_config(
    input: &std::path::Path,
    output: &std::path::Path,
) -> anyhow::Result<()> {
    use std::{fs, io::Write, os::unix::fs::OpenOptionsExt};

    let contents = match fs::read(input) {
        Ok(bytes) => {
            let settings: Value = serde_json::from_slice(&bytes)
                .map_err(|_| anyhow::anyhow!("Invalid Feishu catalog configuration"))?;
            let credential = |preferred: &str, fallback: &str| {
                let value = &settings[preferred];
                let value = if value.is_null() { &settings[fallback] } else { value };
                value.as_str().filter(|value| !value.trim().is_empty()).map(str::to_owned)
            };
            let missing = || anyhow::anyhow!("Missing Feishu read-only catalog settings");
            let credentials = Credentials {
                app_id: credential("feishu_app_id", "app_id").ok_or_else(missing)?,
                app_secret: credential("feishu_app_secret", "app_secret").ok_or_else(missing)?,
            };
            serde_json::to_vec(&credentials)?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o400).open(output)?;
    file.write_all(&contents)?;
    Ok(())
}

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(10))
            .build()
            .expect("Feishu HTTPS client")
    })
}

async fn feishu_json(request: reqwest::RequestBuilder) -> Api<Value> {
    let value: Value = request
        .send()
        .await
        .map_err(|_| UNAVAILABLE)?
        .error_for_status()
        .map_err(|_| UNAVAILABLE)?
        .json()
        .await
        .map_err(|_| UNAVAILABLE)?;
    if value["code"] == 0 {
        Ok(value)
    } else {
        Err(UNAVAILABLE)
    }
}

fn cell_text(cell: &Value) -> Option<String> {
    if let Some(value) = cell.as_str() {
        return Some(value.trim().to_owned());
    }
    if let Some(parts) = cell.as_array() {
        let value = parts
            .iter()
            .map(|part| part["text"].as_str())
            .collect::<Option<String>>()?;
        return Some(value.trim().to_owned());
    }
    cell.as_u64().map(|value| value.to_string())
}

fn column_name(mut index: u64) -> String {
    let mut letters = Vec::new();
    while index != 0 {
        index -= 1;
        letters.push((b'A' + (index % 26) as u8) as char);
        index /= 26;
    }
    letters.into_iter().rev().collect()
}

#[derive(Serialize)]
pub(super) struct Entry {
    pub image_ref: String,
    column: String,
    pub repository: String,
    pub tag: String,
    versions: Vec<String>,
    date: String,
}

#[derive(Default, PartialEq, Eq, Debug)]
struct LatestTags {
    date: String,
    tags: BTreeSet<String>,
    history: BTreeSet<String>,
}

pub(super) async fn entries() -> Api<Vec<Entry>> {
    tokio::time::timeout(Duration::from_secs(28), fetch_entries())
        .await
        .map_err(|_| UNAVAILABLE)?
}

async fn read_credentials(path: &str) -> Api<Credentials> {
    let missing = || {
        Error(
            StatusCode::SERVICE_UNAVAILABLE,
            "INFERENCE_IMAGE_CATALOG_NOT_CONFIGURED",
        )
    };
    let info = tokio::fs::symlink_metadata(path)
        .await
        .map_err(|_| missing())?;
    if !info.is_file() || info.permissions().mode() & 0o077 != 0 || info.len() > 4096 {
        return Err(missing());
    }
    let contents = tokio::fs::read(path).await.map_err(|_| missing())?;
    let credentials: Credentials = serde_json::from_slice(&contents).map_err(|_| missing())?;
    if credentials.app_id.is_empty() || credentials.app_secret.is_empty() {
        return Err(missing());
    }
    Ok(credentials)
}

async fn fetch_entries() -> Api<Vec<Entry>> {
    let credentials = match read_credentials(CONFIG).await {
        Ok(credentials) => credentials,
        Err(_) => read_credentials(IMAGE_CONFIG).await?,
    };
    let token = feishu_json(
        client()
            .post(format!("{FEISHU}/auth/v3/tenant_access_token/internal"))
            .json(&credentials),
    )
    .await?;
    let token = token["tenant_access_token"].as_str().ok_or(UNAVAILABLE)?;
    let sheets = feishu_json(
        client()
            .get(format!(
                "{FEISHU}/sheets/v3/spreadsheets/{SPREADSHEET}/sheets/query"
            ))
            .bearer_auth(token),
    )
    .await?;
    let sheet = sheets["data"]["sheets"]
        .as_array()
        .and_then(|sheets| sheets.iter().find(|sheet| sheet["title"] == "infer_images"))
        .ok_or(UNAVAILABLE)?;
    let id = sheet["sheet_id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        .ok_or(UNAVAILABLE)?;
    let dimensions = &sheet["grid_properties"];
    let columns = column_name(
        dimensions["column_count"]
            .as_u64()
            .filter(|count| *count > 1 && *count <= 18_278)
            .ok_or(UNAVAILABLE)?,
    );
    let row_count = dimensions["row_count"].as_u64().ok_or(UNAVAILABLE)?;
    let base = format!("{FEISHU}/sheets/v2/spreadsheets/{SPREADSHEET}/values");
    let header = feishu_json(
        client()
            .get(format!("{base}/{id}!A1:{columns}1"))
            .bearer_auth(token),
    )
    .await?;
    let repositories: Vec<(usize, String)> = header["data"]["valueRange"]["values"][0]
        .as_array()
        .ok_or(UNAVAILABLE)?
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(index, cell)| {
            let repo = cell_text(cell)?;
            let name = repo.rsplit('/').next()?;
            (!name.contains([':', '@'])
                && !matches!(name, "ollama_server" | "ollama-server")
                && valid_image_ref(&format!("{repo}:check")))
            .then_some((index, repo))
        })
        .collect();

    let Some((last_column, _)) = repositories.last() else { return Ok(Vec::new()) };
    let columns = column_name((*last_column + 1) as u64);
    use futures_util::{StreamExt, TryStreamExt, stream};
    let mut pages = stream::iter((2..=row_count).step_by(48))
        .map(|start| {
            let end = (start + 47).min(row_count);
            feishu_json(client().get(format!("{base}/{id}!A{start}:{columns}{end}")).bearer_auth(token))
        })
        .buffered(4);
    let mut latest = BTreeMap::new();
    while let Some(values) = pages.try_next().await? {
        let rows = values["data"]["valueRange"]["values"]
            .as_array()
            .ok_or(UNAVAILABLE)?;
        collect_rows(rows, &repositories, &mut latest);
    }
    let mut entries = Vec::new();
    for (index, repository) in repositories {
        if let Some(LatestTags { date, tags, history }) = latest.remove(&index) {
            let column = column_name((index + 1) as u64);
            entries.extend(tags.into_iter().map(|tag| Entry {
                image_ref: format!("{repository}:{tag}"),
                versions: history.iter().map(|t|format!("{repository}:{t}")).collect(),
                column: column.clone(),
                repository: repository.clone(),
                tag,
                date: date.clone(),
            }));
        }
    }
    Ok(entries)
}

fn collect_rows(
    rows: &[Value],
    repositories: &[(usize, String)],
    latest: &mut BTreeMap<usize, LatestTags>,
) {
    for row in rows.iter().filter_map(Value::as_array) {
        let Some(date) = row
            .first()
            .and_then(cell_text)
            .filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        if chrono::NaiveDate::parse_from_str(&date, "%Y%m%d").is_err() {
            continue;
        }
        for (index, repository) in repositories {
            let Some(tag) = row.get(*index).and_then(cell_text).filter(|tag| !tag.is_empty()) else {
                continue;
            };
            if tag.contains([':', '@']) || !valid_image_ref(&format!("{repository}:{tag}")) {
                continue;
            }
            let saved = latest.entry(*index).or_default();
            saved.history.insert(tag.clone());
            if date > saved.date {
                saved.date.clone_from(&date);
                saved.tags.clear();
            }
            if date == saved.date {
                saved.tags.insert(tag);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_repository_columns_choose_tags_independently() {
        let repo = "registry.example/team/vllm".to_owned();
        let repositories = vec![
            (1, repo.clone()),
            (2, repo),
            (26, "registry.example/team/third".to_owned()),
        ];
        let mut entries = BTreeMap::new();
        assert_eq!(
            cell_text(&json!([{"type":"url","text":"registry.example/team/vllm"}])).as_deref(),
            Some("registry.example/team/vllm")
        );
        let mut rows = [
            json!([20261203, "thor", null]),
            json!([20261202, "stale", "gb10"]),
            json!([20261206, "invalid/tag", null]),
            json!([20261204, " first ", " "]),
            json!([20261202, "older", null]),
            json!([20261204, "last", null]),
            json!([20261204, "first", null]),
            json!([20261232, "invalid-date", null]),
        ];
        assert_eq!(column_name(27), "AA");
        collect_rows(&rows[..4], &repositories, &mut entries);
        collect_rows(&rows[4..], &repositories, &mut entries);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[&1].date, "20261204");
        assert!(entries[&1].history.is_disjoint(&entries[&2].history));
        assert_eq!(entries[&1].tags, BTreeSet::from(["first".into(), "last".into()]));
        assert_eq!(entries[&2].date, "20261202");
        assert_eq!(entries[&2].tags, BTreeSet::from(["gb10".into()]));

        rows.reverse();
        let mut reversed = BTreeMap::new();
        collect_rows(&rows, &repositories, &mut reversed);
        assert_eq!(entries, reversed);
    }
}
