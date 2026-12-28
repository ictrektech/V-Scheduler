use super::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, Write};
#[derive(Default, Clone)]
struct Aggregate {
    totals: Value,
    models: BTreeMap<String, Value>,
    upstreams: BTreeMap<String, Value>,
    users: BTreeMap<String, Value>,
}
pub(super) const SPEED_LIMIT: usize = 200;

#[derive(Default)]
struct StreamChange {
    streams: i32,
    unknown_rates: i32,
    rate: f64,
}

fn throughput_by_concurrency(points: &[&Value]) -> Vec<Value> {
    let mut models = BTreeMap::<_, BTreeMap<i64, StreamChange>>::new();
    for point in points {
        let Some(end) = DateTime::parse_from_rfc3339(text(point, "last_output_at")).ok() else { continue };
        let Some(duration_ms) = point["generation_ms"].as_f64() else { continue };
        let duration = (duration_ms * 1000.0).round() as i64;
        if duration <= 0 { continue; }
        let end = end.timestamp_micros();
        let Some(start) = end.checked_sub(duration) else { continue };
        let rate = point["tokens_per_second"].as_f64();
        let events = models.entry((text(point, "upstream_id"), text(point, "model"))).or_default();
        for (time, delta) in [(start, 1), (end, -1)] {
            let change = events.entry(time).or_default();
            change.streams += delta;
            change.unknown_rates += delta * i32::from(rate.is_none());
            change.rate += f64::from(delta) * rate.unwrap_or_default();
        }
    }

    let mut groups = Vec::new();
    for ((upstream, model), events) in models {
        let mut active = StreamChange::default();
        let mut previous = None;
        let mut totals = BTreeMap::<i32, (f64, f64)>::new();
        for (time, change) in events {
            if let Some(previous) = previous
                && active.streams > 0
                && active.unknown_rates == 0
            {
                let seconds = (time - previous) as f64 / 1_000_000.0;
                let (duration, tokens) = totals.entry(active.streams).or_default();
                *duration += seconds;
                *tokens += seconds * active.rate;
            }
            active.streams += change.streams;
            active.unknown_rates += change.unknown_rates;
            active.rate = if active.streams > 0 { active.rate + change.rate } else { 0.0 };
            previous = Some(time);
        }
        groups.extend(totals.into_iter().map(|(count, (seconds, tokens))| json!({
            "upstream_id":upstream,"model":model,"concurrency":count,
            "aggregate_tokens_per_second":tokens / seconds,"observed_seconds":seconds
        })));
    }
    groups
}

#[cfg(test)]
mod throughput_tests {
    use super::*;

    #[test]
    fn keeps_throughput_separate_by_concurrency_and_upstream() {
        let sample = |second, rate, upstream| json!({
            "model":"example","upstream_id":upstream,"tokens_per_second":rate,"generation_ms":1000,
            "last_output_at":format!("2026-12-08T00:00:{second:02}Z")
        });
        let mut samples = vec![sample(1, 80.0, "a"), sample(1, 9.0, "b")];
        samples.extend((0..4).map(|_| sample(2, 40.0, "a")));
        samples.extend((0..8).map(|_| sample(3, 27.5, "a")));
        let mut unavailable = sample(4, 1.0, "a");
        unavailable["tokens_per_second"] = Value::Null;
        samples.extend([unavailable, sample(4, 50.0, "a")]);
        let mut legacy = sample(2, 50.0, "a");
        legacy["last_output_at"] = Value::Null;
        samples.push(legacy);

        let results = throughput_by_concurrency(&samples.iter().collect::<Vec<_>>());
        let expected = [("a", 1, 80.0), ("a", 4, 160.0), ("a", 8, 220.0), ("b", 1, 9.0)];
        assert_eq!(results.len(), expected.len());
        for (result, (upstream, concurrency, rate)) in results.iter().zip(expected) {
            assert_eq!(result["upstream_id"], upstream);
            assert_eq!(result["concurrency"], concurrency);
            assert_eq!(result["aggregate_tokens_per_second"], rate);
            assert_eq!(result["observed_seconds"], 1.0);
        }
    }
}

#[derive(Default)]
pub(super) struct Usage {
    root: PathBuf,
    since: DateTime<Utc>,
    buckets: BTreeMap<String, Aggregate>,
    recent: VecDeque<Value>,
    speed: BTreeMap<(String, String), VecDeque<Value>>,
    auto_speed: VecDeque<Value>,
}
fn user_file(user: &str) -> String {
    let prefix = user
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect::<String>();
    let prefix = prefix.trim_matches('.');
    let hash = format!("{:x}", Sha256::digest(user));
    format!(
        "{}-{}.jsonl",
        if prefix.is_empty() { "user" } else { prefix },
        &hash[..12]
    )
}
fn period(at: DateTime<Utc>, kind: &str) -> String {
    use chrono::Datelike;
    let day = at.date_naive();
    let start = match kind {
        "week" => day - chrono::Duration::days(day.weekday().num_days_from_monday() as i64),
        "month" => day.with_day(1).unwrap(),
        _ => day,
    };
    format!("{kind}:{start}")
}
fn add_stat(stats: &mut Value, record: &Value) {
    if !stats.is_object() {
        *stats = json!({"requests":0,"errors":0,"latency_ms_avg":0,"input_tokens":0,"output_tokens":0,"total_tokens":0,"cached_tokens":0,"reasoning_tokens":0,"usage_requests":0,"latency_sum":0});
    }
    for (key, amount) in [
        ("requests", 1),
        (
            "errors",
            if record["status"].as_u64().unwrap_or(200) >= 400 {
                1
            } else {
                0
            },
        ),
        (
            "usage_requests",
            if record["usage_reported"] == true {
                1
            } else {
                0
            },
        ),
        ("latency_sum", record["latency_ms"].as_i64().unwrap_or(0)),
    ] {
        stats[key] = json!(stats[key].as_i64().unwrap_or(0) + amount);
    }
    if record["usage_reported"] == true {
        for key in [
            "input_tokens",
            "output_tokens",
            "total_tokens",
            "cached_tokens",
            "reasoning_tokens",
        ] {
            stats[key] =
                json!(stats[key].as_i64().unwrap_or(0) + record[key].as_i64().unwrap_or(0));
        }
    }
    stats["latency_ms_avg"] =
        json!(stats["latency_sum"].as_i64().unwrap_or(0) / stats["requests"].as_i64().unwrap_or(1));
}
// Route IDs can change on re-registration. Keep endpoint identity private.
pub(super) fn speed_origin(u:&Upstream) -> String {
    let Ok(mut url)=reqwest::Url::parse(&u.base_url) else {return String::new()};
    url.set_query(None);
    url.set_fragment(None);
    let _=url.set_username("");
    let _=url.set_password(None);
    format!("{:x}",Sha256::digest(format!("{}\0{}",u.owner,url.as_str().trim_end_matches('/'))))
}

impl Usage {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        if path.as_os_str().is_empty() {
            return Ok(Self {
                root: PathBuf::new(),
                since: Utc::now(),
                buckets: Default::default(),
                recent: Default::default(),
                speed: Default::default(),
                auto_speed: Default::default(),
            });
        }
        let stem = if path.with_extension("") == path {
            PathBuf::from(format!("{}.d", path.display()))
        } else {
            path.with_extension("")
        };
        let root = stem.join("users");
        use std::os::unix::fs::DirBuilderExt;
        if !root.exists() {
            std::fs::create_dir_all(&stem)?;
            let stage = stem.join(format!(".users-migrating-{}", uuid::Uuid::new_v4()));
            std::fs::DirBuilder::new().mode(0o700).create(&stage)?;
            if path.exists() {
                for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
                    let line = line?;
                    if let Ok(record) = serde_json::from_str::<Value>(&line) {
                        if record["time"].is_string() {
                            append(&stage.join(user_file(text(&record, "user"))), &record)?;
                        }
                    }
                }
            }
            std::fs::rename(&stage, &root)?;
            if path.exists() {
                std::fs::rename(path, stem.join("legacy.jsonl"))?;
            }
        }
        let mut result = Self {
            root,
            since: Utc::now(),
            buckets: Default::default(),
            recent: Default::default(),
                speed: Default::default(),
                auto_speed: Default::default(),
        };
        let mut records = vec![];
        for entry in std::fs::read_dir(&result.root)? {
            let path = entry?.path();
            if path.extension().is_none_or(|v| v != "jsonl") {
                continue;
            }
            for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
                let line = line?;
                if line.len() > 1 << 20 {
                    continue;
                }
                if let Ok(record) = serde_json::from_str::<Value>(&line) {
                    records.push(record);
                }
            }
        }
        records.sort_by_cached_key(|row| DateTime::parse_from_rfc3339(text(row, "time")).ok());
        for record in records {
            result.add(record);
        }
        let archive = path.with_file_name("speed-history.json");
        if archive.try_exists()? {
            result.merge_speed(&serde_json::from_slice(&std::fs::read(archive)?)?)?;
        }
        Ok(result)
    }
    pub(super) fn speed_snapshot(&self) -> Value {
        json!({"points": self.speed.values().flatten().collect::<Vec<_>>(), "auto":self.auto_speed})
    }
    pub(super) fn merge_speed(&mut self, snapshot: &Value) -> anyhow::Result<()> {
        for key in ["points", "auto"] {
            for p in snapshot[key].as_array().ok_or_else(|| anyhow::anyhow!("invalid speed archive"))? {
                let at = DateTime::parse_from_rfc3339(text(p,"time"))?;
                let model = text(p,"model");
                let upstream = text(p,"upstream_id");
                anyhow::ensure!(!model.is_empty() && !upstream.is_empty() && p["ttft_ms"].as_f64().is_some_and(|v|v>=0.),"invalid speed sample");
                let series = if key=="auto" { &mut self.auto_speed } else {
                    self.speed.entry((upstream.into(),model.into())).or_default()
                };
                let index = series.partition_point(|prev| DateTime::parse_from_rfc3339(text(prev,"time")).is_ok_and(|t| t<at));
                if series.iter().skip(index).take_while(|prev|prev["time"]==p["time"]).any(|prev|prev["model"]==model && prev["upstream_id"]==upstream) { continue; }
                series.insert(index,p.clone());
                if series.len()>SPEED_LIMIT {series.pop_front();}
            }
        }
        Ok(())
    }
    fn add(&mut self, record: Value) {
        let Ok(at) = DateTime::parse_from_rfc3339(text(&record, "time")) else {
            return;
        };
        let at = at.with_timezone(&Utc);
        self.since = self.since.min(at);
        for bucket in [
            "all".into(),
            period(at, "day"),
            period(at, "week"),
            period(at, "month"),
        ] {
            let a = self.buckets.entry(bucket).or_default();
            add_stat(&mut a.totals, &record);
            add_stat(
                a.models
                    .entry(format!(
                        "{}/{}",
                        text(&record, "upstream_id"),
                        text(&record, "native_id")
                    ))
                    .or_insert(Value::Null),
                &record,
            );
            let u = a
                .upstreams
                .entry(text(&record, "upstream_id").into())
                .or_insert(Value::Null);
            add_stat(u, &record);
            u["name"] = record["upstream_name"].clone();
            add_stat(
                a.users
                    .entry(text(&record, "user").into())
                    .or_insert(Value::Null),
                &record,
            );
        }
        self.add_speed(&record, at);
        self.recent.push_front(record);
        self.recent.truncate(200);
    }
    fn add_speed(&mut self, record: &Value, at: DateTime<Utc>) {
        let Some(ttft) = record["ttft_ms"].as_f64().filter(|ms| ms.is_finite() && *ms >= 0.0) else { return };
        if record["stream"] != true
            || !record["status"].as_u64().is_some_and(|status| (200..300).contains(&status))
        {
            return;
        }
        let model = text(record, "native_id");
        let upstream = text(record, "upstream_id");
        if model.is_empty() || upstream.is_empty() { return; }
        let elapsed = record["generation_ms"].as_f64().filter(|ms| ms.is_finite() && *ms > 0.0);
        let tokens = record["output_tokens"].as_u64().filter(|n| *n > 0 && record["usage_reported"] == true);
        let rate = tokens.filter(|n| *n > 1).zip(elapsed)
            .map(|(n, ms)| (n - 1) as f64 * 1000.0 / ms).filter(|n| n.is_finite());
        let at = DateTime::parse_from_rfc3339(text(record, "speed_completed_at")).map(|v| v.with_timezone(&Utc)).unwrap_or(at);
        let point = json!({"time":at,"model":model,"upstream_id":upstream,
            "output_tokens":tokens,"generation_ms":elapsed,"tokens_per_second":rate,"ttft_ms":ttft,
            "origin":record["speed_origin"],"last_output_at":record["speed_last_output_at"]});
        let insert = |series: &mut VecDeque<Value>, point| {
            let index = series.partition_point(|previous|
                DateTime::parse_from_rfc3339(text(previous, "time")).is_ok_and(|v| v <= at));
            series.insert(index, point);
            if series.len() > SPEED_LIMIT { series.pop_front(); }
        };
        insert(self.speed.entry((upstream.into(), model.into())).or_default(), point.clone());
        if record["auto_routing"]["requested_model"] == "auto" {
            insert(&mut self.auto_speed, point);
        }
    }
    pub(super) fn upstream_speed(&self, upstream:&Upstream, model:&str) -> Value {
        let origin=speed_origin(upstream);
        let canonical=|id: &str| id.strip_prefix("registered-modelinfer-").or_else(||id.strip_prefix("modelinfer-")).map(str::to_owned);
        let deployment=canonical(&upstream.id).filter(|_|upstream.is_modelinfer());
        let mut points:Vec<_>=self.speed.iter().filter(|((_,m),_)|m==model)
            .flat_map(|((id,_),series)| {
                let same=id==&upstream.id || (deployment.is_some() && deployment==canonical(id));
                let key=origin.as_str();
                series.iter().filter(move |p| {
                    let stored=text(p,"origin");
                    if stored.is_empty() || upstream.is_modelinfer() && same {same}
                    else {stored==key}
                })
            }).cloned().collect();
        points.sort_by_cached_key(|p|DateTime::parse_from_rfc3339(text(p,"time")).ok());
        points.drain(..points.len().saturating_sub(SPEED_LIMIT));
        for p in &mut points {
            p["upstream_id"]=json!(upstream.id);
            p.as_object_mut().unwrap().remove("origin");
        }
        json!({"throughput_by_concurrency":throughput_by_concurrency(&points.iter().collect::<Vec<_>>()),"points":points,"limit":SPEED_LIMIT})
    }
    pub fn speed(&self, upstream: &str, model: &str, visible: impl Fn(&Value) -> bool) -> Value {
        let points: Vec<_> = if upstream == "auto" && model == "auto" {
            self.auto_speed.iter().filter(|p| visible(p)).collect()
        } else {
            self.speed.get(&(upstream.into(), model.into())).into_iter().flatten().collect()
        };
        let mut result=json!({"throughput_by_concurrency":throughput_by_concurrency(&points),"points":points,"limit":SPEED_LIMIT});
        for p in result["points"].as_array_mut().unwrap() {p.as_object_mut().unwrap().remove("origin");}
        result
    }
    pub fn record(&mut self, record: Value) {
        if !self.root.as_os_str().is_empty()
            && append(&self.root.join(user_file(text(&record, "user"))), &record).is_err()
        {
            eprintln!("gateway usage persistence failed");
        }
        self.add(record);
    }
    pub fn len(&self) -> i64 {
        self.buckets
            .get("all")
            .and_then(|a| a.totals["requests"].as_i64())
            .unwrap_or(0)
    }
    pub fn snapshot(&self, query: &str) -> Value {
        let selected = url_query(query, "period")
            .filter(|v| ["day", "week", "month", "all"].contains(&v.as_str()))
            .unwrap_or("day".into());
        let bucket = if selected == "all" {
            "all".into()
        } else {
            period(Utc::now(), &selected)
        };
        let a = self.buckets.get(&bucket).cloned().unwrap_or_default();
        json!({"period":selected,"since":self.since,"totals":if a.totals.is_null(){json!({"requests":0,"errors":0,"latency_ms_avg":0,"input_tokens":0,"output_tokens":0,"total_tokens":0,"usage_requests":0})}else{a.totals},"per_model":a.models,"per_upstream":a.upstreams,"per_user":a.users,"recent":self.recent})
    }
}
fn append(path: &Path, record: &Value) -> anyhow::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(&serde_json::to_vec(record)?)?;
    file.write_all(b"\n")?;
    Ok(())
}
pub(super) fn url_query(query: &str, key: &str) -> Option<String> {
    reqwest::Url::parse(&format!("http://localhost/?{query}"))
        .ok()?
        .query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}
