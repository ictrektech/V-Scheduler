pub(super) fn icon(name: &str) -> String {
    let path = match name {
        "layers" => "m12 3 9 5-9 5-9-5 9-5Zm-9 9 9 5 9-5M3 16l9 5 9-5",
        "activity" => "M3 12h4l3-8 4 16 3-8h4",
        "queue" => "M4 6h16M4 12h12M4 18h8",
        "book" => "M12 6c-3-2-6-2-9-1v14c3-1 6-1 9 1 3-2 6-2 9-1V5c-3-1-6-1-9 1Zm0 0v14",
        "server" => "M4 3h16v7H4zM4 14h16v7H4zM7 6.5h.01M7 17.5h.01",
        "play" => "m9 5 11 7-11 7V5Z",
        "clock" => "M12 8v4l3 2M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0",
        "search" => "M21 21l-6-6M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0",
        "plus" => "M5 12h14M12 5v14",
        "pause" => "M9 8v8m6-8v8M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0",
        "alert" => "M12 7v6m0 3v.1M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0",
        "upload" => "M12 16V3m-5 5 5-5 5 5M4 15v5h16v-5",
        "refresh" => "M20 7v5h-5M4 17v-5h5M5 8a8 8 0 0 1 13-3l2 3M4 16l2 3a8 8 0 0 0 13-3",
        "close" => "m6 6 12 12M6 18 18 6",
        "copy" => "M9 9h12v12H9zM15 6V3H3v12h3",
        "globe" => "M3 12h18M12 3c5 5 5 13 0 18-5-5-5-13 0-18M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0",
        "out" => "M9 4H4v16h5M12 12h9m-4-4 4 4-4 4",
        "arrow" => "m9 5 7 7-7 7",
        "shield" => "m12 3 8 3v6c0 5-8 9-8 9s-8-4-8-9V6l8-3Z",
        "check" => "m5 12 4 4 10-10",
        "trash" => "M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7",
        _ => "m8 7-5 5 5 5m8-10 5 5-5 5M14 4l-4 16",
    };
    format!(
        r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="{path}"/></svg>"#
    )
}
