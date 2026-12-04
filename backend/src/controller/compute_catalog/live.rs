use super::*;
use std::{os::unix::fs::PermissionsExt, path::Path, sync::OnceLock, time::Duration};

const FEISHU: &str = "https://open.feishu.cn/open-apis";
const SPREADSHEET: &str = "Htotsn3oahO1zxt73YMcaB1zn8e";
const CONFIG: &str = "/config/feishu-inference-images.json";
const BUNDLED: &str = "/opt/v-scheduler/inference-image-catalog.json";
const UNAVAILABLE: Error = Error(
    StatusCode::BAD_GATEWAY,
    "INFERENCE_IMAGE_CATALOG_UNAVAILABLE",
);

#[derive(Deserialize, Serialize)]
struct Credentials {
    #[serde(alias = "feishu_app_id")]
    app_id: String,
    #[serde(alias = "feishu_app_secret")]
    app_secret: String,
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

#[derive(Deserialize, Serialize)]
pub(super) struct Entry {
    pub image_ref: String,
    column: String,
    pub repository: String,
    pub tag: String,
    date: String,
}

pub(super) async fn entries() -> Api<Vec<Entry>> {
    let live = tokio::time::timeout(Duration::from_secs(28), fetch_entries(Path::new(CONFIG)))
        .await
        .unwrap_or(Err(UNAVAILABLE));
    match live {
        Ok(entries) => Ok(entries),
        Err(error) => {
            let contents = tokio::fs::read(BUNDLED).await.map_err(|_| error)?;
            serde_json::from_slice(&contents).map_err(|_| error)
        }
    }
}

pub(crate) async fn export_catalog(config: &Path) -> anyhow::Result<()> {
    let entries = fetch_entries(config)
        .await
        .map_err(|error| anyhow::anyhow!("{}", error.1))?;
    serde_json::to_writer(std::io::stdout().lock(), &entries)?;
    Ok(())
}

async fn fetch_entries(config: &Path) -> Api<Vec<Entry>> {
    let missing = || {
        Error(
            StatusCode::SERVICE_UNAVAILABLE,
            "INFERENCE_IMAGE_CATALOG_NOT_CONFIGURED",
        )
    };
    let info = tokio::fs::symlink_metadata(config)
        .await
        .map_err(|_| missing())?;
    if !info.is_file() || info.permissions().mode() & 0o077 != 0 || info.len() > 4096 {
        return Err(missing());
    }
    let contents = tokio::fs::read(config).await.map_err(|_| missing())?;
    let credentials: Credentials = serde_json::from_slice(&contents).map_err(|_| missing())?;
    if credentials.app_id.is_empty() || credentials.app_secret.is_empty() {
        return Err(missing());
    }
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
    let mut pending: Vec<(usize, String)> = header["data"]["valueRange"]["values"][0]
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

    let mut entries = Vec::new();
    for start in (2..=row_count).step_by(48) {
        if pending.is_empty() {
            break;
        }
        let end = (start + 47).min(row_count);
        let values = feishu_json(
            client()
                .get(format!("{base}/{id}!A{start}:{columns}{end}"))
                .bearer_auth(token),
        )
        .await?;
        let rows = values["data"]["valueRange"]["values"]
            .as_array()
            .ok_or(UNAVAILABLE)?;
        collect_rows(rows, &mut pending, &mut entries);
    }
    entries.sort_by_key(|(index, _)| *index);
    Ok(entries.into_iter().map(|(_, entry)| entry).collect())
}

fn collect_rows(
    rows: &[Value],
    pending: &mut Vec<(usize, String)>,
    entries: &mut Vec<(usize, Entry)>,
) {
    for row in rows.iter().filter_map(Value::as_array) {
        let Some(date) = row
            .first()
            .and_then(cell_text)
            .filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        pending.retain(|(index, repository)| {
            let Some(tag) = row
                .get(*index)
                .and_then(cell_text)
                .filter(|tag| !tag.is_empty())
            else {
                return true;
            };
            let image_ref = format!("{repository}:{tag}");
            if valid_image_ref(&image_ref) && !tag.contains([':', '@']) {
                entries.push((
                    *index,
                    Entry {
                        image_ref,
                        column: column_name((*index + 1) as u64),
                        repository: repository.clone(),
                        tag,
                        date: date.clone(),
                    },
                ));
            }
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_repository_columns_choose_tags_independently() {
        let repo = "registry.example/team/vllm".to_owned();
        let mut pending = vec![
            (1, repo.clone()),
            (2, repo),
            (26, "registry.example/team/third".to_owned()),
        ];
        let mut entries = Vec::new();
        assert_eq!(
            cell_text(&json!([{"type":"url","text":"registry.example/team/vllm"}])).as_deref(),
            Some("registry.example/team/vllm")
        );
        collect_rows(
            &[
                json!([20261203, "thor", null]),
                json!([20261202, "stale", "gb10"]),
            ],
            &mut pending,
            &mut entries,
        );
        assert_eq!(entries[0].1.image_ref, "registry.example/team/vllm:thor");
        assert_eq!(entries[0].1.column, "B");
        assert_eq!(entries[1].1.image_ref, "registry.example/team/vllm:gb10");
        assert_eq!(entries[1].1.column, "C");
        assert_eq!(entries[1].1.date, "20261202");
        assert_eq!(column_name(27), "AA");
        assert_eq!(pending.len(), 1);
    }
}
