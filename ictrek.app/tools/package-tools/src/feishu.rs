use anyhow::{Context, Result, ensure};
use reqwest::blocking::{Client, RequestBuilder};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, time::Duration};

const BASE: &str = "https://open.feishu.cn/open-apis";
const SPREADSHEET: &str = "Htotsn3oahO1zxt73YMcaB1zn8e";
pub(super) const REGISTRY: &str = "swr.cn-southwest-2.myhuaweicloud.com/ictrek";
pub(super) const SCHEDULER: &str = "v-scheduler";
const OLLAMA: &str = "ollama_server";

struct Component {
    profile: &'static str,
    sheet: &'static str,
    prefix: &'static str,
    name: &'static str,
}

const COMPONENTS: [Component; 7] = [
    Component {
        profile: "AMD",
        sheet: "AMD_with_cuda",
        prefix: "amd",
        name: SCHEDULER,
    },
    Component {
        profile: "ARM",
        sheet: "ARM_with_cuda",
        prefix: "arm",
        name: SCHEDULER,
    },
    Component {
        profile: "AMD",
        sheet: "AMD_with_cuda",
        prefix: "amd",
        name: OLLAMA,
    },
    Component {
        profile: "ARM",
        sheet: "ARM_with_cuda",
        prefix: "arm",
        name: OLLAMA,
    },
    Component {
        profile: "ARM_WITHOUT_CUDA",
        sheet: "ARM_without_cuda",
        prefix: "arm",
        name: OLLAMA,
    },
    Component {
        profile: "L4T",
        sheet: "l4t",
        prefix: "l4t",
        name: OLLAMA,
    },
    Component {
        profile: "THOR_SPARK",
        sheet: "thor_spark",
        prefix: "thor",
        name: OLLAMA,
    },
];

#[derive(Deserialize)]
struct Credentials {
    feishu_app_id: String,
    feishu_app_secret: String,
}

fn response(request: RequestBuilder) -> Result<Value> {
    let value: Value = request.send()?.error_for_status()?.json()?;
    ensure!(value["code"] == 0, "Feishu request returned an error");
    Ok(value)
}

fn tenant_token(client: &Client, path: &Path) -> Result<String> {
    let credentials: Credentials = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        !credentials.feishu_app_id.is_empty() && !credentials.feishu_app_secret.is_empty(),
        "missing Feishu credentials"
    );
    let token = response(
        client
            .post(format!("{BASE}/auth/v3/tenant_access_token/internal"))
            .json(&json!({
                "app_id": credentials.feishu_app_id,
                "app_secret": credentials.feishu_app_secret,
            })),
    )?;
    Ok(token["tenant_access_token"]
        .as_str()
        .filter(|value| !value.is_empty())
        .context("missing Feishu tenant access token")?
        .to_owned())
}

fn cell_text(cell: &Value) -> String {
    match cell {
        Value::String(value) => value.trim().to_owned(),
        Value::Array(parts) => parts
            .iter()
            .map(cell_text)
            .collect::<String>()
            .trim()
            .to_owned(),
        Value::Object(value) => value
            .get("text")
            .filter(|text| !cell_text(text).is_empty())
            .or_else(|| value.get("link"))
            .map_or_else(String::new, cell_text),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn column_letter(mut index: usize) -> String {
    let mut result = Vec::new();
    while index > 0 {
        index -= 1;
        result.push(char::from(b'A' + (index % 26) as u8));
        index /= 26;
    }
    result.into_iter().rev().collect()
}

fn image_tag_matches(tag: &str, prefix: &str) -> bool {
    let mut parts = tag.splitn(3, '_');
    if parts.next() != Some(prefix)
        || !parts
            .next()
            .is_some_and(|date| date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    parts.next().is_none_or(|suffix| {
        let mut bytes = suffix.bytes();
        suffix.len() <= 64
            && bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
            && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    })
}

fn range(client: &Client, token: &str, tab: &str, cells: &str) -> Result<Value> {
    let url = format!("{BASE}/sheets/v2/spreadsheets/{SPREADSHEET}/values/{tab}!{cells}");
    let value = response(client.get(url).bearer_auth(token))?;
    Ok(value["data"]["valueRange"]["values"].clone())
}

fn sheet_metadata(client: &Client, token: &str) -> Result<Value> {
    response(
        client
            .get(format!(
                "{BASE}/sheets/v3/spreadsheets/{SPREADSHEET}/sheets/query"
            ))
            .bearer_auth(token),
    )
}

pub(super) struct ReleaseSheet {
    client: Client,
    token: String,
    id: String,
    columns: usize,
}

impl ReleaseSheet {
    pub(super) fn open(credentials: &Path, title: &str) -> Result<Self> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()?;
        let token =
            tenant_token(&client, credentials).context("read write-capable Feishu credentials")?;
        let sheets = sheet_metadata(&client, &token)?;
        let sheet = sheets["data"]["sheets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|sheet| sheet["title"] == title)
            .with_context(|| format!("sheet title not found: {title}"))?;
        let id = sheet["sheet_id"]
            .as_str()
            .context("release sheet ID is missing")?
            .to_owned();
        let columns = sheet["grid_properties"]["column_count"]
            .as_u64()
            .context("release sheet column count is missing")?
            .try_into()?;
        Ok(Self {
            client,
            token,
            id,
            columns,
        })
    }

    fn get(&self, cells: &str) -> Result<Value> {
        range(&self.client, &self.token, &self.id, cells)
    }

    fn change_dimension(&self, action: &str, payload: Value) -> Result<()> {
        let url = format!("{BASE}/sheets/v2/spreadsheets/{SPREADSHEET}/{action}");
        response(
            self.client
                .post(url)
                .bearer_auth(&self.token)
                .json(&payload),
        )?;
        Ok(())
    }

    fn write(&self, cells: &str, values: Value) -> Result<()> {
        let url = format!("{BASE}/sheets/v2/spreadsheets/{SPREADSHEET}/values");
        response(self.client.put(url).bearer_auth(&self.token).json(&json!({
            "valueRange":{"range":format!("{}!{cells}", self.id), "values":values}
        })))?;
        Ok(())
    }

    pub(super) fn record_scheduler(&self, repository: &str, date: &str, tag: &str) -> Result<()> {
        let headers = self.get("A1:ZZ2")?;
        let (index, existing) = release_column(&headers, SCHEDULER);
        if !existing {
            if index >= self.columns {
                self.change_dimension(
                    "dimension_range",
                    json!({
                        "dimension":{"sheetId":self.id,"majorDimension":"COLUMNS","length":1}
                    }),
                )?;
            } else {
                self.change_dimension("insert_dimension_range", json!({
                    "dimension":{"sheetId":self.id,"majorDimension":"COLUMNS","startIndex":index,"endIndex":index+1},
                    "inheritStyle":"BEFORE"
                }))?;
            }
        }
        let col = column_letter(index + 1);
        self.write(
            &format!("{col}1:{col}2"),
            json!([[SCHEDULER], [repository]]),
        )?;
        let dates = self.get("A4:A2000")?;
        let row = match release_date_row(&dates, date) {
            Some(row) => row,
            None => {
                self.change_dimension("insert_dimension_range", json!({
                    "dimension":{"sheetId":self.id,"majorDimension":"ROWS","startIndex":3,"endIndex":4},
                    "inheritStyle":"AFTER"
                }))?;
                self.write("A4:A4", json!([[date]]))?;
                4
            }
        };
        let cells = format!("{col}{row}:{col}{row}");
        self.write(&cells, json!([[tag]]))?;
        ensure!(
            self.get(&cells)? == json!([[tag]]),
            "Feishu image tag readback mismatch"
        );
        Ok(())
    }
}

fn release_column(headers: &Value, component: &str) -> (usize, bool) {
    if let Some(index) = headers[0]
        .as_array()
        .into_iter()
        .flatten()
        .position(|cell| cell_text(cell) == component)
    {
        return (index, true);
    }
    let last = headers
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row.as_array())
        .filter_map(|row| row.iter().rposition(|cell| !cell_text(cell).is_empty()))
        .max()
        .unwrap_or(0);
    (last + 1, false)
}

fn release_date_row(rows: &Value, date: &str) -> Option<usize> {
    rows.as_array()?
        .iter()
        .position(|row| cell_text(&row[0]) == date)
        .map(|index| index + 4)
}

fn image(
    client: &Client,
    token: &str,
    component: &Component,
    tab: &str,
    headers: &Value,
) -> Result<String> {
    let row = headers[0]
        .as_array()
        .context("Feishu component header row is missing")?;
    let column = row
        .iter()
        .position(|cell| cell_text(cell) == component.name)
        .map(|index| column_letter(index + 1))
        .with_context(|| format!("missing component {}", component.name))?;
    let repo = range(client, token, tab, &format!("{column}2:{column}2"))?;
    let repository = cell_text(&repo[0][0]);
    ensure!(
        repository == format!("{REGISTRY}/{}", component.name),
        "unexpected component repository in Feishu row 2"
    );
    let tags = range(client, token, tab, &format!("{column}4:{column}2000"))?;
    let tag = tags
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| cell_text(&row[0]))
        .find(|tag| !tag.is_empty())
        .context("latest version not found")?;
    ensure!(
        image_tag_matches(&tag, component.prefix),
        "invalid profile image tag"
    );
    Ok(format!("{repository}:{tag}"))
}

pub(super) fn write_images(path: &Path, credentials: [&Path; 2]) -> Result<()> {
    let client = Client::builder().timeout(Duration::from_secs(30)).build()?;
    let mut token = None;
    for path in credentials {
        if token.is_none() && !path.as_os_str().is_empty() {
            token = tenant_token(&client, path).ok();
        }
    }
    let token = token.context("failed to read Feishu credentials")?;
    let sheets = sheet_metadata(&client, &token)?;
    let sheets: BTreeMap<_, _> = sheets["data"]["sheets"]
        .as_array()
        .context("Feishu returned no sheet list")?
        .iter()
        .filter_map(|sheet| Some((sheet["title"].as_str()?, sheet["sheet_id"].as_str()?)))
        .collect();
    let mut headers = BTreeMap::new();
    let mut env = String::new();
    for component in &COMPONENTS {
        let tab = sheets
            .get(component.sheet)
            .with_context(|| format!("sheet title not found: {}", component.sheet))?;
        if !headers.contains_key(tab) {
            headers.insert(*tab, range(&client, &token, tab, "A1:ZZ1")?);
        }
        let selected = image(&client, &token, component, tab, &headers[tab])
            .with_context(|| format!("resolve {} in {}", component.name, component.sheet))?;
        let variable = if component.name == OLLAMA {
            "OLLAMA_SERVER"
        } else {
            "V_SCHEDULER"
        };
        println!(
            "[INFO] {} ({}) {} -> {selected}",
            component.profile, component.sheet, component.name
        );
        env.push_str(&format!(
            "{variable}_{}_IMAGE={selected}\n",
            component.profile
        ));
    }
    fs::write(path, env)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_release_uses_exact_component_and_existing_date() {
        let headers = json!([["date","v-scheduler-worker",{"text":"v-scheduler"}],[null,null,"repo","another"]]);
        assert_eq!(release_column(&headers, SCHEDULER), (2, true));
        assert_eq!(release_column(&headers, "new-component"), (4, false));
        assert_eq!(release_column(&Value::Null, "new-component"), (1, false));
        let dates = json!([[20261212], [], ["20261211"]]);
        assert_eq!(release_date_row(&dates, "20261211"), Some(6));
        assert_eq!(release_date_row(&dates, "20261210"), None);
    }

    #[test]
    fn matches_platform_tag_format() {
        for (tag, expected) in [
            ("arm_20261105", true),
            ("arm_20261105_auto88", true),
            ("arm_20261105_fix-auto-ui", true),
            ("amd_20261105_auto88", false),
            ("arm_20261105_../bad", false),
            ("arm_20261105_", false),
        ] {
            assert_eq!(image_tag_matches(tag, "arm"), expected, "{tag}");
        }
    }

    #[test]
    fn finds_rich_text_and_retains_ollama_profile_mapping() {
        let repo = format!("{REGISTRY}/{OLLAMA}");
        for cell in [
            json!(repo),
            json!([{"type":"url","text":repo}]),
            json!({"text":repo,"link":"http://unused.invalid"}),
        ] {
            assert_eq!(cell_text(&cell), repo);
        }
        let mappings: Vec<_> = COMPONENTS
            .iter()
            .filter(|entry| entry.name == OLLAMA)
            .map(|entry| (entry.sheet, entry.prefix))
            .collect();
        assert_eq!(
            mappings,
            [
                ("AMD_with_cuda", "amd"),
                ("ARM_with_cuda", "arm"),
                ("ARM_without_cuda", "arm"),
                ("l4t", "l4t"),
                ("thor_spark", "thor")
            ]
        );
        assert_eq!(column_letter(26), "Z");
        assert_eq!(column_letter(27), "AA");
        assert_eq!(column_letter(52), "AZ");
    }
}
