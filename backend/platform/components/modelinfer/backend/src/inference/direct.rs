//! Bounded, authenticated fallback when Prometheus cannot scrape a protected TensorFold endpoint.
use super::{InferenceEngine, metrics_supported};
use crate::entities::inference_sample::{ActiveModel, Column, Entity};
use crate::handlers::monitor::{MetricGroupVo, SeriesVo};
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder, Set};
use std::collections::{BTreeMap, VecDeque};
type Values = BTreeMap<String, f64>;
type Samples = VecDeque<(i64, Values)>;

pub(super) async fn record(
    db: &DatabaseConnection,
    id: &str,
    inst: &str,
    t: i64,
    v: &Values,
) -> Result<(), DbErr> {
    Entity::insert(ActiveModel {
        deployment_id: Set(id.into()),
        instance: Set(inst.into()),
        sampled_at: Set(t),
        aggregates: Set(
            serde_json::to_string(v).map_err(|_| DbErr::Custom("invalid sample".into()))?
        ),
    })
    .on_conflict_do_nothing()
    .exec(db)
    .await?;
    Ok(())
}
pub(super) async fn expire(db: &DatabaseConnection, now: i64) -> Result<(), DbErr> {
    Entity::delete_many()
        .filter(Column::SampledAt.lt(now - 7 * 86400))
        .exec(db)
        .await?;
    Ok(())
}

pub(crate) async fn read(
    db: &DatabaseConnection,
    id: &str,
    inst: &str,
    start: i64,
    end: i64,
) -> Result<Samples, DbErr> {
    let rows = Entity::find()
        .filter(Column::DeploymentId.eq(id))
        .filter(Column::Instance.eq(inst))
        .filter(Column::SampledAt.between(start.saturating_sub(300), end))
        .order_by_asc(Column::SampledAt)
        .all(db)
        .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| Some((r.sampled_at, serde_json::from_str(&r.aggregates).ok()?)))
        .collect())
}

pub(crate) async fn probe(host: &str, port: u16, key: &str) -> Option<(InferenceEngine, Values)> {
    let mut url = reqwest::Url::parse("http://localhost/metrics").ok()?;
    url.set_host(Some(host)).ok()?;
    url.set_port(Some(port)).ok()?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(4))
        .build()
        .ok()?;
    let mut response = client.get(url.clone()).send().await.ok()?;
    if matches!(response.status().as_u16(), 401 | 403) && !key.trim().is_empty() {
        response = client.get(url).bearer_auth(key.trim()).send().await.ok()?;
    }
    if !response.status().is_success() {
        return None;
    }
    let mut buf = Vec::new();
    const LIMIT: usize = 1024 * 1024;
    while let Some(chunk) = response.chunk().await.ok()? {
        buf.extend_from_slice(&chunk[..chunk.len().min(LIMIT - buf.len())]);
        if buf.len() == LIMIT {
            buf.truncate(buf.iter().rposition(|b| *b == b'\n')?);
            break;
        }
    }
    parse(&String::from_utf8_lossy(&buf))
}

fn parse(text: &str) -> Option<(InferenceEngine, Values)> {
    let mut values = Values::new();
    let mut engine = None;
    for line in text.lines().map(str::trim).filter(|s| !s.starts_with('#')) {
        let Some((prefix, sample)) = line.split_once(':') else {
            continue;
        };
        let e = InferenceEngine::parse(prefix);
        if !metrics_supported(e) {
            continue;
        }
        let Some(pos) = sample.find(['{', ' ', '\t']) else {
            continue;
        };
        let name = &sample[..pos];
        let Some(raw) = sample
            .rsplit_once('}')
            .map_or(&sample[pos..], |(_, v)| v)
            .split_whitespace()
            .next()
        else {
            continue;
        };
        let Ok(v) = raw.parse::<f64>() else { continue };
        if !v.is_finite() {
            continue;
        }
        if e != InferenceEngine::TensorFold {
            return Some((e, values));
        }
        engine = Some(e);
        let sum = name.ends_with("_total") || name.ends_with("_sum") || name.ends_with("_count");
        if !matches!(
            name,
            "requests_running"
                | "requests_waiting"
                | "context_tokens"
                | "max_context_tokens"
                | "session_table_sessions"
                | "session_table_tokens"
                | "prompt_tokens_total"
                | "generation_tokens_total"
                | "prompt_tokens_cached_total"
        ) && !["_sum", "_count"].iter().any(|s| {
            matches!(
                name.strip_suffix(s),
                Some(
                    "time_to_first_token_seconds"
                        | "request_prefill_seconds"
                        | "request_queue_seconds"
                        | "request_decode_seconds"
                )
            )
        }) {
            continue;
        }
        values
            .entry(name.into())
            .and_modify(|n| *n = if sum { *n + v } else { n.max(v) })
            .or_insert(v);
    }
    Some((engine?, values))
}

fn point(key: &str, now: i64, v: &Values, history: &Samples) -> Option<f64> {
    if let Some(n) = v.get(key) {
        return Some(*n);
    }
    let rate = key.strip_suffix("_rate");
    let (t, prev) = history
        .iter()
        .rev()
        .skip(1)
        .take_while(|(t, _)| now - t <= 300)
        .take(if rate.is_some() { 1 } else { usize::MAX })
        .last()?;
    let delta = |k: &str| {
        let d = v.get(k)? - prev.get(k)?;
        (d >= 0.).then_some(d)
    };
    if let Some(k) = rate {
        return Some(delta(k)? / (now - t) as f64);
    }
    let count = delta(&format!("{key}_count"))?;
    if count <= 0. {
        return None;
    }
    Some(delta(&format!("{key}_sum"))? / count)
}

pub(crate) fn append(
    mut samples: Samples,
    now: i64,
    start: i64,
    end: i64,
    values: Option<Values>,
    groups: &mut [MetricGroupVo],
) {
    if let Some(values) =
        values.filter(|_| now <= end && samples.back().is_none_or(|(t, _)| now > *t))
    {
        samples.push_back((now, values));
    }
    let mut history = Samples::new();
    for (t, v) in samples.iter() {
        while history.front().is_some_and(|(old, _)| t - old > 300) {
            history.pop_front();
        }
        history.push_back((*t, v.clone()));
        if *t < start {
            continue;
        }
        for g in groups.iter_mut() {
            let Some(k) = g.key.strip_prefix("tensorfold_") else {
                continue;
            };
            let Some(n) = point(k, *t, v, &history).filter(|n| n.is_finite()) else {
                continue;
            };
            if g.series.is_empty() {
                g.series.push(SeriesVo {
                    labels: Default::default(),
                    points: vec![],
                })
            }
            let p = &mut g.series[0].points;
            if p.last().is_none_or(|(ts, _)| *ts < *t as f64) {
                p.push((*t as f64, n))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn protected_metrics() {
        use axum::{
            Router,
            http::{HeaderMap, StatusCode},
            routing::get,
        };
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let router=Router::new().route("/metrics",get(|h:HeaderMap|async move{
            if h.get("authorization").is_some_and(|v| v=="Bearer sample") {
                (StatusCode::OK,"# HELP tensorfold:requests_running ...\ntensorfold:requests_running 2\ntensorfold:prompt_tokens_total{worker=\"a\"} 3\ntensorfold:prompt_tokens_total{worker=\"b\"} 4\n")
            }else{(StatusCode::UNAUTHORIZED,"")}
        }));
        let server = tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
        for k in ["", "wrong"] {
            assert!(probe("127.0.0.1", port, k).await.is_none());
        }
        let (e, v) = probe("127.0.0.1", port, "sample").await.unwrap();
        assert_eq!(e, InferenceEngine::TensorFold);
        assert_eq!(v["requests_running"], 2.);
        assert_eq!(v["prompt_tokens_total"], 7.);
        server.abort();
    }
    #[tokio::test]
    async fn rates_and_history() {
        let db = crate::db::connect("sqlite::memory:").await.unwrap();
        let mut g = vec![MetricGroupVo {
            key: "tensorfold_prompt_tokens_total_rate".into(),
            source: "".into(),
            name: "".into(),
            category: "".into(),
            unit: "".into(),
            series: vec![],
        }];
        for (t, n) in [(10, 3.), (20, 33.), (30, 1.)] {
            record(
                &db,
                "test",
                "node",
                t,
                &BTreeMap::from([("prompt_tokens_total".into(), n)]),
            )
            .await
            .unwrap();
        }
        let samples = read(&db, "test", "node", 0, 40).await.unwrap();
        append(samples, 40, 0, 40, None, &mut g);
        expire(&db, 8 * 86400).await.unwrap();
        assert!(read(&db, "test", "node", 0, 40).await.unwrap().is_empty());
        assert_eq!(g[0].series[0].points, vec![(20., 3.)]);
    }
}
