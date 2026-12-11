use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

fn main() {
    if let Err(error) = run() {
        eprintln!("Scheduler browser assets: {error}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let mut args = env::args_os().skip(1).map(PathBuf::from);
    let (Some(repo), Some(wasm), Some(output), None) =
        (args.next(), args.next(), args.next(), args.next())
    else {
        return Err(io::Error::other(
            "usage: scheduler-site REPOSITORY SCHEDULER_UI_WASM OUTPUT_DIRECTORY",
        ));
    };
    fs::create_dir_all(&output)?;
    copy(
        &repo.join("frontend/index.html"),
        &output.join("index.html"),
    )?;
    for asset in ["icon.png", "oauth-callback.html"] {
        copy(
            &repo.join("frontend/public").join(asset),
            &output.join(asset),
        )?;
    }
    copy_modules(&repo.join("frontend/src"), &output.join("frontend/src"))?;
    copy(
        &wasm,
        &output.join("frontend/src/gateway/playground-stream.wasm"),
    )?;
    for asset in ["icon.svg", "icon.png"] {
        copy(
            &repo.join("assets").join(asset),
            &output.join("assets").join(asset),
        )?;
    }
    copy(
        &repo.join("docs/model-weight-transfer.md"),
        &output.join("docs/model-weight-transfer.md"),
    )?;
    copy(
        &repo.join("providers/presets.json"),
        &output.join("providers/presets.json"),
    )?;
    Ok(())
}

fn copy(source: &Path, destination: &Path) -> io::Result<()> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(source, destination)
        .map(|_| ())
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", source.display())))
}

fn copy_modules(source: &Path, destination: &Path) -> io::Result<()> {
    for item in fs::read_dir(source)? {
        let item = item?;
        let path = item.path();
        let output = destination.join(item.file_name());
        let kind = item.file_type()?;
        if kind.is_dir() {
            copy_modules(&path, &output)?;
        } else if kind.is_file()
            && matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("js" | "json" | "css")
            )
        {
            copy(&path, &output)?;
        }
    }
    Ok(())
}
