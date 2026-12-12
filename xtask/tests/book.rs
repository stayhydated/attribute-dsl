use std::{fs, process::Command};

#[test]
fn missing_chapter_fails_without_creating_source() -> std::io::Result<()> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    let src = root.join("book/src");
    fs::create_dir_all(&src)?;
    fs::write(root.join("Cargo.toml"), "[workspace]\nresolver = \"3\"\n")?;
    fs::write(
        root.join("book/book.toml"),
        include_str!("../../book/book.toml"),
    )?;
    fs::write(
        src.join("SUMMARY.md"),
        "# Summary\n\n- [Missing](missing.md)\n",
    )?;

    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(root)
        .env_remove("MDBOOK_BUILD__CREATE_MISSING")
        .args(["build", "book"])
        .output()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!src.join("missing.md").try_exists()?, "created missing.md");
    assert!(!output.status.success(), "unexpected build success");
    assert!(stderr.contains("missing.md"), "{stderr}");
    Ok(())
}
