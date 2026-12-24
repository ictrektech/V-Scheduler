//! 本机 SSH 转发内存测试（需要本机 sshd 和可用私钥）。
//!
//! 运行：
//! MODELINFER_SSH_LEAK_TEST=1 \
//! MODELINFER_SSH_KEY=$HOME/.ssh/id_ed25519 \
//! cargo test --test ssh_relay_leak -- --nocapture --ignored

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use modelinfer::ssh::{RealSshExec, SshTarget};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn rss_kb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse().ok())
        .unwrap()
}

#[cfg(target_os = "linux")]
fn heap_in_use_bytes() -> usize {
    #[repr(C)]
    struct Mallinfo2 {
        arena: usize,
        ordblks: usize,
        smblks: usize,
        hblks: usize,
        hblkhd: usize,
        usmblks: usize,
        fsmblks: usize,
        uordblks: usize,
        fordblks: usize,
        keepcost: usize,
    }
    unsafe extern "C" {
        fn mallinfo2() -> Mallinfo2;
    }
    // SAFETY: mallinfo2 只读 glibc 分配器统计，不修改程序状态。
    unsafe { mallinfo2().uordblks }
}

#[cfg(not(target_os = "linux"))]
fn heap_in_use_bytes() -> usize {
    0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "需要本机 sshd 和私钥，设置 MODELINFER_SSH_LEAK_TEST=1 后运行"]
async fn relay_requests_do_not_leak_ssh_sessions() {
    if std::env::var("MODELINFER_SSH_LEAK_TEST").as_deref() != Ok("1") {
        eprintln!("skip: MODELINFER_SSH_LEAK_TEST != 1");
        return;
    }

    let key_path = std::env::var("MODELINFER_SSH_KEY")
        .unwrap_or_else(|_| format!("{}/.ssh/id_ed25519", std::env::var("HOME").unwrap_or_default()));
    let key = std::fs::read_to_string(&key_path).unwrap_or_else(|e| panic!("读取私钥 {key_path} 失败: {e}"));
    let host = std::env::var("MODELINFER_SSH_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port: u16 = std::env::var("MODELINFER_SSH_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(22);
    let user = std::env::var("MODELINFER_SSH_USER").unwrap_or_else(|_| "xjx".into());
    let requests: usize = std::env::var("MODELINFER_SSH_REQUESTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(300);
    let concurrency: usize = std::env::var("MODELINFER_SSH_CONCURRENCY")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    let target = SshTarget::private_key(host, port, user, key);

    // 本地 HTTP 服务：回应每个 /api/tags 请求后立即关闭连接。
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let destination = match addr {
        SocketAddr::V4(v4) => v4,
        SocketAddr::V6(_) => unreachable!(),
    };
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { break };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let body = r#"{"models":[]}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });

    let exec = Arc::new(RealSshExec::node_manager());
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(12))
        .pool_max_idle_per_host(0)
        .build()
        .unwrap();

    let one_request = move |exec: Arc<RealSshExec>, client: reqwest::Client, target: SshTarget| async move {
        let local = exec.tcp_relay(target, destination).await.map_err(|e| e.to_string())?;
        let url = format!("http://{local}/api/tags");
        let response = client
            .get(&url)
            .header(reqwest::header::CONNECTION, "close")
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(format!("unexpected status {}", response.status()));
        }
        let body = response.bytes().await.map_err(|e| e.to_string())?;
        if body.is_empty() {
            return Err("empty body".into());
        }
        Ok::<(), String>(())
    };

    // 预热：初始化 reqwest 与阻塞线程池。
    for _ in 0..8 {
        one_request(exec.clone(), client.clone(), target.clone()).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(300)).await;

    let rss_before = rss_kb();
    let heap_before = heap_in_use_bytes();

    let mut tasks = tokio::task::JoinSet::new();
    let mut done = 0usize;
    let mut failed = 0usize;
    for _ in 0..requests {
        while tasks.len() >= concurrency {
            if tasks.join_next().await.is_some() {
                done += 1;
            }
        }
        let exec = exec.clone();
        let client = client.clone();
        let target = target.clone();
        tasks.spawn(async move { one_request(exec, client, target).await });
    }
    while let Some(result) = tasks.join_next().await {
        done += 1;
        match result {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                failed += 1;
                eprintln!("request failed: {e}");
            }
            Err(e) => {
                failed += 1;
                eprintln!("task failed: {e}");
            }
        }
    }
    assert_eq!(done, requests);
    assert_eq!(failed, 0, "有请求失败，无法评估内存");

    // 等待转发任务完成析构与后台收尾。
    tokio::time::sleep(Duration::from_millis(500)).await;

    let rss_after = rss_kb();
    let heap_after = heap_in_use_bytes();
    let rss_delta = rss_after.saturating_sub(rss_before);
    let heap_delta = heap_after.saturating_sub(heap_before);
    let rss_per_req = rss_delta as f64 * 1024.0 / requests as f64;
    let heap_per_req = heap_delta as f64 / requests as f64;

    println!(
        "LEAK_RESULT requests={} failed={} rss_before_kb={} rss_after_kb={} rss_delta_kb={} rss_per_req_bytes={:.0} heap_before_bytes={} heap_after_bytes={} heap_delta_bytes={} heap_per_req_bytes={:.0}",
        requests, failed, rss_before, rss_after, rss_delta, rss_per_req, heap_before, heap_after, heap_delta, heap_per_req
    );

    // 单请求 RSS 增长阈值。
    assert!(
        rss_per_req < 40.0 * 1024.0,
        "单请求 RSS 增长过高: {rss_per_req:.0} bytes/request"
    );
}
