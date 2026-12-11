use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn main() {
    if let Err(error) = run() {
        eprintln!("Browser tests: {error}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let mut args = env::args_os().skip(1).map(PathBuf::from);
    let (Some(repo), Some(wasm), Some(scratch), None) =
        (args.next(), args.next(), args.next(), args.next())
    else {
        return Err(io::Error::other(
            "usage: scheduler-browser-test REPOSITORY SCHEDULER_UI_WASM BUILD_DIRECTORY",
        ));
    };
    let mut tests = Vec::new();
    for item in fs::read_dir(repo.join("frontend/tests"))? {
        let item = item?;
        let name = item.file_name().to_string_lossy().into_owned();
        if item.file_type()?.is_file() && name.ends_with(".test.mjs") {
            tests.push(format!("/frontend/tests/{name}"));
        }
    }
    tests.sort();
    if tests.is_empty() {
        return Err(io::Error::other("no browser test modules found"));
    }
    fs::create_dir_all(&scratch)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let browser = env::var_os("SCHEDULER_TEST_CHROMIUM").unwrap_or_else(|| "google-chrome".into());
    let mut browser = Command::new(browser)
        .args([
            "--headless",
            "--no-sandbox",
            "--disable-gpu",
            "--disable-dev-shm-usage",
            "--no-first-run",
        ])
        .arg(format!(
            "--user-data-dir={}",
            scratch
                .join(format!("chromium-{}", std::process::id()))
                .display()
        ))
        .arg(format!("http://{}/", listener.local_addr()?))
        .stdout(Stdio::null())
        .stderr(fs::File::create(scratch.join("chromium.log"))?)
        .spawn()?;

    let result = serve(&listener, &repo, &wasm, &tests, &mut browser);
    let _ = browser.kill();
    let _ = browser.wait();
    result
}

fn serve(
    listener: &TcpListener,
    repo: &Path,
    wasm: &Path,
    tests: &[String],
    browser: &mut std::process::Child,
) -> io::Result<()> {
    let end = Instant::now() + Duration::from_secs(90);
    while Instant::now() < end {
        match listener.accept() {
            Ok((stream, _)) => match request(stream, repo, wasm, tests) {
                Ok(Some(report)) => {
                    if let Some(failure) = report.get("failure") {
                        return Err(io::Error::other(failure.to_string()));
                    }
                    let passed = report["passed"].as_u64().unwrap_or_default();
                    if passed == 0 {
                        return Err(io::Error::other("no browser assertions ran"));
                    }
                    println!("{passed} browser tests passed");
                    return Ok(());
                }
                Ok(None) => {}
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
                Err(error) => return Err(error),
            },
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if let Some(status) = browser.try_wait()? {
                    return Err(io::Error::other(format!("Chromium exited with {status}")));
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("Chromium did not report a test result"))
}

fn request(
    stream: TcpStream,
    repo: &Path,
    wasm: &Path,
    tests: &[String],
) -> io::Result<Option<serde_json::Value>> {
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut request = BufReader::new(stream);
    let mut line = String::new();
    request.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or_default();
    let path = words
        .next()
        .unwrap_or_default()
        .split('?')
        .next()
        .unwrap_or_default();
    let mut length = 0;
    let mut header = String::new();
    while request.read_line(&mut header)? > 0 && !header.trim().is_empty() {
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("Content-Length") {
                length = value.trim().parse::<usize>().unwrap_or_default();
            }
        }
        header.clear();
    }
    if method == "POST" && path == "/result" && length <= 32768 {
        let mut body = vec![0; length];
        request.read_exact(&mut body)?;
        respond(request.get_mut(), "204 No Content", "text/plain", b"")?;
        return Ok(Some(serde_json::from_slice(&body)?));
    }
    let relative = Path::new(path.trim_start_matches('/'));
    if method != "GET"
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        respond(request.get_mut(), "404 Not Found", "text/plain", b"")?;
        return Ok(None);
    }
    let stream = request.get_mut();
    match path {
        "/" => respond(
            stream,
            "200 OK",
            "text/html",
            include_bytes!("../../../tests/browser-test.html"),
        )?,
        "/test-list.json" => respond(
            stream,
            "200 OK",
            "application/json",
            &serde_json::to_vec(tests)?,
        )?,
        "/frontend/src/gateway/playground-stream.wasm" => {
            respond(stream, "200 OK", "application/wasm", &fs::read(wasm)?)?;
        }
        _ if relative.starts_with("frontend/tests")
            || relative.starts_with("frontend/src")
            || relative == Path::new("providers/presets.json") =>
        {
            let mime = match relative.extension().and_then(|value| value.to_str()) {
                Some("js" | "mjs") => "text/javascript",
                Some("json") => "application/json",
                _ => "text/plain",
            };
            match fs::read(repo.join(relative)) {
                Ok(data) => respond(stream, "200 OK", mime, &data)?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    respond(stream, "404 Not Found", "text/plain", b"")?;
                }
                Err(error) => return Err(error),
            }
        }
        _ => respond(stream, "404 Not Found", "text/plain", b"")?,
    }
    Ok(None)
}

fn respond(stream: &mut TcpStream, status: &str, mime: &str, body: &[u8]) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}
