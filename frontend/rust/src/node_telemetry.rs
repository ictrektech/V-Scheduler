use crate::{escape_markup, field};
use serde_json::{Value, json};
use std::fmt::Write;

const UNKNOWN: &str = "—";

struct Sample<'a> {
    managed: bool,
    v_os_fresh: bool,
    host_fresh: bool,
    online: bool,
    report: &'a Value,
    v_os: &'a Value,
}

impl<'a> Sample<'a> {
    fn from(input: &'a Value) -> Self {
        let node = &input["node"];
        let now = input["now"].as_f64().unwrap_or(0.0);
        let online = input["demo"] == true
            || input["heartbeat"]
                .as_f64()
                .is_some_and(|time| now - time < 12000.0);
        let host = &node["modelinfer_source"];
        let host_fresh = host["fresh"] == true
            && input["hostTime"]
                .as_f64()
                .is_some_and(|time| (0.0..90000.0).contains(&(now - time)));
        let v_os_fresh = node["vos_metrics"]["fresh"] == true;
        let report = if online {
            &node["report"]
        } else if host_fresh {
            &host["node"]["host_resources"]
        } else {
            &Value::Null
        };
        Self {
            managed: node["managed"] != false,
            v_os_fresh,
            host_fresh,
            online,
            report,
            v_os: &node["vos_metrics"],
        }
    }

    fn cpu(&self) -> Option<f64> {
        let sample = if !self.online && self.v_os_fresh {
            self.v_os["data"]["cpu_used_percent"].as_f64()
        } else {
            None
        };
        sample.or_else(|| self.report["cpu_used_percent"].as_f64())
    }

    fn gpus(&self) -> &[Value] {
        self.report["gpus"].as_array().map_or(&[], Vec::as_slice)
    }

    fn sample_time(&self) -> &str {
        let observed = field(&self.report["observed_at"]);
        if observed.is_empty() && self.v_os_fresh {
            field(&self.v_os["observed_at"])
        } else {
            observed
        }
    }
}

fn text(value: &Value) -> String {
    if value.is_number() {
        return value.to_string();
    }
    escape_markup(field(value))
}

fn numerical(value: Option<f64>) -> String {
    value
        .filter(|value| *value != 0.0)
        .map_or(UNKNOWN.to_owned(), |value| value.to_string())
}

fn percent(value: Option<f64>, total: Option<f64>) -> Option<f64> {
    Some((value? / total.filter(|total| *total != 0.0)? * 100.0).clamp(0.0, 100.0))
}

fn percentage(value: Option<f64>, round: bool) -> String {
    value.map_or(UNKNOWN.to_owned(), |value| {
        if round {
            format!("{}%", (value + 0.5).floor())
        } else {
            format!("{value}%")
        }
    })
}

fn gib(amount: Option<f64>) -> String {
    amount.map_or(UNKNOWN.to_owned(), |mib| {
        let value = mib / 1024.0;
        if matches!(value.fract(), 0.25 | 0.75) {
            format!("{:.1}", (value * 10.0).round() / 10.0)
        } else {
            format!("{value:.1}")
        }
    })
}

fn gauge(
    html: &mut String,
    class: &str,
    value: Option<f64>,
    value_text: &str,
    label: &str,
    description: &str,
) {
    let value = value.unwrap_or_default();
    write!(html,"<div class=\"gauge-card\"><div class=\"donut {class}\" style=\"--value:{value}%\"><strong>{value_text}</strong></div><div><span>{label}</span>{description}</div></div>").unwrap();
}

fn resources(html: &mut String, input: &Value, sample: &Sample, label: impl Fn(&str) -> String) {
    let was_expanded = input["expanded"] == true;
    let compact = input["compact"] == true;
    let report = sample.report;
    let v_os = &sample.v_os["data"];
    let cpu = sample.cpu();
    let cores = report["cpu_logical_count"]
        .as_f64()
        .filter(|value| *value != 0.0)
        .or_else(|| {
            sample
                .v_os_fresh
                .then(|| v_os["cpu_logical_count"].as_f64())
                .flatten()
        });
    let cores = format!("{} {}", numerical(cores), label("logical"));
    let description = if sample.managed && !compact {
        let glyph = if was_expanded { "⌃" } else { "⌄" };
        format!(
            "<button type=\"button\" class=\"core-toggle\" data-core-toggle aria-expanded=\"{was_expanded}\">{cores} <span aria-hidden=\"true\">{glyph}</span></button>"
        )
    } else {
        format!("<strong>{cores}</strong>")
    };
    html.push_str("<div class=\"resource-gauges\">");
    gauge(
        html,
        "",
        cpu,
        &percentage(cpu, true),
        &label("cpu"),
        &description,
    );
    let total = report["memory_total_mib"]
        .as_f64()
        .filter(|value| *value != 0.0)
        .or_else(|| v_os["memory_total_mib"].as_f64())
        .filter(|value| *value != 0.0);
    let available = report["memory_available_mib"].as_f64();
    let used = total
        .zip(available)
        .map(|(total, available)| (total - available).max(0.0))
        .or_else(|| {
            sample
                .v_os_fresh
                .then(|| v_os["memory_used_mib"].as_f64())
                .flatten()
        });
    let percent_used = percent(used, total);
    let mut description = format!("<strong>{} / {} GiB</strong>", gib(used), gib(total));
    if let Some(available) = available {
        write!(
            description,
            "<small>{} {} GiB</small>",
            label("available"),
            gib(Some(available))
        )
        .unwrap();
    }
    gauge(
        html,
        "memory",
        percent_used,
        &percentage(percent_used, true),
        &label("memory"),
        &description,
    );
    for gpu in sample.gpus() {
        let percent_gpu = gpu["utilization_percent"].as_f64();
        let title = match field(&gpu["name"]) {
            "" => label("gpu"),
            name => escape_markup(name),
        };
        let memory_type = field(&gpu["memory_type"]);
        let description = format!(
            "<strong>{}</strong>",
            label(match memory_type {
                "unified" => "unified",
                "dedicated" => "dedicated",
                _ => "unknown_memory",
            })
        );
        gauge(
            html,
            "gpu",
            percent_gpu,
            &percentage(percent_gpu, false),
            &title,
            &description,
        );
        if let Some((total, free)) = gpu["total_mib"]
            .as_f64()
            .zip(gpu["free_mib"].as_f64())
            .filter(|_| memory_type == "dedicated")
        {
            let used = total - free;
            let vram = percent(Some(used), Some(total));
            let description = format!(
                "<strong>{} / {} GiB</strong><small>{} {} GiB</small>",
                gib(Some(used)),
                gib(Some(total)),
                label("available"),
                gib(Some(free))
            );
            gauge(
                html,
                "vram",
                vram,
                &percentage(vram, true),
                &label("vram"),
                &description,
            );
        }
    }
    html.push_str("</div>");
}

fn cores(html: &mut String, report: &Value, label: impl Fn(&str) -> String) {
    write!(
        html,
        "<section class=\"core-panel\" aria-label=\"{}\"><p>{}</p>",
        label("core_aria"),
        label("core_description")
    )
    .unwrap();
    if let Some(cores) = report["cpu_cores"]
        .as_array()
        .filter(|cores| !cores.is_empty())
    {
        html.push_str("<div class=\"core-grid\">");
        for core in cores {
            let name = format!("CPU {}", text(&core["id"]));
            let value = core["utilization_percent"].as_f64();
            let aria = value.map_or(String::new(), |value| format!(" aria-valuenow=\"{value}\""));
            let width = value.unwrap_or_default();
            write!(html,"<article class=\"core-cell\"><div><span>{name}</span><strong>{}</strong></div><div class=\"core-track\" role=\"meter\" aria-label=\"{name}\"{aria} aria-valuemin=\"0\" aria-valuemax=\"100\"><i style=\"width:{width}%\"></i></div></article>",percentage(value,true)).unwrap();
        }
        html.push_str("</div>");
    } else {
        write!(html, "<p>{}</p>", label("core_empty")).unwrap();
    }
    html.push_str("</section>");
}

fn history(html: &mut String, values: &Value, gpu: bool, label: impl Fn(&str) -> String) {
    write!(html,"<div class=\"resource-history\"><div><span>{}</span><small>{}</small></div><svg viewBox=\"0 0 100 40\" preserveAspectRatio=\"none\" role=\"img\" aria-label=\"{}\"><path d=\"M0 36H100\" stroke=\"#e5ecf1\" stroke-width=\".5\"/>",label("history"),label("interval"),label("chart_aria")).unwrap();
    for (kind, color) in [("cpu", "#078a8c"), ("gpu", "#6964db")] {
        let points = values
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(index, sample)| {
                let value = sample[kind].as_f64()?;
                Some(format!(
                    "{},{}",
                    index as f64 * 100.0 / 23.0,
                    36.0 - value * 0.32
                ))
            })
            .collect::<Vec<_>>()
            .join(" ");
        if !points.is_empty() {
            write!(html,"<polyline points=\"{points}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"1.6\" vector-effect=\"non-scaling-stroke\"/>").unwrap();
        }
    }
    html.push_str("</svg><div class=\"legend\"><span><i class=\"cpu-key\"></i>CPU</span>");
    if gpu {
        html.push_str("<span><i class=\"gpu-key\"></i>GPU</span>");
    }
    html.push_str("</div></div>");
}

pub(crate) fn render(input: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return Value::Null;
    };
    let sample = Sample::from(&input);
    if input["operation"] == "sample" {
        return json!({
            "available":sample.online || sample.host_fresh || sample.v_os_fresh,
            "cpu":sample.cpu(),
            "gpu":sample.gpus().first().and_then(|device| device["utilization_percent"].as_f64()),
        });
    }
    let mut html = String::new();
    let compact = input["compact"] == true;
    let label = |key: &str| escape_markup(field(&input["labels"][key]));
    let time = |value: &str| match field(&input["times"][value]) {
        "" => UNKNOWN.to_owned(),
        value => escape_markup(value),
    };
    let sample_time = sample.sample_time();
    if if compact {
        sample_time.is_empty()
    } else {
        !sample.managed && !sample.host_fresh
    } {
        write!(
            html,
            "<p class=\"resource-note\">{}</p>",
            label("unavailable")
        )
        .unwrap();
    }
    if !compact || !sample_time.is_empty() {
        resources(&mut html, &input, &sample, label);
    }
    if input["expanded"] == true {
        cores(&mut html, sample.report, label);
    }
    if sample.managed && !compact {
        history(
            &mut html,
            &input["history"],
            !sample.gpus().is_empty(),
            label,
        );
    }
    if sample
        .gpus()
        .iter()
        .any(|gpu| gpu["memory_type"] == "unified")
    {
        write!(
            html,
            "<p class=\"resource-note\">{}</p>",
            label("shared_note")
        )
        .unwrap();
    }
    if compact {
        if !sample_time.is_empty() {
            write!(
                html,
                "<div class=\"resource-related\">{}: {}</div>",
                label("resources"),
                time(sample_time)
            )
            .unwrap();
        }
        return html.into();
    }
    html.push_str("<div class=\"resource-related\">");
    let node = &input["node"];
    let baseline = &node["resident_baseline"];
    let [ram, vram, slots] = ["memory_mib", "gpu_memory_mib", "gpu_slots"]
        .map(|key| baseline[key].as_u64().unwrap_or(0));
    if ram > 0 || vram > 0 || slots > 0 {
        write!(
            html,
            "<span>{}: {ram} MiB RAM · {vram} MiB GPU · {slots} GPU</span>",
            label("baseline")
        )
        .unwrap();
    }
    if sample.managed {
        write!(
            html,
            "<span>{}: {}</span>",
            label("heartbeat"),
            time(field(&node["heartbeat"]))
        )
        .unwrap();
    }
    if let Some(sample) = sample.report["observed_at"]
        .as_str()
        .filter(|value| !value.is_empty())
    {
        write!(
            html,
            "<span>{}: {}</span>",
            label("resources"),
            time(sample)
        )
        .unwrap();
    }
    if sample.v_os.is_object() {
        write!(
            html,
            "<span>{}: {} · {}</span>",
            label("v_os"),
            time(field(&sample.v_os["observed_at"])),
            label(if sample.v_os_fresh { "fresh" } else { "stale" })
        )
        .unwrap();
    }
    let applications = &node["vos_applications"];
    let entries = |values: &Value, key: &str| {
        values
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| text(&item[key]))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if applications["fresh"] == true {
        let apps = entries(&applications["data"], "app_id");
        write!(
            html,
            "<span>{}: {}</span>",
            label("apps"),
            if apps.is_empty() { UNKNOWN } else { &apps }
        )
        .unwrap();
    }
    let executors = entries(&node["executors"], "id");
    if !executors.is_empty() {
        write!(html, "<span>{}: {executors}</span>", label("executors")).unwrap();
    }
    if let Some(probes) = node["report"]["executor_health"].as_object() {
        for (name, probe) in probes {
            write!(
                html,
                "<span>{}: {} · {}</span>",
                escape_markup(name),
                label(if probe["healthy"] == true {
                    "probe_ok"
                } else {
                    "probe_failed"
                }),
                time(field(&probe["observed_at"]))
            )
            .unwrap();
        }
    }
    html.push_str("</div>");
    html.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_node_telemetry_and_host_fallback_with_existing_units() {
        let mut input = json!({
            "now":120000,"heartbeat":119000,"hostTime":119500,"expanded":true,
            "times":{"sample":"Local time"},
            "labels":{"cpu":"CPU","logical":"processors","memory":"memory","unified":"shared",
                "dedicated":"dedicated","shared_note":"shared memory","available":"available"},
            "node":{
                "modelinfer_source":{"fresh":true,"node":{"host_resources":{"observed_at":"sample","cpu_used_percent":8,
                    "gpus":[{"name":"host GPU","utilization_percent":12,"memory_type":"dedicated","total_mib":4096,"free_mib":1024}]}}},
                "vos_metrics":{"fresh":true,"observed_at":"sample","data":{"cpu_used_percent":21,"memory_total_mib":4096}},
                "report":{"observed_at":"sample","cpu_used_percent":40,"cpu_logical_count":8,"memory_total_mib":4096,
                    "memory_available_mib":3072,"cpu_cores":[{"id":0,"utilization_percent":33}],
                    "gpus":[{"name":"<node GPU>","memory_type":"unified","utilization_percent":10}]}
            },
            "history":[{"cpu":40,"gpu":10}]
        });
        let output = render(input.to_string().as_bytes());
        let html = output.as_str().unwrap();
        assert!(html.contains("40%"));
        assert!(html.contains("1.0 / 4.0 GiB"));
        assert!(html.contains("aria-valuenow=\"33\""));
        assert!(html.contains("&lt;node GPU&gt;"));
        assert!(html.contains("shared memory"));
        assert!(html.contains("<polyline"));
        assert!(html.contains("Local time"));

        input["operation"] = json!("sample");
        input["heartbeat"] = json!(1000);
        let sample = render(input.to_string().as_bytes());
        assert_eq!(sample, json!({"available":true,"cpu":21.0,"gpu":12.0}));
        input["operation"] = Value::Null;
        input["compact"] = json!(true);
        input["expanded"] = json!(false);
        let output = render(input.to_string().as_bytes());
        let html = output.as_str().unwrap();
        assert!(html.contains("host GPU"));
        assert!(html.contains("75%"));
        assert!(html.contains("3.0 / 4.0 GiB"));
        assert!(!html.contains("data-core-toggle"));
    }
}
