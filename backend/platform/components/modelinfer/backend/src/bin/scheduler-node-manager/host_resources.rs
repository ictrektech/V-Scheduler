use serde_json::{Value, json};
use std::collections::BTreeMap;

// Keep the two CPU readings in one SSH execution so transport latency does not
// extend the sampling interval. Only bytes from standard Linux tools cross SSH.
pub(super) const COMMAND: &str = r#"
printf '::cpu-before::\n'; cat /proc/stat
sleep 0.4
printf '::cpu-after::\n'; cat /proc/stat
printf '::memory::\n'; cat /proc/meminfo
printf '::platform::\n'; cat /proc/device-tree/compatible 2>/dev/null || true
printf '\n::jetson-load::\n'
cat /sys/devices/platform/17000000.gpu/load /sys/devices/gpu.0/load 2>/dev/null || true
printf '\n::nvidia::\n'
LC_ALL=C timeout 3 nvidia-smi --query-gpu=name,utilization.gpu,memory.total,memory.free --format=csv,noheader,nounits 2>/dev/null || true
"#;

fn cpu(lines: &[&str]) -> Option<(u64, u64)> {
    let aggregate = lines.iter().find_map(|line| line.strip_prefix("cpu "))?;
    let fields = aggregate
        .split_ascii_whitespace()
        .take(8)
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let idle = fields.get(3)?.checked_add(*fields.get(4)?)?;
    let total = fields.into_iter().try_fold(0_u64, u64::checked_add)?;
    Some((total, idle))
}

fn usage(before: &[&str], after: &[&str]) -> Option<f64> {
    let (total_before, idle_before) = cpu(before)?;
    let (total_after, idle_after) = cpu(after)?;
    let elapsed = total_after.checked_sub(total_before)?;
    let idle = idle_after.checked_sub(idle_before)?;
    if total_before == 0 || elapsed == 0 || idle > elapsed {
        return None;
    }
    Some((10000.0 * (1.0 - idle as f64 / elapsed as f64)).round() / 100.0)
}

fn memory(lines: &[&str], field: &str) -> Option<u64> {
    lines.iter().find_map(|line| {
        line.strip_prefix(field)?
            .split_ascii_whitespace()
            .next()?
            .parse()
            .ok()
    })
}

fn gpu(
    name: &str,
    kind: &str,
    utilization: Option<f64>,
    total: Option<u64>,
    free: Option<u64>,
) -> Value {
    json!({"name":name,"memory_type":kind,"utilization_percent":utilization,"total_mib":total,"free_mib":free})
}

pub(super) fn parse(output: &str) -> Option<Value> {
    let mut sections = BTreeMap::<&str, Vec<&str>>::new();
    let mut section = "";
    for line in output.lines() {
        if let Some(label) = line
            .strip_prefix("::")
            .and_then(|label| label.strip_suffix("::"))
        {
            section = label;
        } else {
            sections.entry(section).or_default().push(line);
        }
    }
    let lines = |key| sections.get(key).map(Vec::as_slice).unwrap_or_default();
    let after = lines("cpu-after");
    let cores = after
        .iter()
        .filter(|line| {
            line.split_ascii_whitespace()
                .next()
                .and_then(|name| name.strip_prefix("cpu"))
                .is_some_and(|index| {
                    !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
                })
        })
        .count();
    let memory_total = memory(lines("memory"), "MemTotal:").filter(|total| *total > 0);
    let is_jetson = lines("platform")
        .iter()
        .any(|line| line.contains("nvidia,tegra"));
    let jetson_load = is_jetson
        .then(|| {
            lines("jetson-load").iter().find_map(|line| {
                line.split_ascii_whitespace()
                    .next()?
                    .parse::<u16>()
                    .ok()
                    .filter(|load| *load <= 1000)
                    .map(|load| f64::from(load) / 10.0)
            })
        })
        .flatten();

    let mut gpus = Vec::new();
    for line in lines("nvidia") {
        let fields: Vec<_> = line.split(',').map(str::trim).collect();
        let [name, used, total, free] = fields.as_slice() else {
            continue;
        };
        let kind = if is_jetson || name.to_ascii_lowercase().contains("gb10") {
            "unified"
        } else {
            "dedicated"
        };
        let reported = used
            .parse::<f64>()
            .ok()
            .filter(|used| (0.0..=100.0).contains(used));
        let total = total.parse::<u64>().ok().filter(|total| *total > 0);
        let free = free
            .parse::<u64>()
            .ok()
            .filter(|free| total.is_some_and(|total| *free <= total));
        gpus.push(gpu(name, kind, reported.or(jetson_load), total, free));
    }
    if gpus.is_empty()
        && let Some(load) = jetson_load
    {
        gpus.push(gpu("NVIDIA Jetson", "unified", Some(load), None, None));
    }
    if cores == 0 && memory_total.is_none() && gpus.is_empty() {
        return None;
    }
    let mut result = json!({"observed_at":chrono::Utc::now().to_rfc3339(),"gpus":gpus});
    if cores > 0 {
        result["cpu_logical_count"] = json!(cores);
        result["cpu_used_percent"] = json!(usage(lines("cpu-before"), after));
    }
    if let Some(total) = memory_total {
        let available =
            memory(lines("memory"), "MemAvailable:").filter(|available| *available <= total);
        result["memory_total_mib"] = json!(total / 1024);
        result["memory_available_mib"] = json!(available.map(|value| value / 1024));
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cpu_free_memory_and_mixed_gpu_memory_types() {
        let data = "::cpu-before::\ncpu 10 0 10 80 0 0 0 0\n::cpu-after::\ncpu 30 0 10 100 0 0 0 0\ncpu0 1\ncpu1 1\n::memory::\nMemTotal: 16384 kB\nMemAvailable: 8192 kB\n::nvidia::\nNVIDIA GB10, 27, 16000, 4000\nNVIDIA RTX, 8, 12000, 3000\n";
        let row = parse(data).unwrap();
        assert_eq!(row["cpu_logical_count"], 2);
        assert_eq!(row["cpu_used_percent"], 50.0);
        assert_eq!(row["memory_available_mib"], 8);
        assert_eq!(row["gpus"][0]["memory_type"], "unified");
        assert_eq!(row["gpus"][1]["memory_type"], "dedicated");
        assert_eq!(row["gpus"][1]["free_mib"], 3000);
    }

    #[test]
    fn uses_jetson_utilization_without_reporting_unavailable_vram() {
        let data = "::platform::\nnvidia,tegra234\0other\0\n::jetson-load::\n812\n::nvidia::\n";
        let row = parse(data).unwrap();
        assert_eq!(row["gpus"][0]["utilization_percent"], 81.2);
        assert_eq!(row["gpus"][0]["name"], "NVIDIA Jetson");
        assert!(row["gpus"][0]["free_mib"].is_null());
        assert!(parse("unavailable").is_none());
    }
}
